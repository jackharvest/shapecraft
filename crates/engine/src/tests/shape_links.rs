//! Shapes drawn with "hold" on a body link to it by the points placed.

use glam::DVec2;
use serde_json::{Value, json};
use shapecraft_doc::constraints::{point_of, points, with_point};
use shapecraft_doc::{BodySpot, Constraint, Element, Pick, SketchEntity};

use super::links::{
    assert_end, assert_same_curves, board, change_step, draw as draw_line, edit_first_step, holed_board, last_logged, links, move_hole,
    no_errors, origin_holds, rebuild_unchanged, reopen, saved_and_loaded, sketch_across, sketch_at_20, solid, turn_step_1, uv,
};
use super::session;
use crate::Session;
use crate::links::joins_of;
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

/// The curves edited, for `set_entity`.
fn edits(curves: impl IntoIterator<Item = (u32, SketchEntity)>) -> Value {
    curves.into_iter().map(|(k, e)| json!([k, e])).collect()
}

/// Moves the shape so that these points of it are there, and drops it by the last one with "hold".
fn drop_by(s: &mut Session, to: &[(Element, [f64; 2])]) {
    let (el, _) = *to.last().unwrap();
    let hold = match el {
        Element::Center { lines } => json!({"center": lines}),
        Element::Point { entity, index } => json!([entity, index]),
        _ => panic!("{el:?}"),
    };
    let to: Vec<_> = to.iter().map(|(el, [x, y])| (*el, uv(s, *x, *y))).collect();
    let curves = match shape_of(entities(s), constraints(s), el.curves()[0]) {
        Some(shape) => moved(entities(s), &shape, &to).unwrap(),
        None => {
            let Element::Point { entity, index } = el else { panic!("{el:?}") };
            vec![(entity, with_point(&entities(s)[entity as usize], index as usize, to[0].1).unwrap())]
        }
    };
    let id = s.active_sketch.unwrap();
    s.execute("set_entity", &json!({"sketch": id.0, "entities": edits(curves), "hold": hold})).unwrap();
}

/// The rectangle with these opposite corners, for `set_entity`.
fn sides(s: &Session, a: [f64; 2], b: [f64; 2]) -> Vec<(u32, SketchEntity)> {
    (0..).zip(SketchEntity::rectangle_lines(uv(s, a[0], a[1]), uv(s, b[0], b[1]))).collect()
}

const MIDDLE: Element = Element::Center { lines: [0, 1, 2, 3] };

#[test]
fn a_dropped_key_point_links() {
    let polygon = json!({"center": [-60, 40], "radius": 20, "sides": 6, "angle": 0});
    let rectangle = json!({"corner": [-90, 30], "opposite": [-50, 60]});
    for (command, params, el) in [
        ("circle", json!({"center": [-60, 40], "radius": 8}), point(0, 0)),
        ("ellipse", json!({"center": [-60, 40], "rx": 20, "ry": 10}), point(0, 0)),
        ("polygon", polygon.clone(), point(0, 0)),
        ("polygon", polygon, point(0, 3)),
        ("spline", json!({"points": [[-90, 30], [-60, 50], [-30, 30]]}), point(0, 1)),
        ("spline", json!({"points": [[-90, 30], [-60, 50], [-30, 30]], "control": true}), point(0, 1)),
        ("slot", json!({"a": [-90, 40], "b": [-50, 40], "radius": 8}), point(4, 0)),
        ("slot", json!({"a": [-90, 40], "b": [-50, 40], "radius": 8}), point(1, 2)),
        ("rectangle", rectangle.clone(), point(2, 0)),
        ("rectangle", rectangle, MIDDLE),
        ("arc", json!({"a": [-90, 40], "mid": [-60, 70], "b": [-30, 40]}), point(0, 2)),
    ] {
        for to in [[50.0, 0.0], [200.0, 100.0]] {
            let mut s = session();
            holed_board(&mut s, &[50.0]);
            sketch_at_20(&mut s);
            s.execute(command, &params).unwrap();
            assert_eq!(links(&s), 0);
            let was = s.active_sketch().unwrap().clone();
            drop_by(&mut s, &[(el, to)]);
            assert_eq!(linked(&s), [el], "{command} {to:?}: {:?}", constraints(&s));
            assert_at(&s, el, to);
            let dropped = s.active_sketch().unwrap().clone();
            let mut rebuilt = s.fork();
            rebuild_unchanged(&mut rebuilt);
            assert_same_curves(&rebuilt, &dropped);
            assert_eq!(constraints(&rebuilt), dropped.constraints, "{command} {to:?}");
            s.execute("undo", &json!({})).unwrap();
            assert_eq!((entities(&s), constraints(&s)), (&was.entities[..], &was.constraints[..]), "{command}: one undo");
        }
    }
}

/// Drawn away from the body and dropped into place, a shape goes with the body just as one drawn there does.
#[test]
fn a_dropped_shape_rebuilds_as_a_drawn_one() {
    type Drops<'a> = &'a [&'a [(Element, [f64; 2])]];
    let (right, left) = ([200.0, 100.0], [-200.0, 100.0]);
    let cases: [(&str, Value, Value, Drops); 8] = [
        ("circle", json!({"center": [30, 40], "radius": 8}), json!({"center": right, "radius": 8}), &[&[(point(0, 0), right)]]),
        (
            "rectangle",
            json!({"corner": [30, 20], "opposite": [80, 60]}),
            json!({"corner": right, "opposite": [150, 60]}),
            &[&[(point(2, 0), right)]],
        ),
        (
            "rectangle",
            json!({"corner": [30, 20], "opposite": [80, 60]}),
            json!({"corner": right, "opposite": [-200, -100]}),
            &[&[(point(2, 0), right)], &[(point(2, 0), right), (point(0, 0), [-200.0, -100.0])]],
        ),
        ("rectangle", json!({"corner": [30, 20], "opposite": [80, 60]}), json!({"center": right, "size": [50, 40]}), &[&[(MIDDLE, right)]]),
        (
            "slot",
            json!({"a": [30, 20], "b": [70, 60], "radius": 8}),
            json!({"a": [160, 60], "b": right, "radius": 8}),
            &[&[(point(4, 1), right)]],
        ),
        (
            "slot",
            json!({"a": [30, 40], "b": [80, 40], "radius": 8}),
            json!({"a": left, "b": right, "radius": 8}),
            &[&[(point(4, 1), right)], &[(point(4, 1), right), (point(4, 0), left)]],
        ),
        (
            "polygon",
            json!({"center": [30, 40], "radius": 20, "sides": 5, "angle": 0}),
            json!({"center": right, "radius": 20, "sides": 5, "angle": 0}),
            &[&[(point(0, 0), right)]],
        ),
        (
            "polygon",
            json!({"center": [30, 40], "radius": 20, "sides": 5, "angle": 0}),
            json!({"center": left, "radius": 400, "sides": 5, "angle": 0}),
            &[&[(point(0, 0), left)], &[(point(0, 0), left), (point(0, 1), right)]],
        ),
    ];
    for (command, away, there, drops) in cases {
        let session = || {
            let mut s = session();
            solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
            sketch_at_20(&mut s);
            s
        };
        let (mut drawn, mut dropped) = (session(), session());
        draw(&mut drawn, command, there);
        dropped.execute(command, &away).unwrap();
        for drop in drops {
            drop_by(&mut dropped, drop);
        }
        for step in ["as drawn", "longer"] {
            assert_eq!((links(&drawn), links(&dropped)), (drops.len(), drops.len()), "{command}, {step}: {:?}", constraints(&dropped));
            for (a, b) in entities(&dropped).iter().zip(entities(&drawn)) {
                let near = points(a).into_iter().zip(points(b)).all(|(p, q)| p.distance(q) < 1e-6);
                assert!(near, "{command}, {step}: {a:?}, not {b:?}");
            }
            if step == "as drawn" {
                grow(&mut drawn);
                grow(&mut dropped);
            }
        }
    }
}

/// Only the sides that change are given, as a drag does.
#[test]
fn a_linked_rectangle_resized_later_still_follows() {
    let mut s = session();
    board(&mut s);
    let (corner, opposite) = (at(&s, 200.0, 100.0), at(&s, 150.0, 60.0));
    draw(&mut s, "rectangle", json!({"corner": corner, "opposite": opposite}));
    let id = s.active_sketch.unwrap();
    let was = entities(&s).to_vec();
    let changed = sides(&s, [120.0, 60.0], [200.0, 100.0]).into_iter().filter(|(k, e)| was[*k as usize] != *e);
    let changed = edits(changed);
    assert_eq!(changed.as_array().unwrap().len(), 3);
    s.execute("set_entity", &json!({"sketch": id.0, "entities": changed, "keep_sizes": true})).unwrap();
    assert_rectangle(&s, [120.0, 60.0], [200.0, 100.0]);
    grow(&mut s);
    assert_eq!(links(&s), 1, "{:?}", constraints(&s));
    assert_rectangle(&s, [220.0, 60.0], [300.0, 100.0]);
}

/// The curves are these ones moved by (x, y).
fn assert_moved(s: &Session, was: &[SketchEntity], [x, y]: [f64; 2]) {
    let by = uv(s, x, y) - uv(s, 0.0, 0.0);
    for (a, b) in was.iter().zip(entities(s)) {
        let along = |(p, q): (DVec2, DVec2)| (q - p).distance(by) < 1e-4;
        assert!(points(a).into_iter().zip(points(b)).all(along), "{a:?}, then {b:?}");
    }
}

/// A linked rectangle is given a width, then its other corner is dragged with the line that starts there.
#[test]
fn a_typed_width_and_a_line_at_a_corner_go_along() {
    let mut s = session();
    board(&mut s);
    let (corner, opposite) = (at(&s, 200.0, 100.0), at(&s, 150.0, 60.0));
    draw(&mut s, "rectangle", json!({"corner": corner, "opposite": opposite}));
    s.execute("constrain", &json!({"kind": "horizontal_vertical", "entities": [0]})).unwrap();
    s.execute("constrain", &json!({"kind": "distance", "entities": [0], "value": 70})).unwrap();
    let was = entities(&s).to_vec();
    let [a, b] = points(&was[0])[..] else { panic!("{was:?}") };
    assert!((a.distance(b) - 70.0).abs() < 1e-6, "{was:?}");
    grow(&mut s);
    assert_eq!(links(&s), 1, "{:?}", constraints(&s));
    assert_moved(&s, &was, [100.0, 0.0]);
    edit_first_step(&mut s, json!({"length": 400}));
    draw_line(&mut s, [130.0, 60.0], [100.0, 10.0]);
    let id = s.active_sketch.unwrap();
    let (a, b) = (uv(&s, 130.0, 40.0), uv(&s, 100.0, 10.0));
    let dragged = sides(&s, [130.0, 40.0], [200.0, 100.0]).into_iter().chain([(4, SketchEntity::Line { a, b })]);
    s.execute("set_entity", &json!({"sketch": id.0, "entities": edits(dragged), "keep_sizes": true})).unwrap();
    assert_rectangle(&s, [130.0, 40.0], [200.0, 100.0]);
    grow(&mut s);
    assert_eq!(links(&s), 1, "{:?}", constraints(&s));
    assert_rectangle(&s, [230.0, 40.0], [300.0, 100.0]);
    // The line starts at the corner still, and ends where it did.
    assert_end(&s, 4, 0, 230.0, 40.0);
    assert_end(&s, 4, 1, 100.0, 10.0);
}

/// Resizing a circle that slides on the board's side leaves its center where the moved body has taken it.
#[test]
fn a_sliding_center_stays_on_its_edge_after_a_resize() {
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    sketch_at_20(&mut s);
    circle(&mut s, [200.0, 50.0], 10.0);
    let id = s.active_sketch.unwrap();
    let value = json!({"type": "circle", "center": [200, 50], "radius": 25});
    s.execute("set_entity", &json!({"sketch": id.0, "entity": 0, "value": value})).unwrap();
    edit_first_step(&mut s, json!({"at": [30, 40, 0]}));
    assert_eq!(links(&s), 1);
    assert_circle(&s, 0, [230.0, 90.0], 25.0);
}

#[test]
fn a_center_dropped_on_a_sketch_point_joins_it() {
    for (command, params, el) in [
        ("circle", json!({"center": [30, 40], "radius": 8}), point(1, 0)),
        ("polygon", json!({"center": [30, 40], "radius": 20, "sides": 5}), point(1, 0)),
        ("polygon", json!({"center": [30, 40], "radius": 20, "sides": 5}), point(1, 3)),
        ("spline", json!({"points": [[30, 40], [50, 60], [70, 40]]}), point(1, 2)),
        ("rectangle", json!({"corner": [30, 20], "opposite": [80, 60]}), Element::Center { lines: [1, 2, 3, 4] }),
        ("arc", json!({"a": [30, 40], "mid": [60, 70], "b": [90, 40]}), point(1, 2)),
    ] {
        let mut s = session();
        solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
        sketch_at_20(&mut s);
        draw_line(&mut s, [20.0, -30.0], [200.0, 100.0]);
        s.execute(command, &params).unwrap();
        drop_by(&mut s, &[(el, [200.0, 100.0])]);
        assert_eq!(linked(&s), [point(0, 1)], "{command}: {:?}", constraints(&s));
        let was = entities(&s).to_vec();
        grow(&mut s);
        assert_eq!(linked(&s), [point(0, 1)], "{command}");
        // The whole shape goes along, its size unchanged.
        for (a, b) in was.iter().zip(entities(&s)).skip(1) {
            let along = |(p, q): (DVec2, DVec2)| (q - p).distance(DVec2::new(100.0, 0.0)) < 1e-4;
            assert!(points(a).into_iter().zip(points(b)).all(along), "{command} {el:?}: {a:?}, then {b:?}");
        }
    }
}

#[test]
fn a_linked_center_cant_be_dragged_off() {
    let mut s = session();
    board(&mut s);
    circle(&mut s, [200.0, 100.0], 10.0);
    let (id, to) = (s.active_sketch.unwrap(), at(&s, 230.0, 100.0));
    let value = json!({"type": "circle", "center": to, "radius": 10});
    for hold in [Value::Null, json!([0, 0])] {
        // (The edit is accepted, and the link has the circle stay.)
        s.execute("set_entity", &json!({"sketch": id.0, "entity": 0, "value": value, "hold": hold})).unwrap();
        assert_eq!(links(&s), 1);
        assert_circle(&s, 0, [200.0, 100.0], 10.0);
    }
}

#[test]
fn a_drop_that_conflicts_moves_without_linking() {
    let mut s = session();
    board(&mut s);
    let center = at(&s, 30.0, 40.0);
    s.execute("circle", &json!({"center": center, "radius": 10})).unwrap();
    s.execute("constrain", &json!({"kind": "lock", "elements": [point(0, 0)]})).unwrap();
    let was = constraints(&s).to_vec();
    assert!(matches!(was[..], [Constraint::LockPoint { .. }]), "{was:?}");
    let id = s.active_sketch.unwrap();
    // (Its radius changes with the drop, so there's something left of the edit.)
    let value = json!({"type": "circle", "center": at(&s, 200.0, 100.0), "radius": 15});
    s.execute("set_entity", &json!({"sketch": id.0, "entity": 0, "value": value, "hold": [0, 0]})).unwrap();
    assert_eq!(constraints(&s), was);
    assert_circle(&s, 0, [30.0, 40.0], 15.0);
}

/// With a corner linked already, holding the middle too would stretch the rectangle: it's as without "hold".
#[test]
fn a_drop_that_would_stretch_a_shape_links_nothing() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    sketch_at_20(&mut s);
    draw(&mut s, "rectangle", json!({"corner": [200, 100], "opposite": [150, 60]}));
    let id = s.active_sketch.unwrap();
    let mut edit = json!({"sketch": id.0, "entities": edits(sides(&s, [25.0, -20.0], [75.0, 20.0]))});
    let mut plain = s.fork();
    plain.execute("set_entity", &edit).unwrap();
    edit["hold"] = json!({"center": [0, 1, 2, 3]});
    s.execute("set_entity", &edit).unwrap();
    assert_eq!(links(&s), 1, "{:?}", constraints(&s));
    assert_eq!(entities(&s), entities(&plain));
}

