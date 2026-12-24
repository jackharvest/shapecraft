//! Shapes drawn with "hold" on a body link to it by the points placed.

use glam::DVec2;
use serde_json::{Value, json};
use shapecraft_doc::constraints::{point_of, points};
use shapecraft_doc::{BodySpot, Constraint, Element, SketchEntity};

use super::links::{
    assert_end, assert_same_curves, board, change_step, draw as draw_line, edit_first_step, holed_board, last_logged, links, move_hole,
    no_errors, origin_holds, rebuild_unchanged, reopen, saved_and_loaded, sketch_across, sketch_at_20, solid, turn_step_1, uv,
};
use super::session;
use crate::Session;
use crate::shape_links::{Shape, moved, shape_of};

/// Runs a drawing command with "hold".
fn draw(s: &mut Session, command: &str, mut params: Value) {
    params["hold"] = json!(true);
    s.execute(command, &params).unwrap();
}

/// World (x, y) in the open sketch, as a parameter.
fn at(s: &Session, x: f64, y: f64) -> [f64; 2] {
    uv(s, x, y).to_array()
}

fn circle(s: &mut Session, [x, y]: [f64; 2], radius: f64) {
    let center = at(s, x, y);
    draw(s, "circle", json!({"center": center, "radius": radius}));
}

fn entities(s: &Session) -> &[SketchEntity] {
    &s.active_sketch().unwrap().entities
}

fn constraints(s: &Session) -> &[Constraint] {
    &s.active_sketch().unwrap().constraints
}

/// The points linked to a body, in the order they were linked.
fn linked(s: &Session) -> Vec<Element> {
    constraints(s).iter().filter(|c| c.on_body()).map(|c| c.elements()[0]).collect()
}

/// The element is at world (x, y).
fn assert_at(s: &Session, el: Element, [x, y]: [f64; 2]) {
    let p = point_of(entities(s), el).unwrap();
    assert!(p.distance(uv(s, x, y)) < 1e-4, "{el:?}: {p:?}, not ({x}, {y})");
}

fn point(entity: u32, index: u32) -> Element {
    Element::Point { entity, index }
}

/// The curve is a circle there with this radius.
fn assert_circle(s: &Session, k: u32, center: [f64; 2], r: f64) {
    assert_at(s, point(k, 0), center);
    let SketchEntity::Circle { radius, .. } = entities(s)[k as usize] else { panic!("{:?}", entities(s)) };
    assert!((radius - r).abs() < 1e-6, "{radius}, not {r}");
}

/// The first four curves are a level rectangle with these opposite corners.
fn assert_rectangle(s: &Session, a: [f64; 2], b: [f64; 2]) {
    let (a, b) = (uv(s, a[0], a[1]), uv(s, b[0], b[1]));
    for (k, (now, want)) in entities(s).iter().zip(SketchEntity::rectangle_lines(a, b)).enumerate() {
        for (p, q) in points(now).into_iter().zip(points(&want)) {
            assert!(p.distance(q) < 1e-4, "side {k}: {now:?}, not {want:?}");
        }
        let [p, q] = points(now)[..] else { panic!("{now:?}") };
        assert!((p - q).abs().min_element() < 1e-6, "side {k} is turned: {now:?}");
    }
}

const LONGER: f64 = 600.0;

fn grow(s: &mut Session) {
    edit_first_step(s, json!({"length": LONGER}));
}