#[test]
fn hold_must_name_a_key_point() {
    let mut s = session();
    board(&mut s);
    let (corner, opposite) = (at(&s, 30.0, 20.0), at(&s, 80.0, 60.0));
    s.execute("rectangle", &json!({"corner": corner, "opposite": opposite})).unwrap();
    s.execute("text", &json!({"at": [0, 100], "text": "A", "size": 5})).unwrap();
    let id = s.active_sketch.unwrap();
    let curves = edits(sides(&s, [160.0, 60.0], [200.0, 100.0]));
    for hold in [json!([0, 99]), json!([9, 0]), json!([4, 0]), json!({"center": [0, 1, 2, 9]}), json!({"center": [0, 1, 2, 2]}), json!("x")]
    {
        let was = s.doc.sketches.clone();
        let done = s.execute("set_entity", &json!({"sketch": id.0, "entities": curves, "hold": hold}));
        assert!(matches!(done, Err(crate::EngineError::BadParams(_))), "{hold}");
        assert_eq!(s.doc.sketches, was, "{hold}");
    }
}

/// Entries saved before shapes were moved whole, a rectangle's corner dropped and then its side pushed, still turn it.
#[test]
fn ends_dropped_before_this_replay_as_they_did() {
    let lines = |a: [f64; 2], b: [f64; 2]| edits((0..).zip(SketchEntity::rectangle_lines(DVec2::from(a), DVec2::from(b))));
    let corner = json!({"kind": "body_corner", "body": 1, "edges": [5, 11], "u": 200_000_000, "v": 100_000_000});
    let dropped = json!({"sketch": 2, "hold": [2, 0], "holds": [{"kind": "coincident", "a": point(2, 0), "b": corner}], "sizes": [],
        "was": lines([100.0, 20.0], [150.0, 60.0]), "entities": lines([100.0, 20.0], [200.0, 100.0])});
    let pushed = json!({"sketch": 2, "sizes": [], "keep_sizes": true,
        "was": lines([100.0, 20.0], [200.0, 100.0]), "entities": lines([70.0, 20.0], [200.0, 100.0])});
    let once = [[140.56626729, 20.24012700], [246.20470273, -25.16334856], [300.0, 100.0], [194.36156456, 145.40347556]];
    let twice = [[113.48215800, 17.44852675], [278.63605143, -13.60847970], [300.0, 100.0], [134.84610657, 131.05700645]];
    for (count, corners) in [(1, once), (2, twice)] {
        let mut s = session();
        solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
        let sketch = sketch_at_20(&mut s);
        assert_eq!((s.doc.bodies[0].id.0, sketch.0), (1, 2));
        s.execute("rectangle", &json!({"corner": [100, 20], "opposite": [150, 60]})).unwrap();
        for (now, old) in [([100.0, 20.0], &dropped), ([70.0, 20.0], &pushed)].into_iter().take(count) {
            let values = lines(now, [200.0, 100.0]);
            s.execute("set_entity", &json!({"sketch": 2, "entities": values, "hold": old.get("hold")})).unwrap();
            // (The edges the link names, as they are recorded with it, stay.)
            s.doc.history.last_mut().unwrap().entries.last_mut().unwrap().params = old.clone();
        }
        grow(&mut s);
        assert_eq!(links(&s), 1);
        for (k, want) in (0..).zip(corners) {
            let p = point_of(entities(&s), point(k, 0)).unwrap();
            assert!(p.distance(DVec2::from(want)) < 1e-4, "{count}: corner {k}: {p:?}, not {want:?}");
        }
    }
}

/// What only a replay uses is ignored in a live edit, and isn't kept from one.
#[test]
fn a_live_edit_ignores_the_mark_of_a_whole_shape() {
    let mut s = session();
    board(&mut s);
    s.execute("circle", &json!({"center": [10, 20], "radius": 5})).unwrap();
    let id = s.active_sketch.unwrap();
    let given = json!({"sketch": id.0, "entity": 0, "value": {"type": "circle", "center": [10, 20], "radius": 6}});
    let mut marked = given.clone();
    marked["whole"] = json!(true);
    marked["still"] = json!([0]);
    s.execute("set_entity", &marked).unwrap();
    assert_eq!(last_logged(&s), given);
    s.execute("constrain", &json!({"kind": "radius", "entities": [0], "value": 7, "whole": true, "still": [0]})).unwrap();
    assert_eq!(last_logged(&s), json!({"kind": "radius", "entities": [0], "value": 7}));
}

/// Records of a drop that don't fit are left alone: no step fails, and the curves stay finite.
#[test]
fn a_drop_with_a_bad_record_replays_plainly() {
    let mut s = session();
    board(&mut s);
    let (corner, opposite) = (at(&s, 30.0, 20.0), at(&s, 80.0, 60.0));
    s.execute("rectangle", &json!({"corner": corner, "opposite": opposite})).unwrap();
    drop_by(&mut s, &[(MIDDLE, [200.0, 100.0])]);
    let good = last_logged(&s);
    assert_eq!(good["whole"], json!(true), "{good}");
    let bad = [
        ("was", json!("x")),
        ("was", json!([[0, good["was"][0][1]]])),
        ("was", json!([[9, good["was"][0][1]]])),
        ("hold", json!({"center": [0, 1, 2, 9]})),
        ("hold", json!([0, 99])),
        ("hold", json!("x")),
        ("holds", json!("x")),
        ("holds", json!([{"kind": "lock", "entity": 1}])),
        ("holds", json!([{"kind": "coincident", "a": point(0, 9), "b": good["holds"][0]["b"]}])),
        ("holds", json!([{"kind": "coincident", "a": MIDDLE, "b": point(0, 0)}])),
    ];
    let was = s.active_sketch().unwrap().clone();
    for (key, value) in bad {
        let mut s = s.fork();
        s.doc.history.last_mut().unwrap().entries.last_mut().unwrap().params[key] = value.clone();
        grow(&mut s);
        assert_eq!(links(&s), 0, "{key} {value}: {:?}", constraints(&s));
        assert_eq!(entities(&s).len(), 4);
        // (The sketch on the board's top moves with its middle, which stays in place.)
        assert_same_curves(&s, &was);
    }
    grow(&mut s);
    assert_eq!(links(&s), 1);
    assert_at(&s, MIDDLE, [300.0, 100.0]);
}

/// Dropped by two corners, a turned rectangle can't follow both without tilting further: it stays where it was dropped.
#[test]
fn a_dropped_shape_lets_go_when_its_links_no_longer_fit() {
    let mut s = session();
    board(&mut s);
    let (a, b) = (uv(&s, -200.0, -100.0), uv(&s, 200.0, 100.0));
    let c = b + (b - a).perp().normalize() * 50.0;
    s.execute("rectangle", &json!({"points": [a.to_array(), b.to_array(), c.to_array()]})).unwrap();
    drop_by(&mut s, &[(point(0, 0), [-200.0, -100.0])]);
    drop_by(&mut s, &[(point(1, 0), [200.0, 100.0])]);
    assert_eq!(links(&s), 2, "{:?}", constraints(&s));
    let was = s.active_sketch().unwrap().clone();
    grow(&mut s);
    assert_eq!(links(&s), 0, "{:?}", constraints(&s));
    assert_same_curves(&s, &was);
    edit_first_step(&mut s, json!({"length": 400}));
    assert_eq!(constraints(&s), was.constraints);
    assert_same_curves(&s, &was);
}

/// The hole its middle is on goes away and comes back.
#[test]
fn a_dropped_shape_whose_body_is_gone_stays_where_it_was_dropped() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    sketch_at_20(&mut s);
    s.execute("rectangle", &json!({"corner": [-90, 30], "opposite": [-50, 60]})).unwrap();
    drop_by(&mut s, &[(MIDDLE, [50.0, 0.0])]);
    for on in [false, true] {
        turn_step_1(&mut s, on);
        assert_eq!(links(&s), usize::from(on), "{:?}", constraints(&s));
        assert_rectangle(&s, [30.0, -15.0], [70.0, 15.0]);
    }
}

/// A rectangle has a corner on one hole and the opposite one on the end of a line that starts at another, smaller hole. When
/// that hole gets level with the first one there's no rectangle between them: the corner comes off the line, not the hole.
#[test]
fn a_corner_put_on_a_line_never_costs_the_link_of_another() {
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    for (at, diameter) in [([100, 0, -5], 10), ([150, 50, -5], 14)] {
        solid(&mut s, json!({"kind": "cylinder", "at": at, "diameter": diameter, "height": 40, "result": "subtract"}));
    }
    sketch_at_20(&mut s);
    draw_line(&mut s, [100.0, 0.0], [60.0, -50.0]);
    draw(&mut s, "rectangle", json!({"corner": [120, 30], "opposite": [150, 50]}));
    let dragged = edits(sides(&s, [100.0, 0.0], [150.0, 50.0]).into_iter().map(|(k, e)| (k + 1, e)));
    let id = s.active_sketch.unwrap();
    s.execute("set_entity", &json!({"sketch": id.0, "entities": dragged, "hold": [1, 0], "keep_sizes": true})).unwrap();
    let both = [point(0, 0), point(3, 0)];
    assert_eq!(linked(&s), both, "{:?}", constraints(&s));
    for (hole, corner) in [([80.0, 20.0], [80.0, 20.0]), ([80.0, 50.0], [100.0, 0.0])] {
        change_step(&mut s, 1, json!({"at": [hole[0], hole[1], -5]}));
        assert_eq!(linked(&s), both, "{hole:?}: {:?}", constraints(&s));
        assert_end(&s, 0, 0, hole[0], hole[1]);
        assert_at(&s, point(1, 0), corner);
        assert_at(&s, point(3, 0), [150.0, 50.0]);
    }
}

#[test]
fn dropped_shapes_are_saved_and_loaded() {
    let mut s = session();
    board(&mut s);
    let (corner, opposite) = (at(&s, 30.0, 20.0), at(&s, 80.0, 60.0));
    s.execute("rectangle", &json!({"corner": corner, "opposite": opposite})).unwrap();
    drop_by(&mut s, &[(MIDDLE, [200.0, 100.0])]);
    s.execute("exit_sketching", &json!({})).unwrap();
    let mut loaded = saved_and_loaded(&mut s, "dropped");
    reopen(&mut loaded);
    grow(&mut loaded);
    assert_eq!(links(&loaded), 1);
    assert_rectangle(&loaded, [275.0, 80.0], [325.0, 120.0]);
}

/// A rectangle is dropped by its middle so that a side of it lies on one of an earlier rectangle.
#[test]
fn a_middle_dropped_beside_another_rectangle_links() {
    let middle = Element::Center { lines: [4, 5, 6, 7] };
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [40, 40]})).unwrap();
    s.execute("rectangle", &json!({"corner": [100, 0], "opposite": [140, 40]})).unwrap();
    drop_by(&mut s, &[(middle, [-20.0, 20.0])]);
    assert_at(&s, middle, [-20.0, 20.0]);

    let mut s = session();
    holed_board(&mut s, &[50.0]);
    sketch_at_20(&mut s);
    s.execute("rectangle", &json!({"corner": [70, -20], "opposite": [110, 20]})).unwrap();
    s.execute("rectangle", &json!({"corner": [-90, 30], "opposite": [-50, 70]})).unwrap();
    drop_by(&mut s, &[(middle, [50.0, 0.0])]);
    assert_eq!(linked(&s), [middle], "{:?}", constraints(&s));
    // Another curve added costs the middle nothing.
    s.execute("line", &json!({"a": [-90, -30], "b": [-50, -60]})).unwrap();
    assert_eq!(linked(&s), [middle], "{:?}", constraints(&s));
    let was = s.active_sketch().unwrap().clone();
    rebuild_unchanged(&mut s);
    assert_same_curves(&s, &was);
    assert_eq!(constraints(&s), was.constraints);
    move_hole(&mut s, 1, 80.0);
    assert_eq!(linked(&s), [middle], "{:?}", constraints(&s));
    assert_curves_moved(&s, &was.entities, 0..4, [0.0, 0.0]);
    assert_curves_moved(&s, &was.entities, 4..8, [30.0, 0.0]);
}

/// The middle of four lines that the same edit skews can't link: the edit is as without "hold".
#[test]
fn a_middle_that_cant_link_leaves_the_edit_as_it_is() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    sketch_at_20(&mut s);
    s.execute("rectangle", &json!({"corner": [-90, 30], "opposite": [-50, 60]})).unwrap();
    let corners = [[30.0, -15.0], [60.0, -15.0], [70.0, 15.0], [40.0, 15.0]].map(DVec2::from);
    let skewed = (0..4).map(|i| (i as u32, SketchEntity::Line { a: corners[i], b: corners[(i + 1) % 4] }));
    let mut edit = json!({"sketch": s.active_sketch.unwrap().0, "entities": edits(skewed)});
    let mut plain = s.fork();
    plain.execute("set_entity", &edit).unwrap();
    edit["hold"] = json!({"center": [0, 1, 2, 3]});
    s.execute("set_entity", &edit).unwrap();
    assert_eq!((entities(&s), constraints(&s)), (entities(&plain), constraints(&plain)));
}

/// These curves are where they were in `was`, moved by (x, y) in a sketch whose (u, v) is world (x, y).
fn assert_curves_moved(s: &Session, was: &[SketchEntity], curves: std::ops::Range<usize>, by: [f64; 2]) {
    for k in curves {
        let (a, b) = (&was[k], &entities(s)[k]);
        let along = |(p, q): (DVec2, DVec2)| (q - p).distance(DVec2::from(by)) < 1e-4;
        assert!(points(a).into_iter().zip(points(b)).all(along), "curve {k}: {a:?}, then {b:?}");
    }
}

/// A sketch on the board's top with line 0 ending on its corner, linked there.
fn with_linked_line() -> Session {
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    sketch_at_20(&mut s);
    draw_line(&mut s, [20.0, -30.0], [200.0, 100.0]);
    s
}

fn grown_goes_along(mut s: Session, curves: std::ops::Range<usize>, what: &str) {
    assert_eq!(linked(&s), [point(0, 1)], "{what}: {:?}", constraints(&s));
    let was = s.active_sketch().unwrap().clone();
    let mut rebuilt = s.fork();
    rebuild_unchanged(&mut rebuilt);
    assert_same_curves(&rebuilt, &was);
    assert_eq!(constraints(&rebuilt), was.constraints, "{what}");
    grow(&mut s);
    assert_eq!(linked(&s), [point(0, 1)], "{what}: {:?}", constraints(&s));
    assert_end(&s, 0, 1, 300.0, 100.0);
    assert_curves_moved(&s, &was.entities, curves, [100.0, 0.0]);
}

#[test]
fn a_shape_dropped_on_a_linked_line_goes_along() {
    let rectangle = json!({"corner": [30, 20], "opposite": [80, 60]});
    let slot = json!({"a": [30, 20], "b": [70, 50], "radius": 8});
    for (command, params, el, count) in [
        ("rectangle", rectangle, point(1, 0), 4),
        ("slot", slot.clone(), point(5, 0), 5),
        ("slot", slot, point(2, 2), 5),
        ("circle", json!({"center": [30, 40], "radius": 8}), point(1, 0), 1),
    ] {
        let mut s = with_linked_line();
        s.execute(command, &params).unwrap();
        drop_by(&mut s, &[(el, [200.0, 100.0])]);
        grown_goes_along(s, 1..1 + count, &format!("{command} by {el:?}"));
    }
}

/// Drawn on the line's end or dropped there, a shape stays on it through later edits and typed sizes.
#[test]
fn a_shape_on_a_linked_line_resized_later_goes_along() {
    let id = |s: &Session| s.active_sketch.unwrap().0;
    for dropped in [false, true] {
        for typed in [false, true] {
            let mut s = with_linked_line();
            if dropped {
                s.execute("circle", &json!({"center": [30, 40], "radius": 10})).unwrap();
                drop_by(&mut s, &[(point(1, 0), [200.0, 100.0])]);
            } else {
                circle(&mut s, [200.0, 100.0], 10.0);
            }
            if typed {
                s.execute("constrain", &json!({"kind": "radius", "entities": [1], "value": 25})).unwrap();
            } else {
                let value = json!({"type": "circle", "center": [200, 100], "radius": 25});
                let edit = json!({"sketch": id(&s), "entity": 1, "value": value});
                s.execute("set_entity", &edit).unwrap();
            }
            assert_circle(&s, 1, [200.0, 100.0], 25.0);
            let mut grown = s.fork();
            grown_goes_along(s, 1..2, &format!("dropped: {dropped}, typed: {typed}"));
            grow(&mut grown);
            assert_circle(&grown, 1, [300.0, 100.0], 25.0);
        }
    }
    // By its middle, then resized about it.
    let mut s = with_linked_line();
    s.execute("rectangle", &json!({"corner": [30, 20], "opposite": [80, 60]})).unwrap();
    drop_by(&mut s, &[(Element::Center { lines: [1, 2, 3, 4] }, [200.0, 100.0])]);
    let larger = edits(sides(&s, [160.0, 70.0], [240.0, 130.0]).into_iter().map(|(k, e)| (k + 1, e)));
    let edit = json!({"sketch": id(&s), "entities": larger});
    s.execute("set_entity", &edit).unwrap();
    grown_goes_along(s, 1..5, "a rectangle about its middle");
}

/// The end of a line that a rectangle's corner is on is dropped on the board's corner: both go there, and along with it.
#[test]
fn a_rectangle_taken_along_by_a_dropped_line_stays_whole() {
    for line_first in [true, false] {
        let mut s = session();
        solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
        sketch_at_20(&mut s);
        let line = json!({"a": [20, -30], "b": [80, 60]});
        let rectangle = json!({"corner": [30, 20], "opposite": [80, 60]});
        let (k, first) = if line_first { (0, 1) } else { (4, 0) };
        for (command, params) in
            if line_first { [("line", line), ("rectangle", rectangle)] } else { [("rectangle", rectangle), ("line", line)] }
        {
            s.execute(command, &params).unwrap();
        }
        let sides = SketchEntity::rectangle_lines(DVec2::new(150.0, 60.0), DVec2::new(200.0, 100.0));
        let line = SketchEntity::Line { a: DVec2::new(20.0, -30.0), b: DVec2::new(200.0, 100.0) };
        let all = edits((first..).zip(sides).chain([(k, line)]));
        let edit = json!({"sketch": s.active_sketch.unwrap().0, "entities": all, "hold": [k, 1]});
        s.execute("set_entity", &edit).unwrap();
        assert_eq!(linked(&s), [point(k, 1)], "{:?}", constraints(&s));
        let was = s.active_sketch().unwrap().clone();
        let mut rebuilt = s.fork();
        rebuild_unchanged(&mut rebuilt);
        assert_same_curves(&rebuilt, &was);
        grow(&mut s);
        assert_eq!(linked(&s), [point(k, 1)], "{:?}", constraints(&s));
        assert_end(&s, k as usize, 1, 300.0, 100.0);
        assert_end(&s, k as usize, 0, 20.0, -30.0);
        assert_curves_moved(&s, &was.entities, first as usize..first as usize + 4, [100.0, 0.0]);
    }
}

/// What an edit records about shapes on other curves' points is only for sketches with links to a body.
#[test]
fn a_shape_on_a_line_records_nothing_in_a_sketch_without_links() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("line", &json!({"a": [0, 0], "b": [40, 0]})).unwrap();
    s.execute("circle", &json!({"center": [40, 0], "radius": 5})).unwrap();
    let edit = json!({"sketch": s.active_sketch.unwrap().0, "entity": 1, "value": {"type": "circle", "center": [40, 0], "radius": 9}});
    s.execute("set_entity", &edit).unwrap();
    assert_eq!(last_logged(&s), edit);
}

/// In a sketch with links, a shape that isn't on any of them, or on another curve's point, isn't marked.
#[test]
fn a_shape_on_its_own_isnt_marked_whole() {
    let mut s = with_linked_line();
    s.execute("circle", &json!({"center": [30, 40], "radius": 5})).unwrap();
    let edit = json!({"sketch": s.active_sketch.unwrap().0, "entity": 1, "value": {"type": "circle", "center": [35, 40], "radius": 9}});
    s.execute("set_entity", &edit).unwrap();
    let logged = last_logged(&s);
    assert!(logged.get("was").is_some() && logged.get("whole").is_none() && logged.get("joins").is_none(), "{logged}");
}

/// Joins of points that aren't there, or again of the same one, don't keep the good one from counting.
#[test]
fn recorded_joins_that_dont_fit_are_left_out() {
    let mut s = with_linked_line();
    circle(&mut s, [200.0, 100.0], 10.0);
    let value = json!({"type": "circle", "center": [200, 100], "radius": 25});
    let edit = json!({"sketch": s.active_sketch.unwrap().0, "entity": 1, "value": value});
    s.execute("set_entity", &edit).unwrap();
    assert_eq!(last_logged(&s)["joins"], json!([[1, 0, 0, 1]]));
    let missing = (0..20_000u32).flat_map(|i| [[1, 5 + i, 0, 1], [1, 0, 0, 5 + i], [9 + i, 0, 0, 1], [1, 0, 9 + i, 0]]);
    let joins: Vec<[u32; 4]> = missing.chain([[1, 0, 0, 1], [1, 0, 0, 0], [1, 0, 0, 1]]).collect();
    s.doc.history.last_mut().unwrap().entries.last_mut().unwrap().params["joins"] = json!(joins);
    grow(&mut s);
    assert_circle(&s, 1, [300.0, 100.0], 25.0);
}

/// One edit drops a circle on the board's corner and puts a line's end on that of another, linked line.
#[test]
fn a_line_put_on_a_point_beside_a_dropped_shape_stays_on_it() {
    let mut s = with_linked_line();
    s.execute("line", &json!({"a": [-60, 0], "b": [-20, 10]})).unwrap();
    s.execute("circle", &json!({"center": [-100, 40], "radius": 8})).unwrap();
    let line = SketchEntity::Line { a: DVec2::new(-60.0, 0.0), b: DVec2::new(200.0, 100.0) };
    let circle = SketchEntity::Circle { center: DVec2::new(200.0, -100.0), radius: 8.0 };
    let edit = json!({"sketch": s.active_sketch.unwrap().0, "entities": edits([(1, line), (2, circle)]), "hold": [2, 0]});
    s.execute("set_entity", &edit).unwrap();
    assert_eq!(linked(&s), [point(0, 1), point(2, 0)]);
    grow(&mut s);
    assert_eq!(linked(&s), [point(0, 1), point(2, 0)]);
    assert_circle(&s, 2, [300.0, -100.0], 8.0);
    assert_end(&s, 0, 1, 300.0, 100.0);
    assert_end(&s, 1, 1, 300.0, 100.0);
    assert_end(&s, 1, 0, -60.0, 0.0);
}

/// Two circles about the board's corner, the only curves before line 2, which ends there and is linked.
fn circles_before_a_linked_line(offset: bool) -> Session {
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    sketch_at_20(&mut s);
    s.execute("circle", &json!({"center": [200, 100], "radius": 10})).unwrap();
    if offset {
        s.execute("offset_edge", &json!({"entities": [0], "distance": 5, "dimension": true})).unwrap();
    } else {
        s.execute("circle", &json!({"center": [200, 100], "radius": 15})).unwrap();
    }
    s.execute("line", &json!({"a": [20, -30], "b": [150, 60]})).unwrap();
    drop_by(&mut s, &[(point(2, 1), [200.0, 100.0])]);
    assert_eq!(linked(&s), [point(2, 1)], "{:?}", constraints(&s));
    s
}

/// Makes both circles larger in one edit.
fn resize_both(s: &mut Session) {
    let circle = |k: u32, radius: f64| (k, SketchEntity::Circle { center: DVec2::new(200.0, 100.0), radius });
    let edit = json!({"sketch": s.active_sketch.unwrap().0, "entities": edits([circle(0, 30.0), circle(1, 40.0)])});
    s.execute("set_entity", &edit).unwrap();
}

/// Both circles go where the line does, there and back: each names the line, not the other one.
fn assert_both_follow(mut s: Session, [first, second]: [f64; 2]) {
    let logged = last_logged(&s);
    for (length, x) in [(LONGER, 300.0), (400.0, 200.0)] {
        edit_first_step(&mut s, json!({"length": length}));
        assert_eq!(linked(&s), [point(2, 1)], "{:?}", constraints(&s));
        assert_end(&s, 2, 1, x, 100.0);
        assert_circle(&s, 0, [x, 100.0], first);
        assert_circle(&s, 1, [x, 100.0], second);
    }
    assert_eq!(logged["joins"], json!([[0, 0, 2, 1], [1, 0, 2, 1]]));
}