/// Each command with its points on the corners, middles and hole centers of the board with holes at x = -50 and 50, where
/// (u, v) is world (x, y): the points it places, and where.
fn on_the_board() -> Vec<(&'static str, Value, Vec<(Element, [f64; 2])>)> {
    let middle = Element::Center { lines: [0, 1, 2, 3] };
    let slot_middle = Element::Segment { entity: 4, index: 0 };
    let through = [[-200.0, 100.0], [50.0, 0.0], [200.0, 100.0]];
    let each = || (0..).zip(through).map(|(i, p)| (point(0, i), p)).collect::<Vec<_>>();
    vec![
        ("circle", json!({"center": [50, 0], "radius": 20}), vec![(point(0, 0), [50.0, 0.0])]),
        ("ellipse", json!({"center": [200, 100], "rx": 20, "ry": 10}), vec![(point(0, 0), [200.0, 100.0])]),
        (
            "polygon",
            json!({"center": [50, 0], "radius": 150, "sides": 5, "angle": 0}),
            vec![(point(0, 0), [50.0, 0.0]), (point(0, 1), [200.0, 0.0])],
        ),
        (
            "rectangle",
            json!({"corner": [200, -100], "opposite": [-200, 100]}),
            vec![(point(1, 0), [200.0, -100.0]), (point(3, 0), [-200.0, 100.0])],
        ),
        ("rectangle", json!({"center": [50, 0], "size": [300, -200]}), vec![(middle, [50.0, 0.0]), (point(1, 0), [200.0, -100.0])]),
        ("rectangle", json!({"center": [-50, 0], "size": [-300, 200]}), vec![(middle, [-50.0, 0.0]), (point(3, 0), [-200.0, 100.0])]),
        (
            "rectangle",
            json!({"points": [[-200, -100], [200, -100], [200, 100]]}),
            vec![(point(0, 0), [-200.0, -100.0]), (point(1, 0), [200.0, -100.0]), (point(2, 0), [200.0, 100.0])],
        ),
        ("slot", json!({"a": [-50, 0], "b": [50, 0], "radius": 8}), vec![(point(4, 0), [-50.0, 0.0]), (point(4, 1), [50.0, 0.0])]),
        ("slot", json!({"middle": [50, 0], "b": [200, 0], "radius": 8}), vec![(slot_middle, [50.0, 0.0]), (point(4, 1), [200.0, 0.0])]),
        ("spline", json!({"points": through}), each()),
        ("spline", json!({"points": through, "control": true}), each()),
    ]
}

#[test]
fn every_shapes_placed_points_link() {
    for (command, params, placed) in on_the_board() {
        let mut s = session();
        holed_board(&mut s, &[-50.0, 50.0]);
        sketch_at_20(&mut s);
        draw(&mut s, command, params.clone());
        assert_eq!(linked(&s), placed.iter().map(|p| p.0).collect::<Vec<_>>(), "{command} {params}: {:?}", constraints(&s));
        for (el, to) in placed {
            assert_at(&s, el, to);
        }
        let was = s.active_sketch().unwrap().clone();
        rebuild_unchanged(&mut s);
        assert_same_curves(&s, &was);
        assert_eq!(constraints(&s), was.constraints, "{command} {params}");
    }
}

#[test]
fn each_kind_of_target_links_a_circle() {
    let kind = |s: &Session| match constraints(s) {
        [Constraint::Coincident { b, .. }] => match b {
            Element::BodyCorner { .. } => "corner",
            Element::BodyEdge { .. } => "along",
            Element::BodyPoint { at: BodySpot::Center, .. } => "center",
            Element::BodyPoint { at: BodySpot::Crossing, .. } => "crossing",
            Element::BodyFace { .. } => "face",
            _ => "other",
        },
        [Constraint::Midpoint { b: Element::BodyEdge { .. }, .. }] => "middle",
        _ => "none",
    };
    for (p, want) in [([200.0, 130.0], "corner"), ([0.0, 130.0], "middle"), ([100.0, 130.0], "along"), ([0.0, 30.0], "face")] {
        let mut s = session();
        // (Off the origin, which would win over the face's middle.)
        solid(&mut s, json!({"kind": "box", "at": [0, 30, 0], "length": 400, "width": 200, "height": 20}));
        sketch_at_20(&mut s);
        circle(&mut s, p, 10.0);
        assert_eq!(kind(&s), want, "{:?}", constraints(&s));
        assert_circle(&s, 0, p, 10.0);
    }
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    sketch_at_20(&mut s);
    circle(&mut s, [50.0, 0.0], 10.0);
    assert_eq!(kind(&s), "center", "{:?}", constraints(&s));
    assert_circle(&s, 0, [50.0, 0.0], 10.0);
    let mut s = session();
    board(&mut s);
    sketch_across(&mut s);
    let center = s.active_sketch().unwrap().plane.to_local(glam::DVec3::new(200.0, 0.0, 20.0));
    draw(&mut s, "circle", json!({"center": center.to_array(), "radius": 10}));
    assert_eq!(kind(&s), "crossing", "{:?}", constraints(&s));
    assert_eq!(entities(&s), [SketchEntity::Circle { center, radius: 10.0 }]);
}