#[test]
fn a_circle_and_its_offset_on_a_linked_line_go_along_after_a_typed_radius() {
    let mut s = circles_before_a_linked_line(true);
    s.execute("constrain", &json!({"kind": "radius", "entities": [0], "value": 30})).unwrap();
    assert_both_follow(s, [30.0, 35.0]);
}

#[test]
fn two_circles_on_a_linked_line_resized_at_once_go_along() {
    let mut s = circles_before_a_linked_line(false);
    resize_both(&mut s);
    assert_both_follow(s, [30.0, 40.0]);
}

/// With nothing else at their center, the shape linked to the body leads, whichever was drawn first.
#[test]
fn two_shapes_changed_at_once_follow_the_linked_one() {
    for first in [0, 1] {
        let mut s = session();
        solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
        sketch_at_20(&mut s);
        s.execute("circle", &json!({"center": [30, 40], "radius": 10})).unwrap();
        s.execute("circle", &json!({"center": [-30, 40], "radius": 15})).unwrap();
        for k in [first, 1 - first] {
            drop_by(&mut s, &[(point(k, 0), [200.0, 100.0])]);
        }
        assert_eq!(linked(&s), [point(first, 0)]);
        resize_both(&mut s);
        grow(&mut s);
        assert_eq!(linked(&s), [point(first, 0)]);
        assert_circle(&s, 0, [300.0, 100.0], 30.0);
        assert_circle(&s, 1, [300.0, 100.0], 40.0);
    }
}

/// Shapes recorded on each other's points, which nothing holds: each stays where the edit left it.
#[test]
fn recorded_joins_in_a_loop_move_nothing() {
    let mut s = circles_before_a_linked_line(false);
    resize_both(&mut s);
    let set = |s: &mut Session, key: &str, value: Value| {
        s.doc.history.last_mut().unwrap().entries.last_mut().unwrap().params[key] = value;
    };
    let circle = |x: f64, radius: f64| SketchEntity::Circle { center: DVec2::new(x, 0.0), radius };
    let apart = edits([(0, circle(-50.0, 30.0)), (1, circle(50.0, 40.0))]);
    for joins in [json!([[0, 0, 1, 0], [1, 0, 0, 0]]), json!([[1, 0, 0, 0], [0, 0, 1, 0]])] {
        let mut s = s.fork();
        set(&mut s, "joins", joins.clone());
        let mut crafted = s.fork();
        grow(&mut s);
        assert_circle(&s, 0, [200.0, 100.0], 30.0);
        assert_circle(&s, 1, [200.0, 100.0], 40.0);
        set(&mut crafted, "entities", apart.clone());
        grow(&mut crafted);
        assert_circle(&crafted, 0, [-50.0, 0.0], 30.0);
        assert_circle(&crafted, 1, [50.0, 0.0], 40.0);
        assert_end(&crafted, 2, 1, 300.0, 100.0);
    }
    // One that is on the other, listed first, still goes where that one goes.
    set(&mut s, "joins", json!([[0, 0, 1, 0], [1, 0, 2, 1]]));
    grow(&mut s);
    assert_circle(&s, 0, [300.0, 100.0], 30.0);
    assert_circle(&s, 1, [300.0, 100.0], 40.0);
}

/// Of four shapes in a row, corner to corner, only the last one is on the linked line, and it was drawn last. Changed at once,
/// none is stretched or left behind.
#[test]
fn shapes_in_a_row_changed_at_once_go_along_whole() {
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    sketch_at_20(&mut s);
    s.execute("circle", &json!({"center": [100, 20], "radius": 5})).unwrap();
    s.execute("rectangle", &json!({"corner": [100, 20], "opposite": [150, 60]})).unwrap();
    s.execute("circle", &json!({"center": [150, 60], "radius": 5})).unwrap();
    draw_line(&mut s, [20.0, -30.0], [200.0, 100.0]);
    s.execute("rectangle", &json!({"corner": [150, 60], "opposite": [200, 100]})).unwrap();
    assert_eq!(linked(&s), [point(6, 1)], "{:?}", constraints(&s));
    let curves = entities(&s).to_vec();
    let mut all: Vec<_> = (0..).zip(curves).filter(|(k, _)| *k != 6).collect();
    all[0].1 = SketchEntity::Circle { center: DVec2::new(100.0, 20.0), radius: 9.0 };
    s.execute("set_entity", &json!({"sketch": s.active_sketch.unwrap().0, "entities": edits(all)})).unwrap();
    let was = entities(&s).to_vec();
    grow(&mut s);
    assert_eq!(linked(&s), [point(6, 1)]);
    assert_end(&s, 6, 1, 300.0, 100.0);
    assert_curves_moved(&s, &was, 0..6, [100.0, 0.0]);
    assert_curves_moved(&s, &was, 7..11, [100.0, 0.0]);
}

/// Any number of shapes can have a point at one place. This many would take about a gigabyte and many seconds if each were
/// compared with each.
#[test]
fn many_shapes_at_one_place_are_joined_quickly() {
    const COUNT: u32 = 4_000;
    let circles = |radius: f64| (0..COUNT).map(move |_| SketchEntity::Circle { center: DVec2::new(50.0, 0.0), radius });
    let line = |a: DVec2| SketchEntity::Line { a, b: DVec2::new(50.0, 0.0) };
    let shapes: Vec<(Shape, bool)> = (0..COUNT).map(|k| (Shape::One(k), false)).collect();
    let (mut old, mut now): (Vec<_>, Vec<_>) = (circles(1.0).collect(), circles(2.0).collect());
    let started = std::time::Instant::now();
    // Alone they're all on the first one, and with a line there all on its end.
    let joins = joins_of(&old, &now, &shapes, &Default::default());
    assert!(joins.into_values().flatten().eq((1..COUNT).map(|k| [k, 0, 0, 0])));
    old.push(line(DVec2::ZERO));
    now.push(line(DVec2::ZERO));
    let joins = joins_of(&old, &now, &shapes, &Default::default());
    assert!(joins.into_values().flatten().eq((0..COUNT).map(|k| [k, 0, COUNT, 1])));
    let took = started.elapsed();
    assert!(took.as_secs_f64() < 2.0, "{took:?}");
}

/// Two rectangles in a row that share a side, as seven lines, with their corners at these x: line 3 is that side, the left one
/// has 0 to 2 too and the right one 4 to 6.
fn side_by_side([left, middle, right]: [f64; 3], [low, top]: [f64; 2]) -> Vec<(u32, SketchEntity)> {
    let ends = [
        [[middle, top], [left, top]],
        [[left, top], [left, low]],
        [[left, low], [middle, low]],
        [[middle, low], [middle, top]],
        [[middle, top], [right, top]],
        [[right, top], [right, low]],
        [[right, low], [middle, low]],
    ];
    (0..).zip(ends.map(|[a, b]| SketchEntity::Line { a: a.into(), b: b.into() })).collect()
}

/// A sketch on the board's top with these lines, drawn one by one.
fn drawn_as_lines(lines: &[(u32, SketchEntity)]) -> Session {
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    sketch_at_20(&mut s);
    draw_lines(&mut s, lines);
    s
}

fn draw_lines(s: &mut Session, lines: &[(u32, SketchEntity)]) {
    for (_, e) in lines {
        let [a, b] = points(e)[..] else { panic!("{e:?}") };
        s.execute("line", &json!({"a": a.to_array(), "b": b.to_array()})).unwrap();
    }
}

/// Puts these curves in the sketch in one edit, and drops them by a point if one is given.
fn edit_all(s: &mut Session, curves: &[(u32, SketchEntity)], hold: Option<[u32; 2]>) {
    s.execute("set_entity", &json!({"sketch": s.active_sketch.unwrap().0, "entities": edits(curves.to_vec()), "hold": hold})).unwrap();
}

/// The open sketch has these curves, by number.
fn assert_curves(s: &Session, want: &[(u32, SketchEntity)]) {
    for (k, e) in want {
        let now = &entities(s)[*k as usize];
        assert!(points(now).into_iter().zip(points(e)).all(|(p, q)| p.distance(q) < 1e-4), "curve {k}: {now:?}, not {e:?}");
    }
}

/// Both go along whole with the one that is linked, whichever that is, on its own corner or on one of both, and with
/// constraints at the corners or without.
#[test]
fn rectangles_that_share_a_side_go_along_together() {
    for (x, hold) in [([100.0, 150.0, 200.0], [5, 0]), ([200.0, 250.0, 300.0], [1, 0]), ([150.0, 200.0, 250.0], [3, 1])] {
        for joined in [false, true] {
            let mut s = drawn_as_lines(&side_by_side(x, [60.0, 90.0]));
            for [a, b] in if joined { &[[[0, 0], [3, 1]], [[4, 0], [3, 1]], [[2, 1], [3, 0]], [[6, 1], [3, 0]]][..] } else { &[] } {
                let elements = [a, b].map(|[entity, index]| json!({"kind": "point", "entity": entity, "index": index}));
                s.execute("constrain", &json!({"kind": "coincident", "elements": elements})).unwrap();
            }
            edit_all(&mut s, &side_by_side(x, [60.0, 100.0]), Some(hold));
            assert_eq!(linked(&s), [point(hold[0], hold[1])]);
            edit_all(&mut s, &side_by_side(x, [40.0, 100.0]), None);
            for (length, by) in [(LONGER, 100.0), (400.0, 0.0)] {
                edit_first_step(&mut s, json!({"length": length}));
                assert_curves(&s, &side_by_side(x.map(|x| x + by), [40.0, 100.0]));
                assert_eq!(links(&s), 1);
            }
        }
    }
}

/// Only the right one's far corner is on the linked line: it goes first, though the other has lower numbers.
#[test]
fn a_rectangle_goes_along_with_one_on_a_linked_line_that_has_a_side_of_it() {
    let from = |low: f64| -> Vec<_> { (1..).zip(side_by_side([100.0, 150.0, 200.0], [low, 100.0]).into_iter().map(|(_, e)| e)).collect() };
    let mut s = with_linked_line();
    draw_lines(&mut s, &from(60.0));
    edit_all(&mut s, &from(40.0), None);
    let joins: Vec<[u32; 4]> = serde_json::from_value(last_logged(&s)["joins"].clone()).unwrap();
    // The left one is on a side that only the right one has, not on their common one.
    assert!(joins.contains(&[1, 0, 5, 0]) && joins.contains(&[3, 1, 7, 1]), "{joins:?}");
    grown_goes_along(s, 1..8, "two with a common side");
}

/// Linked at its outer corner each, one keeps its size and the other gets wider from their common side.
#[test]
fn rectangles_with_a_common_side_stay_together_when_their_links_go_apart() {
    let x = [-200.0, 150.0, 200.0];
    let mut s = drawn_as_lines(&side_by_side([-190.0, 150.0, 190.0], [60.0, 90.0]));
    edit_all(&mut s, &side_by_side([-200.0, 150.0, 190.0], [60.0, 100.0]), Some([1, 0]));
    edit_all(&mut s, &side_by_side(x, [60.0, 100.0]), Some([5, 0]));
    assert_eq!(linked(&s), [point(1, 0), point(5, 0)]);
    grow(&mut s);
    assert_eq!(links(&s), 2);
    assert_curves(&s, &side_by_side([-300.0, 50.0, 300.0], [60.0, 100.0]));
}

/// Linked to corners that go up and down, both get higher with their common side.
#[test]
fn rectangles_with_a_common_side_stay_together_between_links_at_opposite_corners() {
    let x = [-200.0, 150.0, 200.0];
    let mut s = drawn_as_lines(&side_by_side([-190.0, 150.0, 190.0], [-90.0, 90.0]));
    edit_all(&mut s, &side_by_side([-200.0, 150.0, 190.0], [-100.0, 90.0]), Some([1, 1]));
    edit_all(&mut s, &side_by_side(x, [-100.0, 100.0]), Some([5, 0]));
    assert_eq!(linked(&s), [point(1, 1), point(5, 0)]);
    edit_first_step(&mut s, json!({"width": 260}));
    assert_eq!(linked(&s), [point(1, 1), point(5, 0)]);
    assert_curves(&s, &side_by_side(x, [-130.0, 130.0]));
}

/// Two rectangles in a row with their lower outer corners linked to the centers of holes at y = 0, one after the other.
fn on_two_holes() -> Session {
    let mut s = session();
    holed_board(&mut s, &[-50.0]);
    // (Wider than the first: a hole that moves lets go when another could be taken for it.)
    solid(&mut s, json!({"kind": "cylinder", "at": [50, 0, -5], "diameter": 14, "height": 40, "result": "subtract"}));
    sketch_at_20(&mut s);
    draw_lines(&mut s, &side_by_side([-40.0, 10.0, 40.0], [0.0, 60.0]));
    let there = side_by_side([-50.0, 10.0, 50.0], [0.0, 60.0]);
    edit_all(&mut s, &there[..3], Some([1, 1]));
    edit_all(&mut s, &there[4..], Some([5, 1]));
    assert_eq!(linked(&s), [point(1, 1), point(5, 1)]);
    s
}