#[test]
fn without_hold_shapes_are_as_before() {
    for (command, params, _) in on_the_board() {
        let mut s = session();
        holed_board(&mut s, &[-50.0, 50.0]);
        sketch_at_20(&mut s);
        s.execute(command, &params).unwrap();
        assert_eq!(links(&s), 0, "{command}: {:?}", constraints(&s));
        assert_eq!(last_logged(&s), params);
    }
}

/// Without a body there's nothing to link to: "hold" changes neither the shape nor what is logged.
#[test]
fn hold_changes_nothing_away_from_a_body() {
    for (command, mut params, _) in on_the_board() {
        let sketch = |params: &Value| {
            let mut s = session();
            s.execute("sketch", &json!({"plane": "xy"})).unwrap();
            s.execute(command, params).unwrap();
            assert_eq!(last_logged(&s), *params);
            s.active_sketch().unwrap().clone()
        };
        let plain = sketch(&params);
        params["hold"] = json!(true);
        assert_eq!(sketch(&params), plain);
    }
}

#[test]
fn a_shape_drawn_on_a_linked_lines_end_follows_the_line() {
    let mut s = session();
    board(&mut s);
    draw_line(&mut s, [50.0, 30.0], [200.0, 100.0]);
    circle(&mut s, [200.0, 100.0], 10.0);
    assert_eq!(linked(&s), [point(0, 1)]);
    assert_eq!(last_logged(&s)["joins"], json!([[point(1, 0), point(0, 1)]]));
    grow(&mut s);
    assert_eq!(linked(&s), [point(0, 1)]);
    assert_circle(&s, 1, [300.0, 100.0], 10.0);
}

/// The hole took the line's end off the origin; the circle on that end isn't kept there by the origin either.
#[test]
fn a_shape_on_a_linked_end_at_the_origin_follows_the_line() {
    let mut s = session();
    holed_board(&mut s, &[0.0]);
    sketch_at_20(&mut s);
    draw_line(&mut s, [0.0, 0.0], [50.0, 60.0]);
    circle(&mut s, [0.0, 0.0], 10.0);
    move_hole(&mut s, 1, 80.0);
    assert_end(&s, 0, 0, 80.0, 0.0);
    assert_circle(&s, 1, [80.0, 0.0], 10.0);
}

#[test]
fn a_center_partway_along_a_sketch_line_is_not_held_on_it() {
    let mut s = session();
    board(&mut s);
    draw_line(&mut s, [-100.0, 20.0], [100.0, 60.0]);
    circle(&mut s, [-50.0, 30.0], 10.0);
    assert!(!constraints(&s).iter().any(|c| c.entities().contains(&1)), "{:?}", constraints(&s));
}

#[test]
fn on_the_origin_a_holes_center_takes_over() {
    for (holes, held) in [(&[0.0][..], (0, 1)), (&[][..], (1, 0))] {
        for (command, size) in
            [("circle", json!({"center": [0, 0], "radius": 10})), ("rectangle", json!({"center": [0, 0], "size": [60, 40]}))]
        {
            let mut s = session();
            holed_board(&mut s, holes);
            sketch_at_20(&mut s);
            draw(&mut s, command, size);
            assert_eq!((origin_holds(&s), links(&s)), held, "{command}: {:?}", constraints(&s));
            let center = |c: &Constraint| matches!(c, Constraint::Coincident { b: Element::BodyPoint { at: BodySpot::Center, .. }, .. });
            assert_eq!(constraints(&s).iter().any(center), !holes.is_empty(), "{command}");
            // Drawn again, it has the same constraints in the same order, also after a later one was deleted.
            draw_line(&mut s, [60.0, 60.0], [100.0, 60.0]);
            let last = constraints(&s).len() - 1;
            assert!(matches!(constraints(&s)[last], Constraint::Horizontal { .. }), "{:?}", constraints(&s));
            s.execute("delete_constraint", &json!({"index": last})).unwrap();
            let was = constraints(&s).to_vec();
            assert_eq!(was.len(), last);
            rebuild_unchanged(&mut s);
            assert_eq!(constraints(&s), was, "{command}");
        }
    }
}

#[test]
fn points_a_hair_off_still_link() {
    let mut s = session();
    board(&mut s);
    let pts = [at(&s, -200.0, -100.0), at(&s, 200.0, -100.0), at(&s, 200.0 + 5e-4, 100.0)];
    draw(&mut s, "rectangle", json!({"points": pts}));
    assert_eq!(linked(&s), [point(0, 0), point(1, 0), point(2, 0)], "{:?}", constraints(&s));
    let third = point_of(entities(&s), point(2, 0)).unwrap();
    assert!(third.distance(uv(&s, 200.0, 100.0)) < 1e-9, "{third:?}");
    for (side, length) in entities(&s).iter().zip([400.0, 200.0, 400.0, 200.0]) {
        let [a, b] = points(side)[..] else { panic!("{side:?}") };
        assert!((a.distance(b) - length).abs() < 1e-3, "{side:?}");
    }
}

/// Two points at one corner would leave the spline a piece without a length: the second isn't linked, and the third is.
#[test]
fn a_link_that_does_not_fit_is_left_out_and_the_others_stay() {
    let mut s = session();
    board(&mut s);
    let pts = [at(&s, 200.0, 100.0), at(&s, 200.0 - 4e-4, 100.0), at(&s, -200.0, 100.0)];
    draw(&mut s, "spline", json!({"points": pts}));
    assert_eq!(linked(&s), [point(0, 0), point(0, 2)], "{:?}", constraints(&s));
    for (p, want) in points(&entities(&s)[0]).into_iter().zip(pts) {
        assert!(p.distance(DVec2::from(want)) < 1e-6, "{p:?}, not {want:?}");
    }
}

/// So narrow that taking its second corner over by a hair would swing its far end by 2 mm: only the first one links.
#[test]
fn a_link_never_turns_a_narrow_rectangle() {
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 0.1, "height": 20}));
    sketch_at_20(&mut s);
    // The first side is 0.1 long, and turned by 0.005; the second is 300 long.
    let (a, b) = (DVec2::new(-200.0, -0.05), DVec2::new(-200.0 + 5e-4, 0.05));
    let c = b - (b - a).perp().normalize() * 300.0;
    draw(&mut s, "rectangle", json!({"points": [a.to_array(), b.to_array(), c.to_array()]}));
    assert_eq!(linked(&s), [point(0, 0)], "{:?}", constraints(&s));
    for (k, want) in (0..).zip([a, b, c]) {
        let p = point_of(entities(&s), point(k, 0)).unwrap();
        assert!(p.distance(want) < 1e-6, "{p:?}, not {want:?}");
    }
}

#[test]
fn one_undo_takes_a_shape_and_its_links() {
    for (command, params, _) in on_the_board() {
        let mut s = session();
        holed_board(&mut s, &[-50.0, 50.0]);
        sketch_at_20(&mut s);
        draw(&mut s, command, params);
        s.execute("undo", &json!({})).unwrap();
        assert_eq!((entities(&s).len(), constraints(&s).len()), (0, 0), "{command}");
    }
}

#[test]
fn a_linked_circle_moves_and_keeps_its_radius() {
    let mut s = session();
    board(&mut s);
    circle(&mut s, [200.0, 100.0], 10.0);
    grow(&mut s);
    assert_eq!(links(&s), 1);
    assert_circle(&s, 0, [300.0, 100.0], 10.0);
}