/// One of the holes goes up: nothing but a turned rectangle could be on both. The one linked last lets go, and stays on the side
/// of the other one, wherever that went.
#[test]
fn rectangles_with_a_common_side_let_go_of_links_that_would_turn_them() {
    for (step, x, low) in [(1, -50, 20.0), (2, 50, 0.0)] {
        let mut s = on_two_holes();
        change_step(&mut s, step, json!({"at": [x, 20, -5]}));
        assert_eq!(linked(&s), [point(1, 1)]);
        assert_curves(&s, &side_by_side([-50.0, 10.0, 50.0], [low, 60.0]));
        // Side by side again, both hold.
        let mut s = on_two_holes();
        change_step(&mut s, step, json!({"at": [x * 2, 0, -5]}));
        assert_eq!(links(&s), 2);
    }
}

/// Cells between these x and y as single lines: first the level ones, row by row, then the upright ones.
fn grid(x: &[f64], y: &[f64]) -> Vec<(u32, SketchEntity)> {
    let line = |a: [f64; 2], b: [f64; 2]| SketchEntity::Line { a: a.into(), b: b.into() };
    let level = y.iter().flat_map(|y| x.windows(2).map(move |x| line([x[0], *y], [x[1], *y])));
    let upright = y.windows(2).flat_map(|y| x.iter().map(move |x| line([*x, y[0]], [*x, y[1]])));
    (0..).zip(level.chain(upright)).collect()
}

/// The lines of such a grid that are different in the other.
fn changed(from: &[(u32, SketchEntity)], to: &[(u32, SketchEntity)]) -> Vec<(u32, SketchEntity)> {
    from.iter().zip(to).filter(|(a, b)| a != b).map(|(_, b)| b.clone()).collect()
}

/// Has the lines of the grid meet, and lie level or upright, by constraints.
fn constrain_grid(s: &mut Session, lines: &[(u32, SketchEntity)]) {
    let ends: Vec<(u32, u32, DVec2)> =
        lines.iter().flat_map(|(k, e)| (0..).zip(points(e)).map(|(i, p)| (*k, i, p)).collect::<Vec<_>>()).collect();
    let mut seen: Vec<(u32, u32, DVec2)> = Vec::new();
    for &(entity, index, p) in &ends {
        if let Some((first, i, _)) = seen.iter().find(|(.., q)| *q == p) {
            let elements = json!([{"kind": "point", "entity": first, "index": i}, {"kind": "point", "entity": entity, "index": index}]);
            s.execute("constrain", &json!({"kind": "coincident", "elements": elements})).unwrap();
        } else {
            seen.push((entity, index, p));
        }
    }
    for (k, _) in lines {
        s.execute("constrain", &json!({"kind": "horizontal_vertical", "entities": [k]})).unwrap();
    }
}

/// The open sketch is a grid with these outer corners.
fn assert_grid(s: &Session, [cols, rows]: [usize; 2], low: [f64; 2], high: [f64; 2], what: &str) {
    let of = |k: usize| points(&entities(s)[k]);
    let mut x: Vec<f64> = (0..cols).map(|k| of(k)[0].x).collect();
    let mut y: Vec<f64> = (0..rows).map(|k| of(cols * k)[0].y).collect();
    x.push(of(cols - 1)[1].x);
    y.push(of(cols * rows)[0].y);
    assert!(x.is_sorted() && y.is_sorted(), "{what}: {x:?} {y:?}");
    assert!((DVec2::new(x[0], y[0]) - DVec2::from(low)).length() < 1e-4, "{what}: {x:?} {y:?}");
    assert!((DVec2::new(x[cols], y[rows]) - DVec2::from(high)).length() < 1e-4, "{what}: {x:?} {y:?}");
    assert_curves(s, &grid(&x, &y));
}

/// Rows and grids of cells that are linked to the board at two opposite corners fill it, whatever way it grows: with
/// constraints or without, all changed at once or only the lines that move.
#[test]
fn cells_linked_at_opposite_corners_stay_a_grid() {
    let spread = |lo: f64, hi: f64, n: usize| (0..=n).map(|i| lo + (hi - lo) * i as f64 / n as f64).collect::<Vec<_>>();
    for [cols, rows] in [[2, 1], [3, 1], [2, 2], [3, 2], [3, 3]] {
        for (joined, at_once) in [(false, true), (true, true), (false, false), (true, false)] {
            let of = |x: [f64; 2], y: [f64; 2]| {
                let ([mut xs, mut ys], [x, y]) = ([spread(-150.0, 150.0, cols), spread(-60.0, 60.0, rows)], [x, y]);
                (xs[0], xs[cols], ys[0], ys[rows]) = (x[0], x[1], y[0], y[1]);
                grid(&xs, &ys)
            };
            let steps = [of([-150.0, 150.0], [-60.0, 60.0]), of([-200.0, 150.0], [-100.0, 60.0]), of([-200.0, 200.0], [-100.0, 100.0])];
            let mut s = drawn_as_lines(&steps[0]);
            if joined {
                constrain_grid(&mut s, &steps[0]);
            }
            let last = (cols * (rows + 1) - 1) as u32;
            for (step, hold) in steps.windows(2).zip([[0, 0], [last, 1]]) {
                let lines = if at_once { step[1].clone() } else { changed(&step[0], &step[1]) };
                edit_all(&mut s, &lines, Some(hold));
            }
            assert_eq!(linked(&s), [point(0, 0), point(last, 1)]);
            for (size, high) in [(json!({"length": 600}), [300.0, 100.0]), (json!({"length": 400, "width": 260}), [200.0, 130.0])] {
                let what = format!("{cols} x {rows}, joined {joined}, at once {at_once}, {size}");
                edit_first_step(&mut s, size);
                assert_eq!(links(&s), 2, "{what}");
                assert_grid(&s, [cols, rows], high.map(|x: f64| -x), high, &what);
            }
        }
    }
}

/// One corner of four cells is dropped on the board's: the cell across the middle isn't changed, but both its sides there
/// are the others' too. The dropped one stays on it, so all of them go on meeting.
#[test]
fn a_cell_that_was_not_edited_holds_its_corner_among_edited_ones() {
    let at = |x: [f64; 3], y: [f64; 3]| grid(&x, &y);
    let was = at([-100.0, 10.0, 100.0], [-50.0, 5.0, 50.0]);
    for (now, hold, name) in [
        (at([-200.0, 10.0, 100.0], [-100.0, 5.0, 50.0]), [0, 0], [-1.0, -1.0]),
        (at([-100.0, 10.0, 200.0], [-50.0, 5.0, 100.0]), [5, 1], [1.0, 1.0]),
    ] {
        let mut s = drawn_as_lines(&was);
        edit_all(&mut s, &changed(&was, &now), Some(hold));
        assert_eq!(linked(&s), [point(hold[0], hold[1])]);
        for (size, [x, y]) in [(json!({"length": 600}), [300.0, 100.0]), (json!({"length": 400, "width": 260}), [200.0, 130.0])] {
            edit_first_step(&mut s, size);
            assert_eq!(links(&s), 1);
            let (low, high) = if name[0] < 0.0 { ([-x, -y], [100.0, 50.0]) } else { ([-100.0, -50.0], [x, y]) };
            assert_curves(&s, &at([low[0], 10.0, high[0]], [low[1], 5.0, high[1]]));
        }
    }
}

/// Recorded sides that aren't there, or that moved, don't count as ones that stayed.
#[test]
fn recorded_sides_that_did_not_stay_are_left_out() {
    let x = [100.0, 150.0, 200.0];
    let mut s = drawn_as_lines(&side_by_side([100.0, 150.0, 190.0], [60.0, 100.0]));
    edit_all(&mut s, &side_by_side(x, [60.0, 100.0])[4..], Some([5, 0]));
    assert_eq!(last_logged(&s)["still"], json!([3]));
    for (still, right) in
        [(json!((0..20_000).collect::<Vec<u32>>()), 300.0), (json!([3, 3, u32::MAX, 5]), 300.0), (json!([-1]), 0.0), (json!({}), 0.0)]
    {
        let mut s = s.fork();
        s.doc.history.last_mut().unwrap().entries.last_mut().unwrap().params["still"] = still;
        grow(&mut s);
        assert_eq!(links(&s), 1);
        if right > 0.0 {
            assert_curves(&s, &side_by_side([100.0, 150.0, right], [60.0, 100.0]));
        }
    }
}

/// An edit of the right one only: their common side stays on the left one, which only moves when the link needs it to.
#[test]
fn a_side_of_a_rectangle_that_was_not_edited_stays_on_it() {
    let x = [100.0, 150.0, 200.0];
    let mut s = drawn_as_lines(&side_by_side([100.0, 150.0, 190.0], [60.0, 100.0]));
    edit_all(&mut s, &side_by_side(x, [60.0, 100.0])[4..], Some([5, 0]));
    assert_eq!(linked(&s), [point(5, 0)]);
    let mut wider = s.fork();
    grow(&mut s);
    assert_eq!(links(&s), 1);
    assert_curves(&s, &side_by_side([100.0, 150.0, 300.0], [60.0, 100.0]));
    // Up, both get higher.
    edit_first_step(&mut wider, json!({"width": 260}));
    assert_eq!(links(&wider), 1);
    assert_curves(&wider, &side_by_side(x, [60.0, 130.0]));
}

/// A rectangle drawn on a slot's side goes along with the slot, and the slot with it.
#[test]
fn a_slot_and_a_rectangle_on_its_side_go_along_together() {
    let side = |a: [f64; 2], b: [f64; 2]| SketchEntity::Line { a: a.into(), b: b.into() };
    for by_slot in [true, false] {
        // The slot's upper side, line 0, from (100, y + 10) to (150, y + 10), is the rectangle's lower one.
        let curves = |x: f64, y: f64| -> Vec<(u32, SketchEntity)> {
            let slot = crate::cmd::slot_curves(DVec2::new(x, y), DVec2::new(x + 50.0, y), 10.0).unwrap();
            let (low, top) = (y + 10.0, y + 40.0);
            let rectangle = [side([x, low], [x, top]), side([x, top], [x + 50.0, top]), side([x + 50.0, top], [x + 50.0, low])];
            (0..).zip(slot.into_iter().chain(rectangle)).collect()
        };
        let mut s = session();
        solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
        sketch_at_20(&mut s);
        s.execute("slot", &json!({"a": [100, 0], "b": [150, 0], "radius": 10})).unwrap();
        draw_lines(&mut s, &curves(100.0, 0.0)[5..]);
        let (y, hold) = if by_slot { (100.0, [4, 1]) } else { (60.0, [6, 1]) };
        edit_all(&mut s, &curves(150.0, y), Some(hold));
        assert_eq!(linked(&s), [point(hold[0], hold[1])]);
        grow(&mut s);
        assert_eq!(links(&s), 1);
        assert_curves(&s, &curves(250.0, y));
    }
}

/// A rectangle's corner is dropped on the board's; a circle drawn before it, on its other corner, goes along and doesn't
/// hold it back.
#[test]
fn a_circle_on_a_shape_that_meets_the_dropped_one_goes_along() {
    let circle = |x: f64, y: f64| SketchEntity::Circle { center: DVec2::new(x, y), radius: 5.0 };
    let rectangle = |a: [f64; 2], b: [f64; 2]| SketchEntity::rectangle_lines(a.into(), b.into());
    let mut s = drawn_as_lines(&[]);
    s.execute("circle", &json!({"center": [100, 20], "radius": 5})).unwrap();
    s.execute("rectangle", &json!({"corner": [100, 20], "opposite": [150, 60]})).unwrap();
    s.execute("circle", &json!({"center": [150, 60], "radius": 5})).unwrap();
    let there = |x: f64| -> Vec<_> {
        let sides = rectangle([x - 50.0, 60.0], [x, 100.0]);
        (0..).zip([circle(x - 50.0, 60.0)].into_iter().chain(sides).chain([circle(x, 100.0)])).collect()
    };
    edit_all(&mut s, &there(200.0), Some([5, 0]));
    assert_eq!(linked(&s), [point(5, 0)]);
    grow(&mut s);
    assert_curves(&s, &there(300.0));
}

/// `s` after step `step` changed, with these `others` in the sketch, and then the edit to `curves` that was dropped by `hold`
/// before that made again. (Drawing many curves one by one takes long.)
fn dropped_again(s: &Session, curves: &[(u32, SketchEntity)], hold: [u32; 2], (step, change): (usize, Value), others: &Others) -> Session {
    let (mut s, mut dropped) = (s.fork(), s.fork());
    edit_all(&mut dropped, curves, Some(hold));
    let logged = last_logged(&dropped);
    change_step(&mut s, step, change);
    let id = s.active_sketch.unwrap();
    let sk = s.doc.sketch_mut(id).unwrap();
    sk.entities.extend_from_slice(&others.0);
    sk.constraints.extend_from_slice(&others.1);
    s.replaying = true;
    crate::links::edit(&mut s, &crate::Params::new(&logged), id, &serde_json::from_value::<Vec<_>>(logged["entities"].clone()).unwrap())
        .unwrap();
    assert_eq!(entities(&s)[7 + others.0.len()..], []);
    s
}

type Others = (Vec<SketchEntity>, Vec<Constraint>);

/// Two cells with a common side that go on being linked at opposite corners only when they're solved for: the right one's
/// width is typed.
fn with_a_typed_width(others: &Others) -> Session {
    let mut s = drawn_as_lines(&side_by_side([-190.0, 150.0, 190.0], [-90.0, 90.0]));
    edit_all(&mut s, &side_by_side([-200.0, 150.0, 190.0], [-100.0, 90.0]), Some([1, 1]));
    s.execute("constrain", &json!({"kind": "distance", "entities": [4], "value": 50})).unwrap();
    let both = side_by_side([-200.0, 150.0, 200.0], [-100.0, 100.0]);
    dropped_again(&s, &both, [5, 0], (0, json!({"length": 600, "width": 260})), others)
}