#[test]
fn a_rectangle_with_one_link_moves_whole() {
    let mut s = session();
    board(&mut s);
    let (corner, opposite) = (at(&s, 200.0, 100.0), at(&s, 150.0, 60.0));
    draw(&mut s, "rectangle", json!({"corner": corner, "opposite": opposite}));
    assert_eq!(links(&s), 1);
    grow(&mut s);
    assert_eq!(links(&s), 1);
    assert_rectangle(&s, [300.0, 100.0], [250.0, 60.0]);
}

#[test]
fn a_rectangle_linked_at_two_corners_widens_and_stays_level() {
    let mut s = session();
    board(&mut s);
    let (corner, opposite) = (at(&s, -200.0, -100.0), at(&s, 200.0, 100.0));
    draw(&mut s, "rectangle", json!({"corner": corner, "opposite": opposite}));
    grow(&mut s);
    assert_eq!(links(&s), 2);
    assert_rectangle(&s, [-300.0, -100.0], [300.0, 100.0]);
}

#[test]
fn a_turned_rectangle_lets_go_rather_than_tilt() {
    let mut s = session();
    board(&mut s);
    let (a, b) = (uv(&s, -200.0, -100.0), uv(&s, 200.0, 100.0));
    let c = b + (b - a).perp().normalize() * 50.0;
    draw(&mut s, "rectangle", json!({"points": [a.to_array(), b.to_array(), c.to_array()]}));
    assert_eq!(links(&s), 2, "{:?}", constraints(&s));
    let was = s.active_sketch().unwrap().clone();
    grow(&mut s);
    assert_eq!(links(&s), 0, "{:?}", constraints(&s));
    assert_same_curves(&s, &was);
}

/// Its first corner is on a hole and the two others placed are partway along the board's side: they slide along it when the
/// hole moves, and the rectangle stays level and as high as it was.
#[test]
fn a_rectangles_corners_slide_along_an_edge_to_keep_it_level() {
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    solid(&mut s, json!({"kind": "cylinder", "at": [0, 30, -5], "diameter": 10, "height": 40, "result": "subtract"}));
    sketch_at_20(&mut s);
    draw(&mut s, "rectangle", json!({"points": [[0, 30], [200, 30], [200, 60]]}));
    assert_eq!(linked(&s), [point(0, 0), point(1, 0), point(2, 0)], "{:?}", constraints(&s));
    for (hole, opposite) in [([0.0, 40.0], [200.0, 70.0]), ([10.0, 20.0], [200.0, 50.0])] {
        change_step(&mut s, 1, json!({"at": [hole[0], hole[1], -5]}));
        assert_eq!(linked(&s), [point(0, 0), point(1, 0), point(2, 0)], "{:?}", constraints(&s));
        assert_rectangle(&s, hole, opposite);
    }
}

#[test]
fn a_rectangle_held_on_the_origin_grows_about_it() {
    let mut s = session();
    board(&mut s);
    let center = at(&s, 0.0, 0.0);
    draw(&mut s, "rectangle", json!({"center": center, "size": [400, 200]}));
    assert_eq!((origin_holds(&s), links(&s)), (1, 1), "{:?}", constraints(&s));
    grow(&mut s);
    assert_eq!((origin_holds(&s), links(&s)), (1, 1), "{:?}", constraints(&s));
    assert_rectangle(&s, [-300.0, -100.0], [300.0, 100.0]);
}

#[test]
fn a_polygon_turns_and_grows_with_its_links() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    sketch_at_20(&mut s);
    draw(&mut s, "polygon", json!({"center": [50, 0], "radius": 150, "sides": 5, "angle": 0}));
    grow(&mut s);
    assert_eq!(links(&s), 2);
    let SketchEntity::Polygon { center, radius, angle, sides: 5, .. } = entities(&s)[0] else { panic!("{:?}", entities(&s)) };
    assert!(center.distance(DVec2::new(50.0, 0.0)) < 1e-4 && (radius - 250.0).abs() < 1e-4 && angle.abs() < 1e-6, "{:?}", entities(&s));
}

/// The first five curves are a slot between these centers.
fn assert_slot(s: &Session, a: [f64; 2], b: [f64; 2], r: f64) {
    for (el, to) in [(point(4, 0), a), (point(3, 2), a), (point(4, 1), b), (point(1, 2), b)] {
        assert_at(s, el, to);
    }
    for k in [1, 3] {
        let radius = shapecraft_doc::constraints::curve(&entities(s)[k]).unwrap().1;
        assert!((radius - r).abs() < 1e-6, "{radius}");
    }
}

#[test]
fn a_slot_between_two_holes_follows_both() {
    let mut s = session();
    holed_board(&mut s, &[-50.0]);
    // (Wider than the first: a hole that moves lets go when another could be taken for it.)
    solid(&mut s, json!({"kind": "cylinder", "at": [50, 0, -5], "diameter": 14, "height": 40, "result": "subtract"}));
    sketch_at_20(&mut s);
    draw(&mut s, "slot", json!({"a": [-50, 0], "b": [50, 0], "radius": 8}));
    move_hole(&mut s, 2, 80.0);
    assert_eq!(links(&s), 2);
    assert_slot(&s, [-50.0, 0.0], [80.0, 0.0], 8.0);
}

#[test]
fn a_slots_linked_middle_moves_it_whole() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    sketch_at_20(&mut s);
    draw(&mut s, "slot", json!({"middle": [50, 0], "b": [90, 0], "radius": 8}));
    assert_eq!(links(&s), 1);
    move_hole(&mut s, 1, 80.0);
    assert_eq!(links(&s), 1);
    assert_slot(&s, [40.0, 0.0], [120.0, 0.0], 8.0);
}

#[test]
fn a_splines_free_points_go_along() {
    for control in [false, true] {
        let mut s = session();
        board(&mut s);
        let pts = [at(&s, -200.0, 100.0), at(&s, 0.0, 60.0), at(&s, 200.0, 100.0)];
        draw(&mut s, "spline", json!({"points": pts, "control": control}));
        assert_eq!(links(&s), 2);
        grow(&mut s);
        assert_eq!(links(&s), 2);
        for (i, to) in (0..).zip([[-300.0, 100.0], [0.0, 60.0], [300.0, 100.0]]) {
            assert_at(&s, point(0, i), to);
        }
    }
}

#[test]
fn a_shape_whose_body_is_gone_stays_as_drawn() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    sketch_at_20(&mut s);
    circle(&mut s, [50.0, 0.0], 10.0);
    for on in [false, true] {
        turn_step_1(&mut s, on);
        assert_eq!(links(&s), usize::from(on), "{:?}", constraints(&s));
        assert_circle(&s, 0, [50.0, 0.0], 10.0);
    }
}

#[test]
fn a_typed_radius_stays_when_the_linked_circle_moves() {
    let mut s = session();
    board(&mut s);
    circle(&mut s, [200.0, 100.0], 10.0);
    s.execute("constrain", &json!({"kind": "radius", "entities": [0], "value": 12})).unwrap();
    grow(&mut s);
    no_errors(&s);
    assert_eq!(links(&s), 1, "{:?}", constraints(&s));
    assert_circle(&s, 0, [300.0, 100.0], 12.0);
}