/// What the cells are fitted to is only what hangs together with them. (More curves than are ever fitted at once are beside
/// them here, so with those nothing would be; it would also take a minute.)
#[test]
fn cells_are_fitted_together_beside_many_other_rectangles() {
    let corner = |k: u32| DVec2::new(400.0 + f64::from(k % 25) * 10.0, f64::from(k / 25) * 10.0);
    let plain: Vec<_> = (0..250).flat_map(|k| SketchEntity::rectangle_lines(corner(k), corner(k) + 5.0)).collect();
    let joined = |k: u32| Constraint::Coincident { a: point(k, 1), b: point(if (k - 7) % 4 == 3 { k - 3 } else { k + 1 }, 0) };
    for constraints in [Vec::new(), (7..1007).map(joined).collect()] {
        let others = (plain.clone(), constraints);
        let s = with_a_typed_width(&others);
        assert_eq!(linked(&s), [point(1, 1), point(5, 0)]);
        assert_curves(&s, &side_by_side([-300.0, 250.0, 300.0], [-130.0, 130.0]));
        assert_eq!(entities(&s)[7..], plain);
        // Links that can't fit let go as they do on their own.
        let mut s = on_two_holes();
        s.execute("undo", &json!({})).unwrap();
        let right = &side_by_side([-50.0, 10.0, 50.0], [0.0, 60.0])[4..];
        let s = dropped_again(&s, right, [5, 1], (1, json!({"at": [-50, 20, -5]})), &others);
        assert_eq!(linked(&s), [point(1, 1)]);
        assert_curves(&s, &side_by_side([-50.0, 10.0, 50.0], [20.0, 60.0]));
        assert_eq!(entities(&s)[7..], plain);
    }
}

/// Fitting takes memory by the square of what hangs together: past a size the links let go instead.
#[test]
fn links_let_go_when_too_much_hangs_together_to_be_fitted() {
    for (count, kept) in [(10, 2), (1100, 0)] {
        let spline = SketchEntity::Spline { points: (0..count).map(|i| DVec2::new(f64::from(i), 200.0)).collect() };
        let on_side = Constraint::Coincident { a: point(7, 0), b: point(3, 0) };
        let s = with_a_typed_width(&(vec![spline], vec![on_side]));
        assert_eq!(links(&s), kept, "{count} points");
    }
}

const SLOT_MIDDLE: Element = Element::Segment { entity: 4, index: 0 };

/// Frees this point or rectangle's middle, and gives how many constraints that took.
fn disconnect(s: &mut Session, el: Element) -> Value {
    let params = match el {
        Element::Center { lines } => json!({"centers": [lines]}),
        Element::Point { entity, index } => json!({"points": [[entity, index]]}),
        _ => panic!("{el:?}"),
    };
    s.execute("disconnect", &params).unwrap().value["removed"].clone()
}

/// Deletes the constraint that links this element to the body.
fn delete_link(s: &mut Session, el: Element) {
    let index = constraints(s).iter().position(|c| c.on_body() && c.elements()[0] == el).unwrap();
    s.execute("delete_constraint", &json!({"index": index})).unwrap();
}

/// The board with a hole at x = 50, and a sketch on its top where (u, v) is world (x, y).
fn on_one_hole() -> Session {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    sketch_at_20(&mut s);
    s
}

#[test]
fn disconnect_frees_a_linked_middle() {
    for picked in [false, true] {
        let mut s = on_one_hole();
        let id = s.active_sketch.unwrap();
        s.execute("rectangle", &json!({"center": [50, 0], "size": [300, -200]})).unwrap();
        let own = constraints(&s).to_vec();
        s.execute("undo", &json!({})).unwrap();
        draw(&mut s, "rectangle", json!({"center": [50, 0], "size": [300, -200]}));
        assert_eq!(linked(&s), [MIDDLE, point(1, 0)]);
        // The lines in any order, or the middle picked.
        let params = if picked {
            s.selection = vec![Pick::SketchCenter { sketch: id, entity: 0 }];
            json!({})
        } else {
            json!({"centers": [[3, 1, 0, 2]]})
        };
        assert_eq!(s.execute("disconnect", &params).unwrap().value["removed"], 1);
        assert_eq!(last_logged(&s)["centers"].as_array().map(Vec::len), Some(1));
        assert_eq!(linked(&s), [point(1, 0)]);
        assert_eq!(constraints(&s).iter().filter(|c| !c.on_body()).cloned().collect::<Vec<_>>(), own);
        // The corner's link alone moves it.
        grow(&mut s);
        assert_eq!(linked(&s), [point(1, 0)]);
        let mut s = saved_and_loaded(&mut s, "free-middle");
        reopen(&mut s);
        change_step(&mut s, 1, json!({"at": [80, 0, -5]}));
        assert_eq!(linked(&s), [point(1, 0)]);
        assert_at(&s, point(1, 0), [300.0, -100.0]);
    }
}

/// Makes the circle 0, or the rectangle, half as big again about its point `el`.
fn resize_about(s: &mut Session, el: Element) {
    let curves = match &entities(s)[0] {
        SketchEntity::Circle { center, radius } => vec![(0, SketchEntity::Circle { center: *center, radius: radius * 1.5 })],
        _ => {
            let [at, corner] = [el, point(0, 0)].map(|el| point_of(entities(s), el).unwrap());
            moved(entities(s), &Shape::Rectangle([0, 1, 2, 3]), &[(el, at), (point(0, 0), at + (corner - at) * 1.5)]).unwrap()
        }
    };
    edit_all(s, &curves, None);
}

/// A circle on the board's corner is freed by the corner of a rectangle that only lies there, and doesn't go along with it.
#[test]
fn a_link_freed_by_another_point_there_stays_free() {
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    sketch_at_20(&mut s);
    draw(&mut s, "circle", json!({"center": [200, 100], "radius": 10}));
    s.execute("rectangle", &json!({"corner": [200, 100], "opposite": [240, 130]})).unwrap();
    assert_eq!(disconnect(&mut s, point(1, 0)), 1);
    assert_eq!(links(&s), 0);
    grow(&mut s);
    assert_eq!(links(&s), 0);
}

/// Drawn or dropped with a link, resized or not, before the body changes or after: once free, always free.
#[test]
fn a_disconnected_shape_stays_free() {
    let shapes = [
        ("circle", json!({"center": [200, 100], "radius": 10}), point(0, 0), [200.0, 100.0]),
        ("circle", json!({"center": [50, 0], "radius": 10}), point(0, 0), [50.0, 0.0]),
        ("rectangle", json!({"center": [200, 100], "size": [40, 20]}), MIDDLE, [200.0, 100.0]),
        ("rectangle", json!({"center": [50, 0], "size": [40, 20]}), MIDDLE, [50.0, 0.0]),
        ("rectangle", json!({"corner": [200, 100], "opposite": [160, 80]}), point(2, 0), [200.0, 100.0]),
    ];
    for (command, params, el, target) in shapes {
        for (dropped, resized, moved_before) in (0..8).map(|n| (n & 1 > 0, n & 2 > 0, n & 4 > 0)) {
            let what = format!("{command} {params}, dropped {dropped}, resized {resized}, moved before {moved_before}");
            let mut s = on_one_hole();
            if dropped {
                s.execute(command, &params).unwrap();
                drop_by(&mut s, &[(el, [target[0] - 30.0, target[1] - 30.0])]);
                assert_eq!(links(&s), 0, "{what}");
                drop_by(&mut s, &[(el, target)]);
            } else {
                draw(&mut s, command, params.clone());
            }
            assert_eq!(links(&s), 1, "{what}");
            let move_target = |s: &mut Session, to: f64| {
                if target[0] > 100.0 { edit_first_step(s, json!({"length": to * 2.0})) } else { move_hole(s, 1, to / 4.0) }
            };
            if resized {
                resize_about(&mut s, el);
            }
            if moved_before {
                move_target(&mut s, 250.0);
            }
            assert_eq!(links(&s), 1, "{what}");
            let before = constraints(&s).len();
            assert_eq!(disconnect(&mut s, el), 1, "{what}");
            for to in [300.0, 200.0] {
                move_target(&mut s, to);
                assert_eq!((links(&s), constraints(&s).len()), (0, before - 1), "{what}");
                resize_about(&mut s, el);
            }
            let mut s = saved_and_loaded(&mut s, "free");
            reopen(&mut s);
            move_target(&mut s, 300.0);
            assert_eq!(links(&s), 0, "{what}");
        }
    }
}

/// Two rectangles with a common side, both linked by their middles: only the one asked for lets go.
#[test]
fn a_freed_middle_leaves_a_rectangle_beside_it_linked() {
    let mut s = session();
    holed_board(&mut s, &[-50.0]);
    solid(&mut s, json!({"kind": "cylinder", "at": [50, 0, -5], "diameter": 14, "height": 40, "result": "subtract"}));
    sketch_at_20(&mut s);
    draw_lines(&mut s, &side_by_side([-90.0, 0.0, 90.0], [-30.0, 30.0]));
    let there = side_by_side([-100.0, 0.0, 100.0], [-30.0, 30.0]);
    let id = s.active_sketch.unwrap();
    let (left, right) = ([0, 1, 2, 3], [3, 4, 5, 6]);
    for (curves, lines) in [(&there[..3], left), (&there[4..], right)] {
        s.execute("set_entity", &json!({"sketch": id.0, "entities": edits(curves.to_vec()), "hold": {"center": lines}})).unwrap();
    }
    assert_eq!(linked(&s), [left, right].map(|lines| Element::Center { lines }));
    for (free, stays) in [(left, right), (right, left)] {
        let mut s = s.fork();
        assert_eq!(disconnect(&mut s, Element::Center { lines: free }), 1);
        for length in [500, 400] {
            assert_eq!(linked(&s), [Element::Center { lines: stays }]);
            edit_first_step(&mut s, json!({"length": length}));
        }
        assert_curves(&s, &there);
    }
}

#[test]
fn a_deleted_middle_link_stays_deleted() {
    let rectangle = |[x, y]: [f64; 2]| ("rectangle", json!({"center": [x, y], "size": [40, 20]}), MIDDLE);
    let slot = |[x, y]: [f64; 2]| ("slot", json!({"middle": [x, y], "b": [x + 40.0, y], "radius": 8}), SLOT_MIDDLE);
    let (corner, hole) = ([200.0, 100.0], [50.0, 0.0]);
    for (command, params, el) in [rectangle(corner), slot(corner), rectangle(hole), slot(hole)] {
        for resized in [false, true] {
            let what = format!("{command} {params}, resized {resized}");
            let mut s = on_one_hole();
            draw(&mut s, command, params.clone());
            assert_eq!(linked(&s), [el], "{what}");
            // (So the place it's deleted at isn't the one it was drawn at.)
            edit_first_step(&mut s, json!({"length": 500}));
            move_hole(&mut s, 1, 60.0);
            if resized {
                s.execute("constrain", &json!({"kind": "distance", "entities": [0], "value": 60})).unwrap();
            }
            assert_eq!(linked(&s), [el], "{what}");
            let before = constraints(&s).len();
            delete_link(&mut s, el);
            for (length, x) in [(LONGER, 80.0), (400.0, 50.0)] {
                edit_first_step(&mut s, json!({"length": length}));
                move_hole(&mut s, 1, x);
                assert_eq!((links(&s), constraints(&s).len()), (0, before - 1), "{what}");
            }
        }
    }
    // The middle of a face, which moves with the board.
    let mut s = on_one_hole();
    solid(&mut s, json!({"kind": "box", "at": [0, 300, 0], "length": 100, "width": 50, "height": 20}));
    let step = s.doc.history.len() - 1;
    sketch_at_20(&mut s);
    draw(&mut s, "rectangle", json!({"center": [0, 300], "size": [40, 20]}));
    assert!(matches!(constraints(&s).last(), Some(Constraint::Coincident { a: MIDDLE, b: Element::BodyFace { .. } })));
    delete_link(&mut s, MIDDLE);
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": step, "params": {"at": [20, 300, 0]}})).unwrap();
    no_errors(&s);
    assert!(s.doc.sketches.iter().flat_map(|sk| &sk.constraints).all(|c| !c.on_body()));
}

/// A point's links to a hole's rim are told apart by what of it they are on, and two crossings by where they are.
#[test]
fn a_deleted_link_isnt_taken_for_another_on_the_same_edge() {
    let mut s = session();
    let body = holed_board(&mut s, &[50.0]);
    let id = sketch_at_20(&mut s);
    s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [10, 10]})).unwrap();
    let on = |at: BodySpot, u: i64| Constraint::Coincident { a: MIDDLE, b: Element::BodyPoint { body, edge: 1, at, u, v: 0, far: false } };
    let links = |by: i64| [on(BodySpot::Center, 50_000 + by), on(BodySpot::Crossing, 45_000 + by), on(BodySpot::Crossing, 55_000 + by)];
    s.doc.sketch_mut(id).unwrap().constraints = links(1_000).to_vec();
    s.replaying = true;
    for (i, was) in links(0).into_iter().enumerate() {
        let params = json!({"index": 0, "was": was});
        assert_eq!(crate::links::to_delete(&mut s, &crate::Params::new(&params), id, 0.0).unwrap(), Some(i), "{was:?}");
    }
    let other = Constraint::Coincident { a: point(0, 0), b: links(0)[0].elements()[1] };
    let params = json!({"index": 0, "was": other});
    assert_eq!(crate::links::to_delete(&mut s, &crate::Params::new(&params), id, 0.0).unwrap(), None);
}

#[test]
fn disconnect_refuses_what_is_no_middle() {
    let mut s = on_one_hole();
    draw(&mut s, "rectangle", json!({"center": [50, 0], "size": [40, 20]}));
    s.execute("rectangle", &json!({"corner": [100, 20], "opposite": [120, 40]})).unwrap();
    // (On the origin only: that isn't let go here.)
    s.execute("rectangle", &json!({"center": [0, 0], "size": [20, 20]})).unwrap();
    assert_eq!((links(&s), origin_holds(&s)), (1, 1));
    let was = (s.active_sketch().unwrap().clone(), s.doc.history.clone());
    let many = vec![[0, 1, 2, 3]; 10_001];
    for (bad, why) in [
        (json!([[0, 1, 2, 9]]), "no such rectangle"),
        (json!([[0, 1, 2, 4]]), "no such rectangle"),
        (json!([[0, 1, 2, 2]]), "no such rectangle"),
        (json!([[0, 1, 2, u32::MAX]]), "no such rectangle"),
        (json!([[0, 1, 2, 3], [0, 1, 2, 9]]), "no such rectangle"),
        (json!([[4, 5, 6, 7]]), "isn't held"),
        (json!([[8, 9, 10, 11]]), "isn't held"),
        (json!([]), "isn't held"),
        (json!([[0, 1, 2]]), "'centers'"),
        (json!([[0, 1, 2, -3]]), "'centers'"),
        (json!([0, 1, 2, 3]), "'centers'"),
        (json!({"center": [0, 1, 2, 3]}), "'centers'"),
        (json!(many), "too many"),
    ] {
        let err = s.execute("disconnect", &json!({"centers": bad})).unwrap_err().to_string();
        assert!(err.contains(why), "{err}, not {why}");
        let sk = s.active_sketch().unwrap();
        assert_eq!((&sk.entities, &sk.constraints), (&was.0.entities, &was.0.constraints));
        assert_eq!(s.doc.history.len(), was.1.len());
        assert_eq!(s.doc.history.last().unwrap().entries.len(), was.1.last().unwrap().entries.len());
    }
}

/// The board with a corner cut off as step 1, and a sketch on its top where (u, v) is world (x, y).
fn on_a_cut_board() -> Session {
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    solid(&mut s, json!({"kind": "box", "at": [-170, -70, -5], "length": 60, "width": 60, "height": 40, "result": "subtract"}));
    assert_eq!(s.doc.bodies.len(), 1);
    sketch_at_20(&mut s);
    s
}

/// The cut goes to another corner, which gives the body's edges other numbers, and back.
#[test]
fn a_deleted_middle_link_stays_deleted_when_edges_get_other_numbers() {
    let (corner, side) = ([200.0, 100.0], [200.0, 0.0]);
    for (command, params, el, later) in [
        ("slot", json!({"middle": corner, "b": [240, 100], "radius": 8}), SLOT_MIDDLE, None),
        ("rectangle", json!({"center": corner, "size": [40, 20]}), MIDDLE, Some(side)),
        ("rectangle", json!({"center": side, "size": [40, 20]}), MIDDLE, Some(corner)),
    ] {
        let mut s = on_a_cut_board();
        draw(&mut s, command, params.clone());
        assert_eq!(linked(&s), [el], "{command} {params}");
        let target = |s: &Session| match constraints(s).iter().find(|c| c.on_body()).unwrap().elements()[1] {
            Element::BodyCorner { edges, .. } => edges.to_vec(),
            Element::BodyEdge { edge, .. } => vec![edge],
            other => panic!("{other:?}"),
        };
        let mut kept = s.fork();
        change_step(&mut kept, 1, json!({"at": [-170, 70, -5]}));
        assert_ne!(target(&kept), target(&s), "{command} {params}: other numbers");
        delete_link(&mut s, el);
        // One that's made after that stays.
        if let Some(at) = later {
            let mut again = s.fork();
            drop_by(&mut again, &[(el, at)]);
            change_step(&mut again, 1, json!({"at": [-170, 70, -5]}));
            assert_eq!(linked(&again), [el], "{command} {params}");
            assert_at(&again, el, at);
        }
        for y in [70, -70, 70] {
            change_step(&mut s, 1, json!({"at": [-170, y, -5]}));
            assert_eq!(links(&s), 0, "{command} {params}, cut at {y}");
        }
    }
}

/// The edges that the deleted link was on can't be found: a link of the same middle to others isn't it, even if one of those
/// has the old number now.
#[test]
fn a_link_to_something_else_isnt_deleted_for_one_that_let_go() {
    let mut s = on_a_cut_board();
    let id = s.active_sketch.unwrap();
    draw(&mut s, "rectangle", json!({"center": [200, 100], "size": [40, 20]}));
    let link = constraints(&s).iter().find(|c| c.on_body()).unwrap().clone();
    let Element::BodyCorner { body, edges, .. } = link.elements()[1] else { panic!("{link:?}") };
    let index = constraints(&s).iter().position(|c| *c == link);
    let params = json!({"index": 0, "was": link, "holds": [link]});
    s.replaying = true;
    assert_eq!(crate::links::to_delete(&mut s, &crate::Params::new(&params), id, 0.0).unwrap(), index);
    s.lost_links = [(body, edges[0])].into();
    assert_eq!(crate::links::to_delete(&mut s, &crate::Params::new(&params), id, 0.0).unwrap(), None);
}

/// A plain rectangle that meets the cells only by a corner, where their common side comes to lie, goes along level.
#[test]
fn a_rectangle_on_a_corner_of_fitted_cells_costs_them_no_link() {
    for (y, top) in [(130.0, 160.0), (-160.0, -130.0)] {
        let plain = SketchEntity::rectangle_lines(DVec2::new(225.0, y), DVec2::new(285.0, top)).to_vec();
        let s = with_a_typed_width(&(plain, Vec::new()));
        assert_eq!(linked(&s), [point(1, 1), point(5, 0)], "at {y}");
        assert_curves(&s, &side_by_side([-300.0, 250.0, 300.0], [-130.0, 130.0]));
        for e in &entities(&s)[7..] {
            let [a, b] = points(e)[..] else { panic!("{e:?}") };
            assert!((a - b).abs().min_element() < 1e-4, "turned: {e:?}");
        }
    }
}

#[test]
fn a_picked_middle_disconnected_without_parameters_is_freed_on_a_rebuild_too() {
    let mut s = on_one_hole();
    draw(&mut s, "rectangle", json!({"center": [50, 0], "size": [40, 20]}));
    s.selection = vec![Pick::SketchCenter { sketch: s.active_sketch.unwrap(), entity: 0 }];
    s.execute("disconnect", &Value::Null).unwrap();
    assert_eq!(links(&s), 0);
    move_hole(&mut s, 1, 80.0);
    assert_eq!(links(&s), 0);
}

/// A point that a disconnect freed besides the given one is gone after an earlier step changed: nobody named it.
#[test]
fn a_disconnect_does_without_the_points_it_freed_besides() {
    let mut s = on_a_cut_board();
    draw(&mut s, "spline", json!({"points": [[100, 20], [150, 60], [200, 100]]}));
    s.execute("rectangle", &json!({"corner": [200, 100], "opposite": [240, 130]})).unwrap();
    assert_eq!(linked(&s), [point(0, 2)]);
    assert_eq!(disconnect(&mut s, point(1, 0)), 1);
    // What a live call says about such points isn't used, or kept.
    s.execute("undo", &json!({})).unwrap();
    s.execute("disconnect", &json!({"points": [[1, 0]], "also": [[7, 7]]})).unwrap();
    assert_eq!((links(&s), last_logged(&s)["also"].clone()), (0, json!([[0, 2]])));
    assert!(s.execute("disconnect", &json!({"points": [[0, 7]]})).is_err());
    let step = s.doc.history.last_mut().unwrap();
    let spline = step.entries.iter_mut().find(|e| e.command == "spline").unwrap();
    spline.params["points"].as_array_mut().unwrap().pop();
    change_step(&mut s, 1, json!({"at": [-170, 70, -5]}));
    assert_eq!(points(&entities(&s)[0]).len(), 2);
    assert_eq!(links(&s), 0);
    // One that was named has to be there.
    let step = s.doc.history.last_mut().unwrap();
    step.entries.last_mut().unwrap().params["points"] = json!([[0, 2]]);
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": 1, "params": {"at": [-170, -70, -5]}})).unwrap();
    assert!(s.doc.history.last().unwrap().error.is_some());
}

/// The board, and a sketch on its top where (u, v) is world (x, y).
fn on_the_plain_board() -> Session {
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    sketch_at_20(&mut s);
    s
}

/// The curves are these ones moved together: no size or angle is another.
fn assert_same_form(s: &Session, was: &[SketchEntity], what: &str) {
    assert_eq!(entities(s).len(), was.len(), "{what}");
    let all = |es: &[SketchEntity]| es.iter().flat_map(points).collect::<Vec<_>>();
    let (from, to) = (all(was), all(entities(s)));
    let by = to[0] - from[0];
    let radius = |e: &SketchEntity| shapecraft_doc::constraints::curve(e).map_or(0.0, |(_, r)| r);
    let sized = was.iter().zip(entities(s)).all(|(a, b)| (radius(a) - radius(b)).abs() < 1e-5);
    assert!(sized && from.iter().zip(&to).all(|(p, q)| (*q - *p).distance(by) < 1e-5), "{what}: {was:?}, then {:?}", entities(s));
}

/// Free of its only link, a shape is resized: it keeps the size and form it was left with, whatever the body does.
#[test]
fn an_unlinked_shape_resized_later_keeps_its_form() {
    type Resize = fn(&mut Session);
    let push: Resize = |s| {
        let was = entities(s).to_vec();
        let pushed = sides(s, [200.0, 100.0], [120.0, 30.0]).into_iter().filter(|(k, e)| was[*k as usize] != *e).collect::<Vec<_>>();
        assert_eq!(pushed.len(), 3);
        edit_all(s, &pushed, None);
        assert_rectangle(s, [200.0, 100.0], [120.0, 30.0]);
    };
    let typed: Resize = |s| {
        s.execute("constrain", &json!({"kind": "distance", "entities": [0], "value": 90})).unwrap();
    };
    let free_end: Resize = |s| {
        let to = [(point(4, 0), DVec2::new(110.0, 50.0)), (point(4, 1), DVec2::new(200.0, 100.0))];
        let made = moved(entities(s), &Shape::Slot([0, 1, 2, 3, 4]), &to).unwrap();
        edit_all(s, &made, None);
    };
    let bigger: Resize = |s| {
        let mut e = entities(s)[0].clone();
        match &mut e {
            SketchEntity::Circle { radius, .. } | SketchEntity::Polygon { radius, .. } => *radius = 25.0,
            SketchEntity::Ellipse { rx, .. } => *rx = 25.0,
            SketchEntity::Spline { points } => points[1] = DVec2::new(140.0, 20.0),
            _ => panic!("{e:?}"),
        }
        edit_all(s, &[(0, e)], None);
    };
    let corner = [200, 100];
    let rectangle = json!({"corner": corner, "opposite": [120, 40]});
    let cases: [(&str, Value, Element, Resize); 7] = [
        ("rectangle", rectangle.clone(), point(2, 0), push),
        ("rectangle", rectangle, point(2, 0), typed),
        ("slot", json!({"a": [120, 60], "b": corner, "radius": 8}), point(4, 1), free_end),
        ("circle", json!({"center": corner, "radius": 10}), point(0, 0), bigger),
        ("ellipse", json!({"center": corner, "rx": 20, "ry": 10}), point(0, 0), bigger),
        ("polygon", json!({"center": corner, "radius": 20, "sides": 5, "angle": 10}), point(0, 0), bigger),
        ("spline", json!({"points": [[100, 40], [150, 40], corner]}), point(0, 2), bigger),
    ];
    for (n, (command, params, el, resize)) in cases.into_iter().enumerate() {
        for (deleted, dropped) in [(false, false), (true, false), (false, true), (true, true)] {
            let what = format!("{n}: {command}, deleted {deleted}, dropped {dropped}");
            let mut s = on_the_plain_board();
            if dropped {
                s.execute(command, &params).unwrap();
                drop_by(&mut s, &[(el, [150.0, 60.0])]);
                drop_by(&mut s, &[(el, [200.0, 100.0])]);
            } else {
                draw(&mut s, command, params.clone());
            }
            assert_eq!(links(&s), 1, "{what}");
            let el = linked(&s)[0];
            if deleted {
                delete_link(&mut s, el)
            } else {
                assert_eq!(disconnect(&mut s, el), 1)
            }
            resize(&mut s);
            let was = s.active_sketch().unwrap().clone();
            rebuild_unchanged(&mut s);
            assert_same_curves(&s, &was);
            for length in [600, 300, 400] {
                edit_first_step(&mut s, json!({"length": length}));
                assert_eq!(links(&s), 0, "{what}");
                assert_same_form(&s, &was.entities, &format!("{what}, {length}"));
            }
            assert_same_curves(&s, &was);
        }
    }
}