#[test]
fn shapes_with_links_are_saved_and_loaded() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    sketch_at_20(&mut s);
    for (command, params) in [
        ("circle", json!({"center": [200, 100], "radius": 10})),
        ("ellipse", json!({"center": [200, 0], "rx": 20, "ry": 10})),
        ("rectangle", json!({"corner": [-200, -100], "opposite": [-150, -60]})),
        ("polygon", json!({"center": [50, 0], "radius": 30, "sides": 6})),
        ("slot", json!({"a": [-200, 50], "b": [-120, 50], "radius": 8})),
        ("spline", json!({"points": [[-200, 100], [0, 60], [200, -100]]})),
    ] {
        let before = links(&s);
        draw(&mut s, command, params);
        assert!(links(&s) > before, "{command}: {:?}", constraints(&s));
    }
    s.execute("exit_sketching", &json!({})).unwrap();
    let mut loaded = saved_and_loaded(&mut s, "shapes");
    reopen(&mut s);
    reopen(&mut loaded);
    let was = entities(&s).to_vec();
    grow(&mut s);
    grow(&mut loaded);
    assert_eq!(links(&s), 7, "{:?}", constraints(&s));
    assert_eq!(constraints(&loaded), constraints(&s));
    assert_same_curves(&loaded, s.active_sketch().unwrap());
    let moved = |(a, b): (&SketchEntity, &SketchEntity)| a != b;
    // (The hexagon is on the hole, which stays where it is.)
    assert_eq!(was.iter().zip(entities(&s)).filter(|p| moved(*p)).count(), 12);
}

/// What only a replay uses is ignored in a live call, and isn't kept from one.
#[test]
fn a_live_shape_ignores_what_a_replay_uses() {
    let mut s = session();
    board(&mut s);
    let given = json!({"center": [10, 20], "radius": 5});
    let link = json!({"kind": "coincident", "a": point(0, 0), "b": {"kind": "body_corner", "body": 1, "edges": [0, 1], "u": 0, "v": 0}});
    for hold in [None, Some(true)] {
        let mut given = given.clone();
        if let Some(hold) = hold {
            given["hold"] = json!(hold);
        }
        let mut with_record = given.clone();
        with_record["entity"] = json!(0);
        with_record["holds"] = json!([link]);
        with_record["joins"] = json!([]);
        s.execute("circle", &with_record).unwrap();
        assert_eq!(links(&s), 0);
        assert_eq!(last_logged(&s), given);
        s.execute("undo", &json!({})).unwrap();
    }
}

/// Records that don't fit the shape are left alone: it's drawn by its plain params.
#[test]
fn a_shape_with_a_bad_record_replays_plainly() {
    let mut s = session();
    board(&mut s);
    draw_line(&mut s, [-100.0, 20.0], [0.0, 60.0]);
    let (corner, opposite) = (at(&s, 200.0, 100.0), at(&s, 150.0, 60.0));
    draw(&mut s, "rectangle", json!({"corner": corner, "opposite": opposite}));
    let good = last_logged(&s);
    let link = good["holds"][0].clone();
    let with = |key: &str, el: Value| {
        let mut link = link.clone();
        link[key] = el;
        json!([link])
    };
    let bad = [
        ("hold", Value::Null),
        ("entity", json!(0)),
        ("entity", json!(-1)),
        ("entity", Value::Null),
        ("holds", json!("x")),
        ("holds", json!([link, link, link])),
        ("holds", json!([link, link])),
        ("holds", with("a", json!(point(1, 9)))),
        ("holds", with("a", json!(point(0, 0)))),
        ("holds", with("a", json!(point(5, 0)))),
        ("holds", with("a", json!(Element::Center { lines: [1, 1, 1, 1] }))),
        ("holds", with("b", json!(point(0, 0)))),
        ("holds", with("kind", json!("midpoint"))),
        ("holds", json!([{"kind": "lock", "entity": 1}])),
        ("joins", json!([[point(1, 0), point(1, 1)]])),
        ("joins", json!([[point(1, 0), point(0, 7)]])),
        ("joins", json!([[point(0, 0), point(0, 1)]])),
        ("joins", json!([[point(1, 0), Element::Origin { u: 0, v: 0 }]])),
    ];
    for (key, value) in bad {
        let mut s = s.fork();
        let params = s.doc.history.last_mut().unwrap().entries.last_mut().unwrap().params.as_object_mut().unwrap();
        match &value {
            Value::Null => params.remove(key),
            _ => params.insert(key.into(), value.clone()),
        };
        grow(&mut s);
        assert_eq!(links(&s), 0, "{key} {value}: {:?}", constraints(&s));
        for (index, p) in [(0, [150.0, 60.0]), (2, [200.0, 100.0])] {
            assert_at(&s, point(1 + index, 0), p);
        }
    }
    grow(&mut s);
    assert_eq!(links(&s), 1);
    assert_at(&s, point(3, 0), [300.0, 100.0]);
}