/// A plain rectangle with a dimension to a linked circle that slides along an edge: when both were changed by a push of the
/// rectangle's side, it keeps its size and the circle its link, whatever the body does.
#[test]
fn a_dimension_from_a_plain_rectangle_leaves_a_sliding_link() {
    for level in [false, true] {
        let mut s = on_the_plain_board();
        draw(&mut s, "circle", json!({"center": [200, 50], "radius": 10}));
        s.execute("rectangle", &json!({"corner": [20, -40], "opposite": [90, 10]})).unwrap();
        if level {
            s.execute("constrain", &json!({"kind": "horizontal_vertical", "entities": [1]})).unwrap();
        }
        let corner = Element::Point { entity: 1, index: 1 };
        s.execute("constrain", &json!({"kind": "point_distance", "elements": [corner, point(0, 0)], "value": 120})).unwrap();
        let at = |s: &Session, k: u32, index: u32| point_of(entities(s), point(k, index)).unwrap();
        let (a, b) = (at(&s, 1, 0), at(&s, 3, 0));
        let out = (b - at(&s, 3, 1)).normalize() * 15.0;
        let pushed: Vec<_> = (1..).zip(SketchEntity::rectangle_lines(a, b + out)).collect();
        let id = s.active_sketch.unwrap();
        s.execute("set_entity", &json!({"sketch": id.0, "entities": edits(pushed), "keep_sizes": true})).unwrap();
        let size = |s: &Session| [1, 2].map(|k| at(s, k, 0).distance(at(s, k, 1)));
        let was = s.active_sketch().unwrap().clone();
        assert_eq!(links(&s), 1);
        let [w, h] = size(&s);
        rebuild_unchanged(&mut s);
        assert_same_curves(&s, &was);
        for length in [420, 380, 400] {
            edit_first_step(&mut s, json!({"length": length}));
            let what = format!("level {level}, {length}: {:?}", entities(&s));
            assert_eq!(links(&s), 1, "{what}");
            let [x, y] = size(&s);
            assert!((x - w).abs() < 1e-3 && (y - h).abs() < 1e-3, "{w} x {h}, then {what}");
            assert!((at(&s, 1, 1).distance(at(&s, 0, 0)) - 120.0).abs() < 1e-3, "{what}");
        }
        assert_same_curves(&s, &was);
    }
}

/// How long the lines of the sketch are and which way they run, and the radii of its round curves.
fn sizes(s: &Session) -> Vec<DVec2> {
    let size = |e: &SketchEntity| match e {
        SketchEntity::Line { a, b } => *b - *a,
        e => DVec2::new(shapecraft_doc::constraints::curve(e).unwrap().1, 0.0),
    };
    entities(s).iter().map(size).collect()
}

/// A plain rectangle with a dimension to a linked shape, its side then pushed out or typed: on a rebuild both only move, as far
/// as the link lets them.
#[test]
fn a_dimension_to_a_linked_shape_resizes_nothing() {
    let shapes = [
        ("slides", "circle", json!({"center": [200, 50], "radius": 10})),
        ("slides", "slot", json!({"a": [200, 53], "b": [160, -17], "radius": 8})),
        ("slides", "rectangle", json!({"corner": [200, 50], "opposite": [170, 80]})),
        ("stays", "circle", json!({"center": [200, -100], "radius": 10})),
        ("stays", "rectangle", json!({"corner": [200, 100], "opposite": [170, 80]})),
    ];
    let mut wrong = Vec::new();
    for (kind, command, params) in shapes {
        for (level, then) in [false, true].into_iter().flat_map(|level| ["pushed", "typed", "left", "as it was"].map(|then| (level, then)))
        {
            let mut s = on_the_plain_board();
            draw(&mut s, command, params.clone());
            let el = linked(&s)[0];
            let k = entities(&s).len() as u32;
            s.execute("rectangle", &json!({"corner": [20, -40], "opposite": [90, 10]})).unwrap();
            if level {
                s.execute("constrain", &json!({"kind": "horizontal_vertical", "entities": [k]})).unwrap();
            }
            let corner = point(k, 1);
            let away = |s: &Session| point_of(entities(s), corner).unwrap().distance(point_of(entities(s), el).unwrap());
            let value = if then == "as it was" { away(&s) } else { away(&s).round() + 1.0 };
            s.execute("constrain", &json!({"kind": "point_distance", "elements": [corner, el], "value": value})).unwrap();
            if then == "typed" {
                s.execute("constrain", &json!({"kind": "distance", "entities": [k], "value": 85})).unwrap();
            } else if then == "pushed" {
                let [a, b] = [point(k, 0), point(k + 2, 0)].map(|el| point_of(entities(&s), el).unwrap());
                let out = (b - point_of(entities(&s), point(k + 2, 1)).unwrap()).normalize() * 15.0;
                let u = (point_of(entities(&s), corner).unwrap() - a).normalize();
                let c = [a, a + u * ((b - a).dot(u) + 15.0), b + out, a + (b - a) - u * (b - a).dot(u)];
                let pushed: Vec<_> = (0..4).map(|i| (k + i as u32, SketchEntity::Line { a: c[i], b: c[(i + 1) % 4] })).collect();
                let id = s.active_sketch.unwrap();
                s.execute("set_entity", &json!({"sketch": id.0, "entities": edits(pushed), "keep_sizes": true})).unwrap();
            }
            let was = s.active_sketch().unwrap().clone();
            let before = sizes(&s);
            rebuild_unchanged(&mut s);
            assert_same_curves(&s, &was);
            for length in [420, 380, 400] {
                edit_first_step(&mut s, json!({"length": length}));
                let off = sizes(&s).iter().zip(&before).map(|(a, b)| a.distance(*b)).fold(0.0, f64::max);
                let (count, gap) = (links(&s), (away(&s) - value).abs());
                if count != 1 || off > 1e-3 || gap > 1e-3 {
                    wrong.push(format!(
                        "{command} {kind}, level {level}, {then}, {length}: {count} links, sizes off by {off:.2}, dimension by {gap:.4}"
                    ));
                }
            }
            assert_same_curves(&s, &was);
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// The rectangle, linked partway along the board's right side, is moved up by its lower side, then its upper one, past the
/// side's end at y = 100.
fn slid_past_the_corner() -> Session {
    let mut s = on_the_plain_board();
    draw(&mut s, "rectangle", json!({"corner": [200, 80], "opposite": [150, 95]}));
    assert_eq!(linked(&s), [point(1, 0)]);
    for (low, top) in [(80.0, 140.0), (115.0, 140.0)] {
        let pushed = sides(&s, [200.0, low], [150.0, top]);
        edit_all(&mut s, &pushed, None);
    }
    assert_rectangle(&s, [200.0, 115.0], [150.0, 140.0]);
    s
}

#[test]
fn a_shape_that_slid_past_its_edges_end_stays_there() {
    let mut circle = on_the_plain_board();
    draw(&mut circle, "circle", json!({"center": [200, 50], "radius": 10}));
    edit_all(&mut circle, &[(0, SketchEntity::Circle { center: DVec2::new(200.0, 130.0), radius: 10.0 })], None);
    assert_circle(&circle, 0, [200.0, 130.0], 10.0);
    let mut typed = slid_past_the_corner();
    typed.execute("constrain", &json!({"kind": "distance", "entities": [0], "value": 70})).unwrap();
    let mut saved = slid_past_the_corner();
    saved.execute("exit_sketching", &json!({})).unwrap();
    let mut saved = saved_and_loaded(&mut saved, "past");
    reopen(&mut saved);
    for (what, mut s) in [("circle", circle), ("rectangle", slid_past_the_corner()), ("typed width", typed), ("saved", saved)] {
        assert_eq!(links(&s), 1, "{what}");
        let was = s.active_sketch().unwrap().clone();
        rebuild_unchanged(&mut s);
        assert_same_curves(&s, &was);
        assert_eq!(constraints(&s), was.constraints, "{what}");
        for length in [600.0, 400.0] {
            edit_first_step(&mut s, json!({"length": length}));
            assert_eq!(links(&s), 1, "{what}");
            assert_moved(&s, &was.entities, [length / 2.0 - 200.0, 0.0]);
        }
    }
}

/// On a round edge it's past the end when it's on the rest of the circle.
#[test]
fn a_shape_that_slid_past_a_round_edges_end_stays_there() {
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    solid(&mut s, json!({"kind": "cylinder", "at": [200, 0, -5], "diameter": 100, "height": 40, "result": "subtract"}));
    sketch_at_20(&mut s);
    draw(&mut s, "circle", json!({"center": [160, 30], "radius": 10}));
    assert!(matches!(constraints(&s).last(), Some(Constraint::Coincident { b: Element::BodyEdge { .. }, .. })), "{:?}", constraints(&s));
    edit_all(&mut s, &[(0, SketchEntity::Circle { center: DVec2::new(230.0, 40.0), radius: 10.0 })], None);
    assert_circle(&s, 0, [230.0, 40.0], 10.0);
    let was = s.active_sketch().unwrap().clone();
    rebuild_unchanged(&mut s);
    assert_same_curves(&s, &was);
    change_step(&mut s, 1, json!({"at": [198, 0, -5]}));
    assert_eq!(links(&s), 1);
    let p = points(&entities(&s)[0])[0];
    assert!((p.distance(DVec2::new(198.0, 0.0)) - 50.0).abs() < 1e-4 && p.distance(DVec2::new(230.0, 40.0)) < 2.0, "{p:?}");
}

/// One that was within its edge goes no further than the edge does when that gets shorter.
#[test]
fn a_shape_within_its_edge_stays_on_it_when_it_gets_shorter() {
    let mut s = on_the_plain_board();
    draw(&mut s, "circle", json!({"center": [200, 50], "radius": 10}));
    edit_all(&mut s, &[(0, SketchEntity::Circle { center: DVec2::new(200.0, 80.0), radius: 10.0 })], None);
    assert!(last_logged(&s).get("past").is_none());
    edit_first_step(&mut s, json!({"width": 100}));
    assert_circle(&s, 0, [200.0, 50.0], 10.0);
    edit_first_step(&mut s, json!({"width": 200}));
    assert_circle(&s, 0, [200.0, 80.0], 10.0);
}

/// Points that aren't linked, or aren't there, are no trouble in "past", and a live call's isn't kept.
#[test]
fn recorded_points_past_an_edge_that_dont_fit_are_left_out() {
    let mut s = slid_past_the_corner();
    let good = last_logged(&s)["past"].clone();
    assert_eq!(good, json!([point(1, 0)]));
    for (past, y) in [(json!([point(9, 9), point(0, 0), good[0]]), 115.0), (json!([point(9, 9)]), 100.0), (json!("x"), 100.0)] {
        let mut s = s.fork();
        s.doc.history.last_mut().unwrap().entries.last_mut().unwrap().params["past"] = past;
        grow(&mut s);
        assert_eq!(links(&s), 1);
        assert_rectangle(&s, [300.0, y], [250.0, y + 25.0]);
    }
    edit_first_step(&mut s, json!({"length": 400}));
    let within = edits(sides(&s, [200.0, 60.0], [150.0, 90.0]));
    let id = s.active_sketch.unwrap();
    s.execute("set_entity", &json!({"sketch": id.0, "entities": within, "past": [point(1, 0)]})).unwrap();
    assert!(last_logged(&s).get("past").is_none());
}

/// Curves that no sketch can have aren't built from a recorded step: their corners alone could fill the memory.
#[test]
fn recorded_polygons_with_too_many_sides_are_left_out() {
    use crate::links::recorded_curves;
    let polygon = |sides: u32| json!([[0, {"type": "polygon", "center": [0, 0], "radius": 5, "sides": sides, "angle": 0}]]);
    for (sides, fits) in [(2, false), (3, true), (5000, true), (5001, false), (20_000_000, false)] {
        assert_eq!(recorded_curves(Some(&polygon(sides))).is_some(), fits, "{sides}");
    }
    // What the app can have recorded stays good: a line that the solver left without a length, and an imported spline.
    let spline = SketchEntity::Spline { points: (0..1500).map(|x| DVec2::new(f64::from(x), 0.0)).collect() };
    let line = SketchEntity::Line { a: DVec2::ONE, b: DVec2::ONE };
    assert_eq!(recorded_curves(Some(&json!([[0, line], [1, spline]]))), Some(vec![(0, line), (1, spline)]));
    // In a whole rebuild.
    let mut s = on_the_plain_board();
    draw(&mut s, "polygon", json!({"center": [200, 100], "radius": 20, "sides": 5, "angle": 0}));
    let to = SketchEntity::Polygon { center: DVec2::new(200.0, 100.0), radius: 30.0, sides: 5, angle: 0.0, inner: false };
    edit_all(&mut s, &[(0, to)], None);
    s.execute("constrain", &json!({"kind": "radius", "entities": [0], "value": 40})).unwrap();
    let step = s.doc.history.last_mut().unwrap();
    for (entry, key) in step.entries.iter_mut().rev().zip(["to", "was"]) {
        assert_eq!(entry.params[key][0][1]["sides"], json!(5));
        entry.params[key][0][1]["sides"] = json!(20_000_000);
    }
    grow(&mut s);
    assert!(matches!(entities(&s), [SketchEntity::Polygon { sides: 5, .. }]), "{:?}", entities(&s));
}

#[test]
fn disconnect_takes_a_limited_number_of_points() {
    let mut s = on_the_plain_board();
    draw(&mut s, "circle", json!({"center": [200, 100], "radius": 10}));
    let was = constraints(&s).to_vec();
    let many = vec![[0, 0]; 10_001];
    let err = s.execute("disconnect", &json!({"points": many})).unwrap_err().to_string();
    assert!(err.contains("too many"), "{err}");
    assert_eq!(constraints(&s), was);
    s.execute("disconnect", &json!({"points": many[1..]})).unwrap();
    assert_eq!(links(&s), 0);
    // The points it freed besides, in a recorded step.
    let entry = s.doc.history.last_mut().unwrap().entries.last_mut().unwrap();
    (entry.params["points"], entry.params["also"]) = (json!([[0, 0]]), json!(many));
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": 0, "params": {"length": LONGER}})).unwrap();
    let error = s.doc.history.last().unwrap().error.clone();
    assert!(error.as_ref().is_some_and(|e| e.contains("too many")), "{error:?}");
}