/// Where two rectangles share a side, each line belongs to the one it was drawn with.
#[test]
fn curves_are_told_apart_by_shape() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    for (command, params) in [
        ("rectangle", json!({"corner": [0, 0], "opposite": [20, 10]})),
        ("rectangle", json!({"corner": [20, 0], "opposite": [40, 10]})),
        ("line", json!({"a": [40, 10], "b": [60, 30]})),
        ("slot", json!({"a": [0, 50], "b": [30, 50], "radius": 5})),
        ("circle", json!({"center": [0, 50], "radius": 2})),
        ("arc", json!({"a": [0, 80], "mid": [5, 85], "b": [10, 80]})),
        ("text", json!({"at": [0, 100], "text": "A", "size": 5})),
    ] {
        s.execute(command, &params).unwrap();
    }
    let of = |k: u32| shape_of(entities(&s), constraints(&s), k);
    for (first, k) in (0..4).map(|k| (0, k)).chain((4..8).map(|k| (4, k))) {
        let Some(Shape::Rectangle(mut lines)) = of(k) else { panic!("{k}: {:?}", of(k)) };
        lines.sort_unstable();
        assert_eq!(lines, [0, 1, 2, 3].map(|i| first + i), "{k}");
    }
    for k in 9..14 {
        assert_eq!(of(k), Some(Shape::Slot([9, 10, 11, 12, 13])));
    }
    assert_eq!(of(14), Some(Shape::One(14)));
    assert_eq!([8, 15, 16, 99].map(of), [None; 4]);
}

/// Corners that disagree about a side by a hair: the first one counts. By more, or with no size left: it can't be done.
#[test]
fn a_rectangle_is_fitted_only_along_its_sides() {
    let sides = SketchEntity::rectangle_lines(DVec2::ZERO, DVec2::new(20.0, 10.0));
    let fit = |to: &[(Element, [f64; 2])]| {
        let to: Vec<_> = to.iter().map(|(el, p)| (*el, DVec2::from(*p))).collect();
        let sides = moved(&sides, &Shape::Rectangle([0, 1, 2, 3]), &to)?;
        Some([sides[0].1.clone(), sides[1].1.clone(), sides[2].1.clone(), sides[3].1.clone()])
    };
    let rectangle = |a: [f64; 2], b: [f64; 2]| Some(SketchEntity::rectangle_lines(DVec2::from(a), DVec2::from(b)));
    let middle = Element::Center { lines: [0, 1, 2, 3] };
    assert_eq!(fit(&[]), rectangle([0.0, 0.0], [20.0, 10.0]));
    assert_eq!(fit(&[(point(1, 1), [30.0, 12.0])]), rectangle([10.0, 2.0], [30.0, 12.0]));
    assert_eq!(fit(&[(point(0, 0), [0.0, 0.0]), (point(0, 1), [40.0, 5e-4])]), rectangle([0.0, 0.0], [40.0, 10.0]));
    assert_eq!(fit(&[(middle, [10.0, 5.0]), (point(2, 0), [30.0, 20.0])]), rectangle([-10.0, -10.0], [30.0, 20.0]));
    assert_eq!(fit(&[(point(0, 0), [0.0, 0.0]), (point(0, 1), [40.0, 0.1])]), None);
    assert_eq!(fit(&[(point(0, 0), [0.0, 0.0]), (point(2, 0), [-5.0, 10.0])]), None);
    assert_eq!(fit(&[(Element::Center { lines: [0, 1, 2, 4] }, [0.0, 0.0])]), None);
}
