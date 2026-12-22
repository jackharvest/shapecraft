use std::collections::BTreeSet;

use glam::{DVec2, DVec3};
use serde_json::{Value, json};
use shapecraft_doc::{Along, Constraint, Element, ItemId, LineSpot, Pick, RoundSpot, Sketch, SketchEntity, SketchPlane};
use shapecraft_kernel::EdgeCurve;

use super::{CommandSpec, always};
use crate::{EngineError, Params, Result, Session};

fn in_sketch(s: &Session) -> bool {
    s.active_sketch.is_some()
}

/// Trim and Extend reach the curves of every shown sketch, open or not.
fn has_sketch(s: &Session) -> bool {
    !s.doc.sketches.is_empty()
}

pub(super) fn commands() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "sketch",
            label: "Sketch",
            menu: "Tools/Sketch",
            shortcut: None,
            help: "Choose a plane or a flat face to sketch on",
            params: r#"{"plane": "xy"|"xz"|"yz"} | {"body": id, "face": n} | {"construction": id} | {"origin":[x,y,z],"normal":[x,y,z],"x_dir":[x,y,z]?}, "look": false? (the open app keeps its camera)  (returns the frame: origin, x (u), y (v), normal)"#,
            modifies: true,
            enabled: always,
            run: new_sketch,
        },
        CommandSpec {
            id: "duplicate_sketch",
            label: "Duplicate Sketch",
            menu: "",
            shortcut: None,
            help: "A copy of a whole sketch in place, on the same plane and in the same folder (Paste of a copied sketch)",
            params: r#"{"sketch": id}  (returns the copy's id and name; the copy ends up selected)"#,
            modifies: true,
            enabled: |s| !s.doc.sketches.is_empty(),
            run: duplicate_sketch,
        },
        CommandSpec {
            id: "change_sketch_plane",
            label: "Change Sketch Plane",
            menu: "",
            shortcut: None,
            help: "Move a sketch onto another plane or flat face; its curves keep their shape",
            params: r#"{"sketch": id, "plane": "xy"|"xz"|"yz"} | {"sketch": id, "body": id, "face": n} | {"sketch": id, "construction": id} | {"sketch": id, "origin":[x,y,z],"normal":[x,y,z]}"#,
            modifies: true,
            enabled: |s| !s.doc.sketches.is_empty(),
            run: change_sketch_plane,
        },
        CommandSpec {
            id: "break_curve",
            label: "Break",
            menu: "",
            shortcut: None,
            help: "Split a sketch curve in two at a point",
            params: r#"{"entity": n, "at": [u,v], "sketch": id?}  (a line, arc or spline; the point is moved onto the curve)"#,
            modifies: true,
            enabled: in_sketch,
            run: break_curve,
        },
        CommandSpec {
            id: "exit_sketching",
            label: "Exit Sketching",
            menu: "",
            shortcut: None,
            help: "Leave the sketch",
            params: "{}",
            modifies: true,
            enabled: in_sketch,
            run: exit_sketching,
        },
        CommandSpec {
            id: "line",
            label: "Line",
            menu: "Sketch/Line",
            shortcut: Some("L"),
            help: "Click point after point; Return ends the chain",
            params: r#"{"a":[u,v], "b":[u,v], "hold": true? (keeps the ends on the curves and body edges they touch, and a line level, upright or square to the one it continues), "entity", "holds", "joins" (what a replay uses)} in the active sketch's plane, millimeters"#,
            modifies: true,
            enabled: in_sketch,
            run: |s, p| {
                let (a, b) = (p.vec2("a")?, p.vec2("b")?);
                if a.distance(b) < 1e-9 {
                    return Err(EngineError::BadParams("line has zero length".into()));
                }
                draw_held(s, p, SketchEntity::Line { a, b })
            },
        },
        CommandSpec {
            id: "rectangle",
            label: "Rectangle",
            menu: "Sketch/Rectangle",
            shortcut: Some("R"),
            help: "Click one corner, then the opposite one",
            params: r#"{"corner":[u,v], "opposite":[u,v]} | {"center":[u,v], "size":[w,h]} | {"points":[[u,v],[u,v],[u,v]]} (3 Points: one side, then the width; a turned rectangle is four lines); "anchor": false: a point drawn on the origin isn't held there"#,
            modifies: true,
            enabled: in_sketch,
            run: |s, p| {
                if p.has("points") {
                    let pts: [[f64; 2]; 3] = p.parse("points")?;
                    let [a, b, c] = pts.map(glam::DVec2::from_array);
                    let side = b - a;
                    let n = side.perp().try_normalize().ok_or_else(|| EngineError::BadParams("the first side has no length".into()))?;
                    let w = (c - b).dot(n);
                    if !w.is_finite() || w.abs() < 1e-9 || !a.is_finite() || !side.is_finite() {
                        return Err(EngineError::BadParams("rectangle needs a width and a height".into()));
                    }
                    let corners = [a, b, b + n * w, a + n * w];
                    let out = add_lines(s, p, [0, 1, 2, 3].map(|i| SketchEntity::Line { a: corners[i], b: corners[(i + 1) % 4] }))?;
                    let out = hold_rectangle(s, out)?;
                    return mark_start(s, p, out, Some(a));
                }
                let (a, b, start) = if p.has("center") {
                    let (c, size) = (p.vec2("center")?, p.vec2("size")?);
                    (c - size.abs() / 2.0, c + size.abs() / 2.0, None)
                } else {
                    let corner = p.vec2("corner")?;
                    (corner, p.vec2("opposite")?, Some(corner))
                };
                let size = (b - a).abs();
                if size.x < 1e-9 || size.y < 1e-9 {
                    return Err(EngineError::BadParams("rectangle needs a width and a height".into()));
                }
                // Four lines, as the reference draws it: each side can be picked on its own.
                let out = add_lines(s, p, SketchEntity::rectangle_lines(a, b))?;
                let out = hold_rectangle(s, out)?;
                mark_start(s, p, out, start)
            },
        },
        CommandSpec {
            id: "polygon",
            label: "Polygon",
            menu: "Sketch/Polygon",
            shortcut: Some("G"),
            help: "Click the center, then a corner. Type to set the size",
            params: r#"{"center":[u,v], "radius": r, "sides": 5, "angle": degrees (90: a corner points up)}"#,
            modifies: true,
            enabled: in_sketch,
            run: |s, p| {
                let center = p.vec2("center")?;
                let radius = p.f64("radius")?;
                let sides = p.f64_or("sides", 5.0)?;
                if radius <= 1e-9 || !(3.0..=f64::from(SketchEntity::MAX_SIDES)).contains(&sides) {
                    return Err(EngineError::BadParams(format!(
                        "a polygon needs a positive radius and 3–{} sides",
                        SketchEntity::MAX_SIDES
                    )));
                }
                let angle = p.f64_or("angle", 90.0)?.to_radians();
                add_entity(s, p, SketchEntity::Polygon { center, radius, sides: sides as u32, angle, inner: false })
            },
        },
        CommandSpec {
            id: "slot",
            label: "Slot",
            menu: "Sketch/Slot",
            shortcut: None,
            help: "Click the two end centers (or the middle and one end), then pull out the radius",
            params: r#"{"a":[u,v], "b":[u,v], "radius": r}  (the two end centers) | {"middle":[u,v], "b":[u,v], "radius": r}  (two lines and two arcs, with a construction line between the centers)"#,
            modifies: true,
            enabled: in_sketch,
            run: slot,
        },
        CommandSpec {
            id: "extend",
            label: "Extend",
            menu: "Sketch/Extend",
            shortcut: None,
            help: "Click a line or an arc near an end: it grows to the next curve in its way",
            params: r#"{"entity": n, "at": [u,v], "sketch": id?}  (the end nearer to the point; the other one when nothing lies beyond it)"#,
            modifies: true,
            enabled: has_sketch,
            run: extend,
        },
        CommandSpec {
            id: "arc",
            label: "Arc",
            menu: "Sketch/Arc",
            shortcut: Some("A"),
            help: "Click the start, the end, then a point the arc passes through",
            params: r#"{"a":[u,v], "mid":[u,v], "b":[u,v], "hold": true? (keeps the ends on the curves and body edges they touch), "entity", "holds", "joins" (what a replay uses)}  (start, a point on the arc, end)"#,
            modifies: true,
            enabled: in_sketch,
            run: |s, p| {
                let (a, mid, b) = (p.vec2("a")?, p.vec2("mid")?, p.vec2("b")?);
                if shapecraft_doc::circle_through(a, mid, b).is_none() || a.distance(b) < 1e-9 {
                    return Err(EngineError::BadParams("the three points of an arc can't be in a line".into()));
                }
                draw_held(s, p, SketchEntity::Arc { a, mid, b })
            },
        },
        CommandSpec {
            id: "ellipse",
            label: "Ellipse",
            menu: "Sketch/Ellipse",
            shortcut: None,
            help: "Click the center, then the end of one axis, then pull out the other",
            params: r#"{"center":[u,v], "rx": mm, "ry": mm, "angle": degrees (0)}"#,
            modifies: true,
            enabled: in_sketch,
            run: |s, p| {
                let center = p.vec2("center")?;
                let (rx, ry) = (p.f64("rx")?, p.f64("ry")?);
                if rx <= 1e-9 || ry <= 1e-9 {
                    return Err(EngineError::BadParams("both radii must be positive".into()));
                }
                let angle = p.f64_or("angle", 0.0)?.to_radians();
                add_entity(s, p, SketchEntity::Ellipse { center, rx, ry, angle })
            },
        },
        CommandSpec {
            id: "constrain",
            label: "Constrain",
            menu: "",
            shortcut: None,
            help: "Tie the selected sketch elements together; the sketch keeps it from then on",
            params: r#"{"kind": "parallel"|"perpendicular"|"tangent"|"coincident"|"midpoint"|"concentric"|"horizontal_vertical"|"equal"|"symmetry"|"lock"|"distance"|"radius"|"angle"|"point_distance"|"offset", "sketch": id?, "entities": [n]? (default: the selected elements, in selection order; symmetry takes two elements and then the axis line; with one selected body edge on the sketch plane and one sketch element, concentric, tangent, equal, parallel, perpendicular and coincident hold that edge still), "value": n? (dimensions; offset: the new distance of the offset that "entities" is a copy in), "along": "absolute"|"horizontal"|"vertical"? (distance), "elements": [{"kind": "point", "entity", "index"}, {"kind": "point"|"segment", …}]? (point_distance; default: the picked points, then a picked line; or two parallel lines, which it keeps parallel; one of the two can be a body edge that shows as a line on the sketch plane: one off the plane comes in as a line that follows it; angle: two lines, or a line and such an edge, which holds still; horizontal_vertical with two points lines them up; lock: "elements" gives the points to hold where they are, besides the curves in "entities", which default to the selected ones), "on_body": true? (coincident with one point in "elements": holds it on the body's corner, edge middle, circle center or crossing under it)}"#,
            modifies: true,
            enabled: in_sketch,
            run: constrain,
        },
        CommandSpec {
            id: "unlock",
            label: "Unlock",
            menu: "",
            shortcut: None,
            help: "Free sketch curves and points that were locked in place (curves: the selected ones; points: given as elements)",
            params: r#"{"sketch": id?, "entities": [n]? (default: the selected elements), "elements": [{"kind": "point", "entity", "index"} | {"kind": "center", "lines": [a, b, c, d]}]? (the points to free; none by default)}"#,
            modifies: true,
            enabled: in_sketch,
            run: unlock,
        },
        CommandSpec {
            id: "delete_constraint",
            label: "Delete Constraint",
            menu: "",
            shortcut: None,
            help: "Remove one of the sketch's constraints",
            params: r#"{"sketch": id?, "index": n} or {"sketch": id?, "kind": "distance"|"point_distance"|"radius"|"angle", "elements": [Element, …] (in dimension order), "type": "absolute"|"horizontal"|"vertical"? (distance; default absolute)}"#,
            modifies: true,
            enabled: in_sketch,
            run: delete_constraint,
        },
        CommandSpec {
            id: "place_dimension",
            label: "Move Dimension",
            menu: "",
            shortcut: None,
            help: "Move a kept dimension's value out of the way; nothing it measures changes",
            params: r#"{"kind": "distance"|"point_distance"|"radius", "sketch": id?, "elements": [{"kind": "segment"|"point"|"curve", "entity", "index"}, …] (as the dimension has them), "along": n (a length or distance: 0 at its first end, 1 at its second, less or more past them; a circle: 0 at the center, 1 at the rim, more outside), "out": mm (a length or distance: how far from what it measures, negative on the other side), "angle": degrees (a circle), "type": "absolute"|"horizontal"|"vertical"? (distance: its Distance Type)}"#,
            modifies: true,
            enabled: in_sketch,
            run: place_dimension,
        },
        CommandSpec {
            id: "disconnect",
            label: "Disconnect",
            menu: "",
            shortcut: None,
            help: "Free the selected elements from their constraints",
            params: r#"{"sketch": id?, "entities": [n]? | "points": [[entity, index], …]? | "centers": [[a, b, c, d], …]? (rectangles' middles, by their four lines; default: the selected elements, points or middles)}"#,
            modifies: true,
            enabled: in_sketch,
            run: disconnect,
        },
        CommandSpec {
            id: "make_construction",
            label: "Make Construction",
            menu: "",
            shortcut: None,
            help: "Turn the selected elements into construction geometry (dashed, not part of profiles), or back",
            params: r#"{"sketch": id?, "entities": [n]? (default: the selected elements)}"#,
            modifies: true,
            enabled: in_sketch,
            run: |s, p| {
                let (id, ents) = picked_entities(s, p)?;
                let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
                // All construction already: back to normal; otherwise all become construction.
                let all = ents.iter().all(|e| sketch.construction.contains(e));
                for e in &ents {
                    if all {
                        sketch.construction.remove(e);
                    } else {
                        sketch.construction.insert(*e);
                    }
                }
                Ok(json!({ "construction": !all }))
            },
        },
        CommandSpec {
            id: "trim",
            label: "Trim",
            menu: "Sketch/Trim",
            shortcut: Some("T"),
            help: "Click a piece of a sketch curve to cut it back to the nearest crossings",
            params: r#"{"entity": n, "at": [u,v], "sketch": id?}  (removes the piece of curve n around the point)"#,
            modifies: true,
            enabled: has_sketch,
            run: trim,
        },
        CommandSpec {
            id: "find_open_ends",
            label: "Find Open Ends",
            menu: "",
            shortcut: None,
            help: "List the ends of a sketch's curves that touch nothing else (why a profile won't close)",
            params: r#"{"sketch": id?}  (default: the open sketch) → {"ends": [[x,y,z]...], "local": [[u,v]...]}"#,
            modifies: false,
            enabled: always,
            run: |s, p| {
                let id = target_sketch(s, p)?;
                let k = s.doc.sketch(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
                let local = k.open_ends();
                let ends: Vec<[f64; 3]> = local.iter().map(|e| k.plane.to_world(*e).to_array()).collect();
                let local: Vec<[f64; 2]> = local.iter().map(|e| e.to_array()).collect();
                Ok(json!({ "ends": ends, "local": local }))
            },
        },
        CommandSpec {
            id: "sketch_fillet",
            label: "Fillet",
            menu: "Sketch/Fillet",
            shortcut: None,
            help: "Round corners where two sketch lines meet with tangent arcs",
            params: r#"{"corners": [[u,v]...]?, "radius": mm, "entities": [n]?, "sketch": id?}  (default corners: those of the picked lines, else every corner)"#,
            modifies: true,
            enabled: in_sketch,
            run: sketch_fillet,
        },
        CommandSpec {
            id: "sketch_chamfer",
            label: "Chamfer",
            menu: "Sketch/Chamfer",
            shortcut: None,
            help: "Cut corners where two sketch lines meet with a straight line",
            params: r#"{"corners": [[u,v]...]?, "distance": mm, "distance2": mm?, "entities": [n]?, "sketch": id?}  (distance2: along the second side; default corners: those of the picked lines, else every corner)"#,
            modifies: true,
            enabled: in_sketch,
            run: sketch_chamfer,
        },
        CommandSpec {
            id: "fillet_radius",
            label: "Fillet Radius",
            menu: "",
            shortcut: None,
            help: "Give a sketch fillet (and the fillets made with it) a new radius, keeping the corners they round",
            params: r#"{"entity": n, "radius": mm, "sketch": id?}  (the arc's lines stay on their lines; arcs held equal to it change too)"#,
            modifies: true,
            enabled: in_sketch,
            run: fillet_radius,
        },
        CommandSpec {
            id: "offset_edge",
            label: "Offset Edge",
            menu: "Sketch/Offset Edge/Single",
            shortcut: Some("O"),
            help: "Draw a parallel copy of the selected sketch curves",
            params: r#"{"distance": mm, "entities": [n]? | "region": n | "edges": [{"body": id, "edge": n}], "sketch": id?, "dimension": true? (curves and regions: one dimension holds the whole offset), "at": [u, v]? (where on the source it goes) | "body": id, "face": n}  (default: the selected curves or region; connected curves offset as one chain; positive is outwards, or left of a line; edges of bodies on the sketch's plane add only their offset; a flat body face's outline goes into a new sketch on it)"#,
            modifies: true,
            enabled: |s| {
                s.active_sketch.is_some()
                    || s.selection.iter().any(|p| matches!(p, Pick::Region { .. } | Pick::SketchEntity { .. } | Pick::Face { .. }))
            },
            run: offset_edge,
        },
        CommandSpec {
            id: "offset_body_edge",
            label: "Offset Edge",
            menu: "",
            shortcut: None,
            help: "Draw a body edge's parallel copy on one of its flat faces, in a new sketch on that face",
            params: r#"{"body": id, "edge": n, "face": n, "distance": mm}  (positive is into the face)"#,
            modifies: true,
            enabled: |s| !s.doc.bodies.is_empty(),
            run: offset_body_edge,
        },
        CommandSpec {
            id: "project_sketch",
            label: "Project as Sketch",
            menu: "",
            shortcut: None,
            help: "Project body edges and faces onto a face or plane, into a new sketch there (Project from outside a sketch)",
            params: r#"{"items": [{"body": id, "edge": n} | {"body": id, "face": n}], "to": {"body": id, "face": n} | {"plane": id}}"#,
            modifies: true,
            enabled: |s| !s.doc.bodies.is_empty(),
            run: project_sketch,
        },
        CommandSpec {
            id: "text",
            label: "Text",
            menu: "Sketch/Text…",
            shortcut: None,
            help: "Write letters into the sketch; they enclose regions you can extrude",
            params: r#"{"at": [u,v], "text": "…", "size": mm (10), "angle": degrees (0), "font": "family"?}  (an installed font family; default a plain sans-serif)"#,
            modifies: true,
            enabled: in_sketch,
            run: |s, p| {
                let at = p.vec2("at")?;
                let text = p.str("text")?.to_string();
                let size = p.f64_or("size", 10.0)?;
                let angle = p.f64_or("angle", 0.0)?;
                if text.trim().is_empty() || text.chars().count() > shapecraft_doc::text::MAX_CHARS {
                    return Err(EngineError::BadParams(format!("text must be 1–{} characters", shapecraft_doc::text::MAX_CHARS)));
                }
                if !(size.is_finite() && size > 1e-3 && size < 1e5 && angle.is_finite() && at.is_finite()) {
                    return Err(EngineError::BadParams("size, angle and position must be finite (size > 0)".into()));
                }
                if !shapecraft_doc::text::available() {
                    return Err(EngineError::NotAvailable("no system font found to draw text with".into()));
                }
                let font = p.opt_str("font").map(str::trim).filter(|f| !f.is_empty() && f.len() <= 200).map(str::to_string);
                add_entity(s, p, SketchEntity::Text { origin: at, text, size, angle: angle.to_radians(), font })
            },
        },
        CommandSpec {
            id: "project",
            label: "Project",
            menu: "Sketch/Project",
            shortcut: Some("P"),
            help: "Copy body edges, a face's outline or another sketch's curves into the sketch, flattened onto its plane",
            params: r#"{"edges": [{"body": id, "edge": n}]?, "faces": [{"body": id, "face": n}]?, "curves": [{"sketch": id, "entity": n} | {"sketch": id, "entities": [n]} | {"sketch": id} (all of them)]? (of other sketches), "sketch": id?, "linked": true? (one edge off the plane that shows as a line comes in as a line that follows it, or the one there is is given), "holds", "line", "side" (what a replay uses)}  (default: the selected edges, faces and curves)"#,
            modifies: true,
            enabled: in_sketch,
            run: project,
        },
        CommandSpec {
            id: "spline",
            label: "Spline",
            menu: "Sketch/Spline/Fit",
            shortcut: Some("I"),
            help: "Click the points it should pass through (or, with control, the points that pull it); Return ends it",
            params: r#"{"points": [[u,v], …], "control": false}  (2–1000 points; control: they're control points)"#,
            modifies: true,
            enabled: in_sketch,
            run: |s, p| {
                let raw: Vec<[f64; 2]> = p.parse("points")?;
                if raw.len() < 2 || raw.len() > 1000 || raw.iter().flatten().any(|v| !v.is_finite()) {
                    return Err(EngineError::BadParams("a spline needs 2–1000 finite points".into()));
                }
                let points: Vec<glam::DVec2> = raw.iter().map(|q| glam::DVec2::new(q[0], q[1])).collect();
                if points.windows(2).any(|w| w[0].distance(w[1]) < 1e-9) {
                    return Err(EngineError::BadParams("spline points must be distinct".into()));
                }
                if p.bool_or("control", false) {
                    return add_entity(s, p, SketchEntity::ControlSpline { poles: points });
                }
                add_entity(s, p, SketchEntity::Spline { points })
            },
        },
        CommandSpec {
            id: "set_entity",
            label: "Edit Sketch Element",
            menu: "",
            shortcut: None,
            help: "Replace a sketch element, e.g. after editing one of its dimensions (several at once with \"entities\")",
            params: r#"{"sketch": id, "entity": n, "value": {"type": "line", "a": [u,v], "b": [u,v]} | …} | {"sketch": id, "entities": [[n, value], …]}; "hold": [n, 0|1]? (a line's or arc's end, dropped there: it links to the body edge or corner it's on); "keep_sizes": bool? (dimensions on the elements keep their values, as drags ask; without it they take the new sizes)"#,
            modifies: true,
            enabled: |_| true,
            run: set_entity,
        },
        CommandSpec {
            id: "circle",
            label: "Circle",
            menu: "Sketch/Circle",
            shortcut: Some("C"),
            help: "Place the center, then drag out the radius.",
            params: r#"{"center":[u,v], "radius": r}"#,
            modifies: true,
            enabled: in_sketch,
            run: |s, p| {
                let center = p.vec2("center")?;
                let radius = p.f64("radius")?;
                if radius <= 1e-9 {
                    return Err(EngineError::BadParams("radius must be positive".into()));
                }
                add_entity(s, p, SketchEntity::Circle { center, radius })
            },
        },
    ]
}

fn set_entity(s: &mut Session, p: &Params) -> Result<Value> {
    let id = p.id("sketch")?;
    let edits: Vec<(f64, SketchEntity)> =
        if p.has("entities") { p.parse("entities")? } else { vec![(p.f64("entity")?, p.parse("value")?)] };
    if edits.is_empty() || edits.len() > 10_000 {
        return Err(EngineError::BadParams("give 1–10000 elements".into()));
    }
    for (_, value) in &edits {
        let ok = match value {
            SketchEntity::Line { a, b } => a.distance(*b) > 1e-9,
            SketchEntity::Rectangle { min, max } => max.x - min.x > 1e-9 && max.y - min.y > 1e-9,
            SketchEntity::Circle { radius, .. } => *radius > 1e-9,
            SketchEntity::Polygon { radius, sides, .. } => *radius > 1e-9 && (3..=SketchEntity::MAX_SIDES).contains(sides),
            SketchEntity::Ellipse { rx, ry, .. } => *rx > 1e-9 && *ry > 1e-9,
            SketchEntity::Arc { a, mid, b } => shapecraft_doc::circle_through(*a, *mid, *b).is_some(),
            SketchEntity::Spline { points } | SketchEntity::ControlSpline { poles: points } => (2..=1000).contains(&points.len()),
            SketchEntity::Text { text, size, .. } => {
                !text.is_empty() && text.chars().count() <= shapecraft_doc::text::MAX_CHARS && *size > 1e-6
            }
        };
        if !ok {
            return Err(EngineError::BadParams("that size isn't possible".into()));
        }
    }
    let sketch = s.doc.sketch(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let mut numbered = Vec::with_capacity(edits.len());
    for (index, value) in edits {
        if !index.is_finite() || index < 0.0 {
            return Err(EngineError::BadParams("bad element index".into()));
        }
        if index as usize >= sketch.entities.len() {
            return Err(EngineError::BadParams(format!("no element {index}")));
        }
        numbered.push((index as u32, value));
    }
    // A polygon with fewer sides than before: what was tied to a corner or a side it no longer has lets go.
    let fewer: Vec<(u32, u32)> = numbered
        .iter()
        .filter_map(|(k, now)| match (sketch.entities.get(*k as usize), now) {
            (Some(SketchEntity::Polygon { sides: was, .. }), SketchEntity::Polygon { sides, .. }) if sides < was => Some((*k, *sides)),
            _ => None,
        })
        .collect();
    if !fewer.is_empty()
        && let Some(sketch) = s.doc.sketch_mut(id)
    {
        use shapecraft_doc::Element;
        let gone = |el: &Element| match *el {
            Element::Point { entity, index } => fewer.iter().any(|&(k, n)| k == entity && index > n),
            Element::Segment { entity, index } => fewer.iter().any(|&(k, n)| k == entity && index >= n),
            _ => false,
        };
        sketch.constraints.retain(|c| !c.elements().iter().any(gone));
    }
    crate::links::edit(s, p, id, &numbered)?;
    Ok(json!({ "sketch": id.0, "entity": numbered[0].0 }))
}

/// An element edited outright keeps its driving dimension in step (its new length or radius in `entities`).
pub(crate) fn keep_sizes(constraints: &mut [Constraint], entities: &[SketchEntity], edits: &[(u32, SketchEntity)]) {
    use shapecraft_doc::constraints::{angle_rays, ray_angle, segment_of};
    let edited = |entity: u32| edits.iter().any(|(i, _)| *i == entity);
    // A linked line goes back to its edge, so an angle is measured to that.
    let side = |c: &Constraint| if let Constraint::Projected { a, b } = *c { Some((a, b)) } else { None };
    let sides: Vec<(Element, Element)> = constraints.iter().filter_map(side).collect();
    let turned = |el: &Element| edited(el.entity()) && !sides.iter().any(|(a, _)| a == el);
    let line = |el: Element| segment_of(entities, sides.iter().find(|(a, _)| *a == el).map_or(el, |(_, b)| *b));
    for c in constraints {
        match c {
            Constraint::Distance { a, value, along, .. } if edited(a.entity()) => {
                if let Some(SketchEntity::Line { a: p, b: q }) = entities.get(a.entity() as usize) {
                    *value = along.measure(*p, *q);
                }
            }
            Constraint::Radius { a, value, .. } if edited(a.entity()) => match entities.get(a.entity() as usize) {
                Some(SketchEntity::Circle { radius, .. } | SketchEntity::Polygon { radius, .. }) => *value = *radius,
                Some(SketchEntity::Arc { a: p, mid, b: q }) => {
                    if let Some((_, r)) = shapecraft_doc::circle_through(*p, *mid, *q) {
                        *value = r;
                    }
                }
                _ => {}
            },
            Constraint::Angle { a, b, value, .. } if turned(a) || turned(b) => {
                if let (Some(s), Some(t)) = (line(*a), line(*b)) {
                    let (_, d1, d2) = angle_rays(s, t, Some(*value));
                    *value = ray_angle(d1, d2).to_degrees();
                }
            }
            _ => {}
        }
    }
}

/// A whole sketch copied in place (#37): its curves, constraints, construction marks and patterns, on its plane,
/// named like a copied body ("Sketch 01 (1)"), right after it in its folder, and selected.
fn duplicate_sketch(s: &mut Session, p: &Params) -> Result<Value> {
    let from = p.id("sketch")?;
    let mut copy = s.doc.sketch(from).cloned().ok_or_else(|| EngineError::BadParams(format!("no sketch {}", from.0)))?;
    let id = s.doc.alloc_id();
    copy.constraints.retain(|c| !c.on_body());
    copy.id = id;
    copy.name = s.doc.copy_name(&copy.name);
    copy.visible = true;
    let name = copy.name.clone();
    let at = s.doc.sketches.iter().position(|k| k.id == from).map_or(s.doc.sketches.len(), |i| i + 1);
    s.doc.sketches.insert(at, copy);
    for f in &mut s.doc.folders {
        if let Some(i) = f.items.iter().position(|it| *it == from) {
            f.items.insert(i + 1, id);
            break;
        }
    }
    s.selection = vec![Pick::Sketch { sketch: id }];
    Ok(json!({ "sketch": id.0, "name": name }))
}

fn new_sketch(s: &mut Session, p: &Params) -> Result<Value> {
    // "look": false is for the open app (don't turn the camera to the new plane); headless it changes nothing.
    let _ = p.bool_or("look", true);
    // Where it was made, for a step replayed after its face went away (#112; see `Session::record`).
    let at = p.raw("at").and_then(|a| {
        let v = |k: &str| {
            let n = a.get(k)?.as_array()?;
            let f = |i: usize| n.get(i)?.as_f64().filter(|x| x.is_finite());
            Some(glam::DVec3::new(f(0)?, f(1)?, f(2)?))
        };
        let (origin, x, y) = (v("origin")?, v("x")?.try_normalize()?, v("y")?.try_normalize()?);
        (x.dot(y).abs() < 1e-6).then_some(SketchPlane { origin, x, y })
    });
    let (plane, on_body, faced) = match (plane_from(s, p), at) {
        (Ok(Some((plane, on_body))), _) => (plane, on_body, true),
        (Err(_) | Ok(None), Some(at)) => (at, p.opt_id("body").filter(|b| s.doc.body(*b).is_some()), false),
        (Err(e), None) => return Err(e),
        (Ok(None), None) => return Err(EngineError::BadParams("give a plane, a face or an origin and normal".into())),
    };
    let id = s.doc.alloc_id();
    let name = s.doc.next_sketch_name();
    s.doc.sketches.push(Sketch::new(id, name.clone(), plane, on_body));
    // On a face: its outline closes regions with what's drawn (#107).
    if let (Some(body), Ok(face), true) = (on_body, p.f64("face"), faced) {
        let bounds = face_outline(s, id, body, face as u32);
        if let Some(sk) = s.doc.sketch_mut(id) {
            sk.bounds = bounds;
        }
    }
    s.active_sketch = Some(id);
    s.selection.clear();
    // The frame, so a script knows where (u, v) land in the world without probing.
    let v = |d: glam::DVec3| [d.x, d.y, d.z];
    Ok(json!({
        "sketch": id.0, "name": name,
        "origin": v(plane.origin), "x": v(plane.x), "y": v(plane.y), "normal": v(plane.normal()),
    }))
}

/// The plane a command names: an origin plane, a planar face (and its body), a construction plane, or an origin
/// and normal. `None` when none is given.
pub(super) fn plane_from(s: &Session, p: &Params) -> Result<Option<(SketchPlane, Option<ItemId>)>> {
    Ok(Some(if let Some(name) = p.opt_str("plane") {
        let plane = match name.to_ascii_lowercase().as_str() {
            "xy" | "top" => SketchPlane::XY,
            "xz" | "front" => SketchPlane::XZ,
            "yz" | "right" => SketchPlane::YZ,
            other => return Err(EngineError::BadParams(format!("unknown plane '{other}'"))),
        };
        (plane, None)
    } else if p.has("body") {
        let body_id = p.id("body")?;
        let face = p.f64("face")? as u32;
        let body = s.doc.body(body_id).ok_or_else(|| EngineError::BadParams(format!("no body {}", body_id.0)))?;
        let fp = s
            .kernel
            .face_plane(&body.shape, face)?
            .ok_or_else(|| EngineError::NotAvailable("sketching on curved faces isn't supported yet".into()))?;
        let plane = SketchPlane::on_face(fp.origin, fp.normal, s.doc.face_axes)
            .ok_or_else(|| EngineError::BadParams("face has no usable normal".into()))?;
        (plane, Some(body_id))
    } else if p.has("construction") {
        let id = p.id("construction")?;
        let pl = s.doc.plane(id).ok_or_else(|| EngineError::BadParams(format!("no plane {}", id.0)))?;
        (pl.plane, None)
    } else if p.has("origin") {
        let mut plane = SketchPlane::from_normal(p.vec3("origin")?, p.vec3("normal")?)
            .ok_or_else(|| EngineError::BadParams("normal must not be zero".into()))?;
        // x_dir: where the sketch's u axis points (projected into the plane); v follows by the right-hand rule.
        if p.has("x_dir") {
            let n = plane.normal();
            let d = p.vec3("x_dir")?;
            let x =
                (d - n * d.dot(n)).try_normalize().ok_or_else(|| EngineError::BadParams("x_dir must not be along the normal".into()))?;
            plane = SketchPlane { origin: plane.origin, x, y: n.cross(x) };
        }
        (plane, None)
    } else {
        return Ok(None);
    }))
}

fn change_sketch_plane(s: &mut Session, p: &Params) -> Result<Value> {
    let id = p.id("sketch")?;
    let (plane, on_body) =
        plane_from(s, p)?.ok_or_else(|| EngineError::BadParams("give the new plane, face or construction plane".into()))?;
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    sketch.plane = plane;
    sketch.on_body = on_body;
    sketch.constraints.retain(|c| !c.on_body());
    Ok(json!({ "sketch": id.0 }))
}

fn break_curve(s: &mut Session, p: &Params) -> Result<Value> {
    let id = target_sketch(s, p)?;
    let index = p.f64("entity")?;
    let at = p.vec2("at")?;
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let i = (index >= 0.0)
        .then_some(index as usize)
        .filter(|i| *i < sketch.entities.len())
        .ok_or_else(|| EngineError::BadParams("no such curve".into()))?;
    let near_end = |p: DVec2, a: DVec2, b: DVec2| p.distance(a) < 1e-6 || p.distance(b) < 1e-6;
    let halves = match sketch.entities[i].clone() {
        SketchEntity::Line { a, b } => {
            let t = ((at - a).dot(b - a) / (b - a).length_squared().max(1e-18)).clamp(0.0, 1.0);
            let m = a + (b - a) * t;
            if near_end(m, a, b) {
                return Err(EngineError::NotAvailable("pick a point inside the line".into()));
            }
            [SketchEntity::Line { a, b: m }, SketchEntity::Line { a: m, b }]
        }
        SketchEntity::Arc { a, mid, b } => {
            let (c, r) =
                shapecraft_doc::circle_through(a, mid, b).ok_or_else(|| EngineError::NotAvailable("that arc is straight".into()))?;
            let ang = |q: DVec2| (q - c).y.atan2((q - c).x);
            // Walk from a towards b through mid; keep angles increasing in that sense.
            let ccw = (mid - a).perp_dot(b - a) < 0.0;
            let rel = |q: DVec2| {
                let d = ang(q) - ang(a);
                let d = if ccw { d } else { -d };
                d.rem_euclid(std::f64::consts::TAU)
            };
            let (tb, tm) = (rel(b), rel(at));
            if tm <= 1e-6 || tm >= tb - 1e-6 {
                return Err(EngineError::NotAvailable("pick a point inside the arc".into()));
            }
            let at_angle = |t: f64| {
                let base = ang(a) + if ccw { t } else { -t };
                c + DVec2::new(base.cos(), base.sin()) * r
            };
            let m = at_angle(tm);
            [SketchEntity::Arc { a, mid: at_angle(tm / 2.0), b: m }, SketchEntity::Arc { a: m, mid: at_angle((tm + tb) / 2.0), b }]
        }
        SketchEntity::Spline { points } if points.len() >= 2 => {
            // Into the span nearest the point, then split there: the two halves share it.
            let (k, m) = points
                .windows(2)
                .enumerate()
                .map(|(k, w)| {
                    let t = ((at - w[0]).dot(w[1] - w[0]) / (w[1] - w[0]).length_squared().max(1e-18)).clamp(0.0, 1.0);
                    (k, w[0] + (w[1] - w[0]) * t)
                })
                .min_by(|x, y| x.1.distance(at).total_cmp(&y.1.distance(at)))
                .ok_or_else(|| EngineError::NotAvailable("that spline is too short".into()))?;
            let mut first: Vec<DVec2> = points[..=k].to_vec();
            let mut second: Vec<DVec2> = points[k + 1..].to_vec();
            if first.last().is_none_or(|l| l.distance(m) > 1e-9) {
                first.push(m);
            }
            if second.first().is_none_or(|f| f.distance(m) > 1e-9) {
                second.insert(0, m);
            }
            if first.len() < 2 || second.len() < 2 {
                return Err(EngineError::NotAvailable("pick a point inside the spline".into()));
            }
            [SketchEntity::Spline { points: first }, SketchEntity::Spline { points: second }]
        }
        _ => return Err(EngineError::NotAvailable("only lines, arcs and splines can be broken".into())),
    };
    sketch.entities.splice(i..=i, halves);
    s.selection.retain(|pk| !matches!(pk, Pick::SketchEntity { sketch, .. } if *sketch == id));
    Ok(json!({ "sketch": id.0, "entities": [i, i + 1] }))
}

fn exit_sketching(s: &mut Session, _: &Params) -> Result<Value> {
    if let Some(id) = s.active_sketch.take()
        && s.doc.sketch(id).is_some_and(|sk| sk.entities.is_empty())
    {
        s.doc.remove_item(id);
    }
    // Picked curves stay picked outside it, unless the sketch went away with nothing in it.
    s.selection.retain(|p| match *p {
        Pick::SketchEntity { sketch, entity } => s.doc.sketch(sketch).is_some_and(|k| (entity as usize) < k.entities.len()),
        _ => true,
    });
    Ok(Value::Null)
}

/// The sketch elements a constraint command works on: `entities`, else the selected ones in selection order.
fn picked_entities(s: &Session, p: &Params) -> Result<(ItemId, Vec<u32>)> {
    let id = target_sketch(s, p)?;
    let ents: Vec<u32> = if p.has("entities") {
        p.u32s("entities")?
    } else {
        s.selection
            .iter()
            .filter_map(|pk| if let Pick::SketchEntity { sketch, entity } = *pk { (sketch == id).then_some(entity) } else { None })
            .collect()
    };
    let count = s.doc.sketch(id).map_or(0, |k| k.entities.len());
    if ents.is_empty() || ents.iter().any(|&e| e as usize >= count) {
        return Err(EngineError::NotAvailable("select sketch elements first".into()));
    }
    Ok((id, ents))
}

fn disconnect(s: &mut Session, p: &Params) -> Result<Value> {
    use shapecraft_doc::constraints::{Element, holds_at, point_of};

    let id = target_sketch(s, p)?;
    let sk = s.doc.sketch(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let picked: Vec<Element> = s
        .selection
        .iter()
        .filter_map(|pick| match *pick {
            Pick::SketchPoint { sketch, entity, index } if sketch == id => Some(Element::Point { entity, index }),
            Pick::SketchCenter { sketch, .. } if sketch == id => pick.point_element(sk),
            _ => None,
        })
        .collect();
    let curves_picked = s.selection.iter().any(|pick| matches!(pick, Pick::SketchEntity { sketch, .. } if *sketch == id));
    let (curves, points) = if p.has("points") {
        let points: Vec<[u32; 2]> = p.parse("points")?;
        (Vec::new(), points.into_iter().map(|[entity, index]| Element::Point { entity, index }).collect())
    } else if p.has("centers") {
        let centers: Vec<[u32; 4]> = p.parse("centers")?;
        (
            Vec::new(),
            centers
                .into_iter()
                .map(|mut lines| {
                    lines.sort_unstable();
                    Element::Center { lines }
                })
                .collect(),
        )
    } else if !p.has("entities") && !curves_picked && !picked.is_empty() {
        (Vec::new(), picked)
    } else {
        (picked_entities(s, p)?.1, Vec::new())
    };
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let mut held = BTreeSet::new();
    if curves.is_empty() {
        for point in points {
            if point_of(&sketch.entities, point).is_none() {
                return Err(EngineError::BadParams("no such sketch point".into()));
            }
            match point {
                Element::Point { entity, index } => held.extend(holds_at(&sketch.entities, &sketch.constraints, entity, index)),
                // A rectangle's middle: what holds it on another point, the origin or the body.
                _ => held.extend(sketch.constraints.iter().enumerate().filter_map(|(i, c)| match *c {
                    Constraint::Coincident { a, .. } | Constraint::Midpoint { a, .. } if a == point => Some(i),
                    _ => None,
                })),
            }
        }
        if held.is_empty() && !s.replaying {
            return Err(EngineError::NotAvailable("that end isn't held on anything".into()));
        }
    }
    let before = sketch.constraints.len();
    let mut i = 0;
    sketch.constraints.retain(|c| {
        let keep = !held.contains(&i) && c.entities().iter().all(|e| !curves.contains(e));
        i += 1;
        keep
    });
    Ok(json!({ "removed": before - sketch.constraints.len() }))
}

fn constrain(s: &mut Session, p: &Params) -> Result<Value> {
    let id = target_sketch(s, p)?;
    crate::links::line_again(s, p, id)?;
    let was = s.doc.sketch(id).filter(|_| s.replaying).cloned();
    s.adding = None;
    let before = crate::links::start_where_left(s, p, id);
    let added = add_constraint(s, p);
    let added = match before {
        // It may not fit any more from where the curves were left, but from where they are now.
        Some(entities) if added.is_err() => {
            s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?.entities = entities;
            add_constraint(s, p)
        }
        _ => added,
    };
    match was {
        Some(was) => crate::links::settled(s, p, was, added),
        None => added,
    }
}

fn add_constraint(s: &mut Session, p: &Params) -> Result<Value> {
    let kind = p.str("kind")?;
    if kind == "point_distance" {
        return point_distance(s, p);
    }
    if kind == "offset" {
        return set_offset(s, p);
    }
    if kind == "lock" {
        return lock(s, p);
    }
    if kind == "horizontal_vertical" && !p.has("entities") && (p.has("elements") || picked_points(s, p)?.len() == 2) {
        return level_points(s, p);
    }
    if let Some(done) = body_constraint(s, p, kind)? {
        return Ok(done);
    }
    if matches!(kind, "coincident" | "midpoint") && !p.has("entities") && (p.has("elements") || !picked_points(s, p)?.is_empty()) {
        return point_on(s, p, kind);
    }
    let (id, ents, angle) = if kind == "angle" {
        // (The edge is gone at this step: the angle goes with it.)
        let Some(lines) = angle_lines(s, p)? else {
            let _ = p.raw("value");
            return Ok(json!({ "kind": "Angle" }));
        };
        (target_sketch(s, p)?, lines.0.iter().flat_map(|e| e.curves()).collect(), Some(lines))
    } else {
        let (id, ents) = picked_entities(s, p)?;
        (id, ents, None)
    };
    let left = angle.filter(|(_, to_side)| *to_side).and_then(|([side, line], _)| crate::links::angle_left(s, p, id, side, line));
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let c = match kind {
        // Driving dimensions: a line's length (or a side's: "index"), a circle's radius.
        "distance" | "radius" => {
            let value = p.f64("value")?;
            if !(value.is_finite() && value > 1e-9 && value < 1e9) {
                return Err(EngineError::BadParams("a dimension must be a positive number".into()));
            }
            let entity = *ents.first().ok_or_else(|| EngineError::NotAvailable("select an element first".into()))?;
            if kind == "distance" {
                let index = p.f64_or("index", 0.0)?.clamp(0.0, 1e6) as u32;
                // "along": a Distance Type of horizontal or vertical measures across that sketch axis only.
                let along = distance_type(p, "along")?;
                Constraint::Distance { a: shapecraft_doc::constraints::Element::Segment { entity, index }, value, along, spot: None }
            } else {
                // Only round curves have a radius (a line refused here, not left for the solver to choke on).
                let round = sketch.entities.get(entity as usize).and_then(shapecraft_doc::constraints::curve).is_some();
                if !round {
                    return Err(EngineError::NotAvailable("a radius needs a circle or an arc".into()));
                }
                Constraint::Radius { a: shapecraft_doc::constraints::Element::Curve { entity }, value, spot: None }
            }
        }
        // The angle between two lines (degrees): the later-picked line, or the one that isn't a body's side, turns about
        // the corner they share, keeping its length (s15-009), the ends joined to it coming along, before the solver
        // checks the rest.
        "angle" => {
            let value = p.f64("value")?;
            if !(value.is_finite() && value > 1e-6 && value < 180.0 - 1e-6) {
                return Err(EngineError::BadParams("an angle must be between 0° and 180°".into()));
            }
            use shapecraft_doc::constraints::{angle_rays, points, segment_of, share_corner, with_point};
            let Some(([side, line], to_side)) = angle else { return Err(EngineError::NotAvailable("select two lines first".into())) };
            let eb = line.entity();
            let straight = |e: Element| {
                let is_line = matches!(sketch.entities.get(e.entity() as usize), Some(SketchEntity::Line { .. }));
                segment_of(&sketch.entities, e).filter(|_| is_line || e.on_body())
            };
            let (Some((p0, p1)), Some((q0, q1))) = (straight(side), straight(line)) else {
                return Err(EngineError::NotAvailable("pick two straight lines".into()));
            };
            let c = Constraint::Angle { a: side, b: line, value, spot: None };
            s.adding = Some(c.clone());
            // (Typed again, it's the angle that shows that changes.)
            let kept = sketch.constraints.iter().find_map(|c| match *c {
                Constraint::Angle { a, b, value, .. } if [(side, line), (line, side)].contains(&(a, b)) => Some(value),
                _ => None,
            });
            // A replay reads the angle to a body's side off the two as they were left, however far the side has turned since.
            let ([was_side, was_line, (p0, p1)], kept) = match left {
                Some(left) => (left, Some(value)),
                None => ([(p0, p1), (q0, q1), (p0, p1)], kept),
            };
            let (corner, d1, d2) = angle_rays(was_side, was_line, kept);
            if d1.length() < 1e-9 || d2.length() < 1e-9 || p0.distance(p1) < 1e-9 {
                return Err(EngineError::NotAvailable("pick two straight lines".into()));
            }
            // Keep the side the second line is on.
            let turn = if d1.perp_dot(d2) < 0.0 { -value } else { value };
            let along = if (was_side.1 - was_side.0).dot(d1) < 0.0 { p0 - p1 } else { p1 - p0 };
            let dir = DVec2::from_angle(along.to_angle() + turn.to_radians()) * q0.distance(q1);
            let first_near = was_line.0.distance(corner) <= was_line.1.distance(corner);
            let (near, far) = if first_near { (q0, q1) } else { (q1, q0) };
            // It turns about the corner; when the two don't touch, about its one end that is held if the other is a body's
            // side, else about its own middle.
            let held = |index| to_side && crate::links::is_held(sketch, eb, index);
            let (near_held, far_held) = if first_near { (held(0), held(1)) } else { (held(1), held(0)) };
            let (start, end) = if share_corner((p0, p1), (q0, q1)) || (near_held && !far_held) {
                (near, near + dir)
            } else if far_held && !near_held {
                (far - dir, far)
            } else {
                let start = q0.midpoint(q1) - dir / 2.0;
                (start, start + dir)
            };
            let (a, b) = if first_near { (start, end) } else { (end, start) };
            let turned = SketchEntity::Line { a, b };
            let drawn = sketch.entities.clone();
            if let Some(slot) = sketch.entities.get_mut(eb as usize) {
                *slot = turned;
            }
            // The ends joined to the turned line come along with it, so the solver still sees those corners as
            // joined (it works joins out from where the ends are), as after a drag.
            let size = sketch.entities.iter().flat_map(points).fold(1.0f64, |m, p| m.max(p.length()));
            let eps = size * 1e-7;
            let locked = |i: usize| sketch.constraints.iter().any(|c| matches!(c, Constraint::Lock { entity } if *entity as usize == i));
            if to_side && locked(eb as usize) && a.distance(q0).max(b.distance(q1)) > eps {
                return Err(EngineError::NotAvailable("Angle can't be added: it conflicts with the sketch's other constraints".into()));
            }
            'joined: for (i, e) in sketch.entities.iter_mut().enumerate() {
                if i == eb as usize || matches!(e, SketchEntity::Text { .. }) {
                    continue;
                }
                for (k, p) in points(e).into_iter().enumerate() {
                    let to = if p.distance(q0) <= eps {
                        a
                    } else if p.distance(q1) <= eps {
                        b
                    } else {
                        continue;
                    };
                    // A locked element can't come along, and the join can't break: the line goes back as drawn, and
                    // the solver looks for another way to the angle.
                    if p.distance(to) > eps && locked(i) {
                        sketch.entities = drawn;
                        break 'joined;
                    }
                    if let Some(moved) = with_point(e, k, to) {
                        *e = moved;
                    }
                }
            }
            c
        }
        _ => shapecraft_doc::constraints::constraint_for(kind, &sketch.entities, &ents).map_err(|m| EngineError::NotAvailable(m.into()))?,
    };
    // A new value for a dimension that's already there replaces it, and shows where the old one did.
    let c = keep_place(sketch, c);
    // A new angle between the same two lines replaces the old one, a right angle too.
    if let Constraint::Angle { a, b, .. } = c {
        sketch.constraints.retain(|o| !matches!(o, Constraint::Angle { a: x, b: y, .. } | Constraint::Perpendicular { a: x, b: y } if (*x == a && *y == b) || (*x == b && *y == a)));
    }
    if let Constraint::Distance { a, .. } | Constraint::Radius { a, .. } = c {
        sketch.constraints.retain(|o| !matches!(o, Constraint::Distance { a: b, .. } | Constraint::Radius { a: b, .. } if *b == a));
    }
    if sketch.constraints.contains(&c) {
        return Err(EngineError::NotAvailable(format!("already {}", c.label().to_lowercase())));
    }
    let mut all = sketch.constraints.clone();
    all.push(c.clone());
    // The first element picked holds still and the others move to meet it.
    let mut pinned: BTreeSet<u32> = ents.first().copied().into_iter().filter(|_| ents.len() > 1).collect();
    // Symmetry mirrors the second element across the line: the line holds still too.
    if let Constraint::Symmetric { b, axis, .. } = c
        && axis.entity() != b.entity()
    {
        pinned.insert(axis.entity());
    }
    let solved = match c {
        Constraint::Distance { a, .. } => solve_length(&sketch.entities, &all, a),
        Constraint::Radius { a, .. } => {
            solve_size(&sketch.entities, &all, a.entity()).or_else(|| solve_added(&sketch.entities, &all, &pinned))
        }
        _ => solve_added(&sketch.entities, &all, &pinned),
    }
    .ok_or_else(|| EngineError::NotAvailable(format!("{} can't be added: it conflicts with the sketch's other constraints", c.label())))?;
    sketch.entities = solved;
    sketch.constraints = all;
    let index = sketch.constraints.len() - 1;
    if let Some(([side, line], true)) = angle
        && !s.replaying
    {
        crate::links::record_side(s, p, id, line, side);
    }
    Ok(json!({ "constraint": index, "kind": c.label() }))
}

/// The two lines of a new angle, the one that turns last, and whether the first is a body's side: an edge on the sketch's
/// plane or a linked line. `None` when a replay finds the edge gone.
fn angle_lines(s: &mut Session, p: &Params) -> Result<Option<([Element; 2], bool)>> {
    let id = target_sketch(s, p)?;
    let els: Vec<Element> = if s.replaying && p.has("holds") {
        // (The elements it was given are in there.)
        let _ = (p.raw("elements"), p.raw("entities"));
        p.parse("holds")?
    } else if p.has("elements") && !p.has("entities") {
        p.parse("elements")?
    } else {
        let ents = match picked_entities(s, p) {
            Err(_) if !p.has("entities") => Vec::new(),
            found => found?.1,
        };
        let mut els: Vec<Element> = ents.into_iter().map(|entity| Element::Segment { entity, index: 0 }).collect();
        if els.len() < 2 && !p.has("entities") {
            els.extend(s.selection.iter().filter_map(picked_side));
        }
        els
    };
    let sk = s.doc.sketch(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let projected = shapecraft_doc::constraints::projected_lines(&sk.constraints);
    let linked = |e: Element| projected.contains(&e.entity());
    let (side, line, to_side) = match els[..] {
        [a @ Element::Segment { .. }, b @ Element::BodyEdge { .. }] | [b @ Element::BodyEdge { .. }, a @ Element::Segment { .. }] => {
            let kept = sk.constraints.iter().any(|c| matches!(*c, Constraint::Angle { a: x, b: y, .. } if (x, y) == (b, a)));
            let Some(side) = side_of(s, p, id, a, b, kept)? else { return Ok(None) };
            (side, a, true)
        }
        [a @ Element::Segment { .. }, b @ Element::Segment { .. }, ..] if linked(b) => (b, a, true),
        [a @ Element::Segment { .. }, b @ Element::Segment { .. }, ..] => (a, b, linked(a)),
        _ => return Err(EngineError::NotAvailable("select two lines first".into())),
    };
    if linked(line) {
        return Err(EngineError::NotAvailable("pick a line that isn't held on a body's edge".into()));
    }
    Ok(Some(([side, line], to_side)))
}

/// Concentric, Tangent, Equal, Parallel, Perpendicular or Coincident between one picked element of the sketch and one
/// picked body edge on its plane, the edge holding still. `None` when no body edge is picked (nor recorded).
fn body_constraint(s: &mut Session, p: &Params, kind: &str) -> Result<Option<Value>> {
    use shapecraft_doc::EdgeShape;
    use shapecraft_doc::constraints::Element;

    if kind == "coincident" && p.bool_or("on_body", false) {
        return point_on_body(s, p).map(Some);
    }
    if !matches!(kind, "concentric" | "tangent" | "equal" | "parallel" | "perpendicular" | "coincident")
        || p.has("entities")
        || p.has("elements")
    {
        return Ok(None);
    }
    let id = target_sketch(s, p)?;
    let recorded = s.replaying && p.has("holds");
    let (a, b) = if recorded {
        let [a, b]: [Element; 2] = p.parse("holds")?;
        if !b.on_body() {
            return Ok(None);
        }
        let label = match kind {
            "concentric" => "Concentric",
            "tangent" => "Tangent",
            "equal" => "Equal",
            "parallel" => "Parallel",
            "perpendicular" => "Perpendicular",
            _ => "Coincident",
        };
        // The edge is gone at this step: the constraint goes with it.
        let Some(b) = (!s.links_off).then(|| crate::links::now(s, id, b)).flatten() else {
            return Ok(Some(json!({ "kind": label })));
        };
        (a, b)
    } else {
        let edges: Vec<(ItemId, u32)> = s
            .selection
            .iter()
            .filter_map(|pk| match *pk {
                Pick::Edge { body, edge } => Some((body, edge)),
                _ => None,
            })
            .collect();
        if edges.is_empty() {
            return Ok(None);
        }
        let refuse = || EngineError::NotAvailable("pick one sketch element and one body edge on the sketch's plane".into());
        let sk = s.doc.sketch(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
        let own: Vec<Element> = s
            .selection
            .iter()
            .filter_map(|pk| match *pk {
                Pick::SketchEntity { sketch, entity } if sketch == id => match sk.entities.get(entity as usize) {
                    Some(SketchEntity::Line { .. }) => Some(Element::Segment { entity, index: 0 }),
                    Some(SketchEntity::Circle { .. } | SketchEntity::Arc { .. }) => Some(Element::Curve { entity }),
                    _ => None,
                },
                _ => pk.point_element(sk),
            })
            .collect();
        let (&[(body, edge)], &[a]) = (edges.as_slice(), own.as_slice()) else { return Err(refuse()) };
        if s.selection.len() != 2 {
            return Err(refuse());
        }
        let b = crate::links::picked_edge(s, id, body, edge).ok_or_else(refuse)?;
        (a, b)
    };
    let Element::BodyEdge { shape, .. } = b else { return Err(EngineError::NotAvailable("pick a body edge on the sketch's plane".into())) };
    let round = matches!(shape, EdgeShape::Circle(_) | EdgeShape::Arc(_));
    let is_point = matches!(a, Element::Point { .. } | Element::Origin { .. } | Element::Center { .. });
    let (line, curve) = (matches!(a, Element::Segment { .. }), matches!(a, Element::Curve { .. }));
    let c = match kind {
        "concentric" if curve && round => Constraint::Concentric { a, b },
        "equal" if (curve && round) || (line && !round) => Constraint::Equal { a, b },
        "parallel" if line && !round => Constraint::Parallel { a, b },
        "perpendicular" if line && !round => Constraint::Perpendicular { a, b },
        "tangent" if line && round => Constraint::Tangent { a, b, inside: false },
        // The line goes first, as the tangent reads it.
        "tangent" if curve && !round => Constraint::Tangent { a: b, b: a, inside: false },
        "tangent" if curve && round => {
            let sk = s.doc.sketch(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
            let at = |el| shapecraft_doc::constraints::curve_of(&sk.entities, el);
            let ((c1, r1), (c2, r2)) = (
                at(a).ok_or_else(|| EngineError::NotAvailable("pick a circle or an arc".into()))?,
                at(b).ok_or_else(|| EngineError::NotAvailable("pick a round body edge".into()))?,
            );
            // Inside when that is nearer to how they lie now.
            let d = c1.distance(c2);
            Constraint::Tangent { a, b, inside: (d - (r1 - r2).abs()).abs() < (d - (r1 + r2)).abs() }
        }
        "coincident" if is_point => Constraint::Coincident { a, b },
        _ if recorded => return Ok(Some(json!({ "kind": kind }))),
        "concentric" => return Err(EngineError::NotAvailable("pick a circle or an arc and a round body edge".into())),
        "coincident" => return Err(EngineError::NotAvailable("pick a point and a body edge".into())),
        "tangent" => return Err(EngineError::NotAvailable("pick a line and a round body edge, or a curve and a straight one".into())),
        "equal" => return Err(EngineError::NotAvailable("pick a curve and a round body edge, or a line and a straight one".into())),
        _ => return Err(EngineError::NotAvailable("pick a line and a straight body edge".into())),
    };
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    if sketch.constraints.contains(&c) {
        return Err(EngineError::NotAvailable(format!("already {}", c.label().to_lowercase())));
    }
    let mut all = sketch.constraints.clone();
    all.push(c.clone());
    let solved = solve_added(&sketch.entities, &all, &BTreeSet::new()).ok_or_else(|| {
        EngineError::NotAvailable(format!("{} can't be added: it conflicts with the sketch's other constraints", c.label()))
    })?;
    sketch.entities = solved;
    sketch.constraints = all;
    let index = sketch.constraints.len() - 1;
    if !s.replaying {
        crate::links::record_dimension(s, p, a, b);
    }
    Ok(Some(json!({ "constraint": index, "kind": c.label() })))
}

/// Coincident with "on_body": the one sketch point in "elements" held on the body's corner, edge middle, circle center or
/// crossing under it. A replay holds it on that point where it is now, or leaves the link out when it's gone.
fn point_on_body(s: &mut Session, p: &Params) -> Result<Value> {
    use shapecraft_doc::constraints::{locked_at, point_of};

    let id = target_sketch(s, p)?;
    let [a]: [Element; 1] = p.parse("elements")?;
    let no_sketch = || EngineError::BadParams(format!("no sketch {}", id.0));
    let sk = s.doc.sketch(id).ok_or_else(no_sketch)?;
    let at = point_of(&sk.entities, a)
        .filter(|_| matches!(a, Element::Point { .. } | Element::Center { .. }))
        .ok_or_else(|| EngineError::BadParams("'elements' must be one point of the sketch".into()))?;
    let link =
        if s.replaying && p.has("holds") {
            let [_, b]: [Element; 2] = p.parse("holds")?;
            // The body's point is gone at this step: the link goes with it.
            let Some(b) = (!s.links_off).then(|| crate::links::now(s, id, b)).flatten() else {
                return Ok(json!({ "kind": "Coincident" }));
            };
            match b {
                Element::BodyEdge { .. } => Constraint::Midpoint { a, b },
                _ => Constraint::Coincident { a, b },
            }
        } else {
            let none = || EngineError::NotAvailable("no body point there".into());
            let held =
                match a {
                    // (A circle's or an arc's center is held too when the curve is concentric with a body's rim.)
                    Element::Point { entity, index } => {
                        let center = matches!(
                            (sk.entities.get(entity as usize), index),
                            (Some(SketchEntity::Circle { .. }), 0) | (Some(SketchEntity::Arc { .. }), 2)
                        );
                        crate::links::is_held(sk, entity, index)
                    || (center
                        && sk.constraints.iter().any(
                            |c| matches!(*c, Constraint::Concentric { a: Element::Curve { entity: e }, b } if e == entity && b.on_body()),
                        ))
                    }
                    _ => sk.constraints.iter().any(
                        |c| matches!(*c, Constraint::Coincident { a: x, b } | Constraint::Midpoint { a: x, b } if x == a && b.is_fixed()),
                    ) || locked_at(&sk.entities, &sk.constraints, a).is_some(),
                };
            if held {
                return Err(none());
            }
            // (Only sliding along an edge isn't a point.)
            let (link, _) = crate::links::link_at(s, id, a, at)
                .filter(|(c, _)| !matches!(c, Constraint::Coincident { b: Element::BodyEdge { .. }, .. }))
                .ok_or_else(none)?;
            link
        };
    let (Constraint::Coincident { b, .. } | Constraint::Midpoint { b, .. }) = link else {
        return Err(EngineError::NotAvailable("no body point there".into()));
    };
    let sketch = s.doc.sketch_mut(id).ok_or_else(no_sketch)?;
    let mut all = sketch.constraints.clone();
    // A point drawn onto the origin was held there; the body's point there holds it instead. This is for a circle's
    // center: its `joint` is empty, so `is_held` doesn't see it held on the origin.
    all.retain(|c| !matches!(c, Constraint::Coincident { a: held, b: Element::Origin { .. } } if *held == a));
    all.push(link.clone());
    let solved = solve_added(&sketch.entities, &all, &BTreeSet::new()).ok_or_else(|| {
        EngineError::NotAvailable(format!("{} can't be added: it conflicts with the sketch's other constraints", link.label()))
    })?;
    sketch.entities = solved;
    sketch.constraints = all;
    let index = sketch.constraints.len() - 1;
    if !s.replaying {
        crate::links::record_dimension(s, p, a, b);
    }
    Ok(json!({ "constraint": index, "kind": link.label() }))
}

/// Solves a sketch for the constraint just added (the last one), with `pinned` holding still. Curves that points are
/// held on hold still too, unless they were picked for it; each gives way when there's no solution otherwise.
fn solve_added(entities: &[SketchEntity], all: &[Constraint], pinned: &BTreeSet<u32>) -> Option<Vec<SketchEntity>> {
    use shapecraft_doc::constraints::{hosts, solve};
    let mut hosts = hosts(all);
    if let Some(added) = all.last() {
        hosts.retain(|e| !added.entities().contains(e));
    }
    let with_hosts =
        || if hosts.is_empty() { None } else { solve(entities, all, &(pinned | &hosts)).or_else(|| solve(entities, all, &hosts)) };
    with_hosts().or_else(|| solve(entities, all, pinned)).or_else(|| solve(entities, all, &BTreeSet::new()))
}

/// Solves a sketch for a new size on a circle that points are held on: its center stays and they follow.
fn solve_size(entities: &[SketchEntity], all: &[Constraint], circle: u32) -> Option<Vec<SketchEntity>> {
    use shapecraft_doc::Element as El;
    use shapecraft_doc::constraints::{hosts, solve};
    let mut hosts = hosts(all);
    let SketchEntity::Circle { center, .. } = entities.get(circle as usize)? else { return None };
    if !hosts.remove(&circle) {
        return None;
    }
    let mut held = all.to_vec();
    held.push(Constraint::Coincident { a: El::Point { entity: circle, index: 0 }, b: El::origin_at(*center)? });
    solve(entities, &held, &hosts)
}

/// Solves a sketch for a new length on `edge`, holding still what matters for as long as there's a solution.
fn solve_length(entities: &[SketchEntity], all: &[Constraint], edge: shapecraft_doc::Element) -> Option<Vec<SketchEntity>> {
    use shapecraft_doc::Element as El;
    use shapecraft_doc::constraints::{hosts, points, solve};
    let hosts = hosts(all);
    // A length typed while drawing fits already: nothing moves.
    let as_drawn = || solve(entities, all, &(0..entities.len() as u32).collect());
    // The edge's start stays where it is, as if it were held there.
    let from_start = || {
        let El::Segment { entity, index } = edge else { return None };
        let e = entities.get(entity as usize).filter(|e| matches!(e, SketchEntity::Line { .. } | SketchEntity::Rectangle { .. }))?;
        let b = El::origin_at(*points(e).get(index as usize)?)?;
        let mut held = all.to_vec();
        held.push(Constraint::Coincident { a: El::Point { entity, index }, b });
        solve(entities, &held, &hosts)
    };
    // A circle with no size of its own gives way only when nothing else fits.
    let sized = || {
        let has_size = |e: &u32| all.iter().any(|c| matches!(c, Constraint::Radius { a, .. } if a.entity() == *e));
        solve(entities, all, &hosts.iter().copied().filter(has_size).collect())
    };
    as_drawn().or_else(from_start).or_else(|| solve(entities, all, &hosts)).or_else(sized)
}

/// The picked points of the target sketch, in selection order.
fn picked_points(s: &Session, p: &Params) -> Result<Vec<shapecraft_doc::constraints::Element>> {
    let id = target_sketch(s, p)?;
    let Some(sk) = s.doc.sketch(id) else { return Ok(Vec::new()) };
    Ok(s.selection.iter().filter_map(|pk| pk.point_element(sk)).collect())
}

/// The curves that hold while the others move: `hold`'s, less any of `moving`'s.
fn pinned_curves(
    hold: &[shapecraft_doc::constraints::Element],
    moving: &[shapecraft_doc::constraints::Element],
) -> std::collections::BTreeSet<u32> {
    let moves: std::collections::BTreeSet<u32> = moving.iter().flat_map(|e| e.curves()).collect();
    hold.iter().flat_map(|e| e.curves()).filter(|e| !moves.contains(e)).collect()
}

/// A rectangle's middle and a corner or side of that same rectangle: tying them would flatten it.
fn shares_rectangle(a: &shapecraft_doc::constraints::Element, b: &shapecraft_doc::constraints::Element) -> bool {
    use shapecraft_doc::constraints::Element;
    (matches!(a, Element::Center { .. }) || matches!(b, Element::Center { .. })) && a.curves().iter().any(|e| b.curves().contains(e))
}

/// Whether an element is a point that lies somewhere in the sketch (a key point, the origin, a rectangle's middle).
fn is_point_of(es: &[SketchEntity], e: &shapecraft_doc::constraints::Element) -> bool {
    use shapecraft_doc::constraints::Element;
    matches!(e, Element::Point { .. } | Element::Origin { .. } | Element::Center { .. })
        && shapecraft_doc::constraints::point_of(es, *e).is_some()
}

/// Horizontal/Vertical on two points: they line up across the sketch, level when they're more side by side
/// than one above the other, else one above the other. The first holds still. Points come from `elements` or the
/// picked points.
fn level_points(s: &mut Session, p: &Params) -> Result<Value> {
    use shapecraft_doc::constraints::Element;
    let id = target_sketch(s, p)?;
    let els: Vec<Element> = if p.has("elements") { p.parse("elements")? } else { picked_points(s, p)? };
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let at = |e: &Element| is_point_of(&sketch.entities, e).then(|| shapecraft_doc::constraints::point_of(&sketch.entities, *e)).flatten();
    let (a, b) = match els[..] {
        [a, b] if a != b => (a, b),
        _ => return Err(EngineError::NotAvailable("pick two points".into())),
    };
    if shares_rectangle(&a, &b) {
        return Err(EngineError::NotAvailable("pick a point of another element".into()));
    }
    let (Some(pa), Some(pb)) = (at(&a), at(&b)) else { return Err(EngineError::NotAvailable("pick two points".into())) };
    let d = pb - pa;
    let c = if d.x.abs() >= d.y.abs() { Constraint::HorizontalPoints { a, b } } else { Constraint::VerticalPoints { a, b } };
    if sketch.constraints.contains(&c) {
        return Err(EngineError::NotAvailable(format!("already {}", c.label().to_lowercase())));
    }
    let mut all = sketch.constraints.clone();
    all.push(c.clone());
    let pinned = pinned_curves(&[a], &[b]);
    let solved = solve_added(&sketch.entities, &all, &pinned).ok_or_else(|| {
        EngineError::NotAvailable(format!("{} can't be added: it conflicts with the sketch's other constraints", c.label()))
    })?;
    sketch.entities = solved;
    sketch.constraints = all;
    Ok(json!({ "constraint": sketch.constraints.len() - 1, "kind": c.label() }))
}

/// Coincident or Midpoint with picked points: two points meet, or a point lands on a line (its line), a circle or an
/// arc, or at a line's middle. Elements come from `elements` or the selection (picked points first, then a picked
/// line or curve). The first point holds still when two points meet.
fn point_on(s: &mut Session, p: &Params, kind: &str) -> Result<Value> {
    use shapecraft_doc::constraints::{Element, points};
    let id = target_sketch(s, p)?;
    let els: Vec<Element> = if p.has("elements") {
        p.parse("elements")?
    } else {
        let sk = s.doc.sketch(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
        let mut v = picked_points(s, p)?;
        for pk in &s.selection {
            if let Pick::SketchEntity { sketch, entity } = *pk
                && sketch == id
            {
                match sk.entities.get(entity as usize) {
                    Some(SketchEntity::Line { .. }) => v.push(Element::Segment { entity, index: 0 }),
                    Some(SketchEntity::Circle { .. } | SketchEntity::Arc { .. }) => v.push(Element::Curve { entity }),
                    _ => return Err(EngineError::NotAvailable("pick points, a line or a curve".into())),
                }
            }
        }
        v
    };
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let ok = |e: &Element| match *e {
        Element::Point { entity, index } => sketch.entities.get(entity as usize).is_some_and(|x| (index as usize) < points(x).len()),
        Element::Segment { entity, .. } => matches!(sketch.entities.get(entity as usize), Some(SketchEntity::Line { .. })),
        Element::Curve { entity } => {
            matches!(sketch.entities.get(entity as usize), Some(SketchEntity::Circle { .. } | SketchEntity::Arc { .. }))
        }
        Element::Origin { .. } => true,
        Element::Center { .. } => shapecraft_doc::constraints::point_of(&sketch.entities, *e).is_some(),
        // A body's edge is only ever linked by drawing onto it, never named by a caller.
        Element::BodyEdge { .. } | Element::BodyCorner { .. } | Element::BodyPoint { .. } | Element::BodyFace { .. } => false,
    };
    let is_point = |e: &Element| matches!(e, Element::Point { .. } | Element::Origin { .. } | Element::Center { .. });
    let (a, b) = match els[..] {
        // The origin holds: it goes second, as a point drawn onto it is kept (`add_entity`).
        [o @ Element::Origin { .. }, b] if b != o && ok(&b) && is_point(&b) => (b, o),
        [a, b] if a != b && ok(&a) && ok(&b) && is_point(&a) => (a, b),
        [a, b] if a != b && ok(&a) && ok(&b) && is_point(&b) => (b, a),
        _ => return Err(EngineError::NotAvailable("pick two points, or a point and a line or curve".into())),
    };
    let c = match kind {
        "midpoint" if matches!(b, Element::Segment { .. }) => Constraint::Midpoint { a, b },
        "midpoint" => return Err(EngineError::NotAvailable("pick a point and a line".into())),
        _ => Constraint::Coincident { a, b },
    };
    if (!is_point(&b) && a.entity() == b.entity()) || shares_rectangle(&a, &b) {
        return Err(EngineError::NotAvailable("pick a point of another element".into()));
    }
    if sketch.constraints.contains(&c) {
        return Err(EngineError::NotAvailable(format!("already {}", c.label().to_lowercase())));
    }
    let mut all = sketch.constraints.clone();
    all.push(c.clone());
    // The line or curve (or the first point) holds; the picked point moves onto it. The origin never moves.
    let pinned = match b {
        Element::Origin { .. } => Default::default(),
        _ if is_point(&b) => pinned_curves(&[a], &[b]),
        _ => pinned_curves(&[b], &[a]),
    };
    let solved = solve_added(&sketch.entities, &all, &pinned).ok_or_else(|| {
        EngineError::NotAvailable(format!("{} can't be added: it conflicts with the sketch's other constraints", c.label()))
    })?;
    sketch.entities = solved;
    sketch.constraints = all;
    Ok(json!({ "constraint": sketch.constraints.len() - 1, "kind": c.label() }))
}

/// A picked body edge as an element. [`side_of`] reads its shape.
fn picked_side(pick: &Pick) -> Option<Element> {
    let Pick::Edge { body, edge } = *pick else { return None };
    Some(Element::BodyEdge { body, edge, shape: shapecraft_doc::EdgeShape::Line([0; 4]) })
}

/// What a constraint from `a` to the body edge `b` runs to: the edge as it is now, or for one off the sketch's plane its
/// linked line. `kept` when the sketch has the constraint already. `None` when a replay finds the edge gone.
fn side_of(s: &mut Session, p: &Params, id: ItemId, a: Element, b: Element, kept: bool) -> Result<Option<Element>> {
    use shapecraft_doc::EdgeShape;
    let refuse = || EngineError::NotAvailable("pick a straight body edge".into());
    let Element::BodyEdge { body, edge, .. } = b else { return Err(refuse()) };
    let recorded = s.replaying && p.has("holds");
    if if recorded { p.has("line") } else { !kept && crate::links::off_plane(s, id, body, edge) } {
        let entity = crate::links::linked_line(s, p, id, body, edge, Some(a))?;
        return Ok(Some(Element::Segment { entity, index: 0 }));
    }
    let now = if recorded {
        (!s.links_off).then(|| crate::links::now(s, id, b)).flatten()
    } else if kept {
        Some(b)
    } else {
        crate::links::dimension_edge(s, id, body, edge)
    };
    match now {
        Some(Element::BodyEdge { shape: EdgeShape::Line(_), .. }) => Ok(now),
        _ if recorded => Ok(None),
        _ => Err(refuse()),
    }
}

/// A driving distance from a point: to another point (aligned) or square to a straight line; or
/// between two parallel lines, kept parallel from then on. One of the two can be a body's edge that shows as a line on the
/// sketch's plane: one off the plane comes in as a linked line. The elements come from `elements` or the selection (picked
/// points, then picked lines); the second one moves to meet the value, the first holds still.
fn point_distance(s: &mut Session, p: &Params) -> Result<Value> {
    use shapecraft_doc::constraints::{Element, keeps_gap, line_gap, projected_lines, segment_of, solve};
    let id = target_sketch(s, p)?;
    let value = p.f64("value")?;
    if !(value.is_finite() && value > 1e-9 && value < 1e9) {
        return Err(EngineError::BadParams("a dimension must be a positive number".into()));
    }
    let recorded = s.replaying && p.has("holds");
    let els: Vec<Element> = if recorded {
        // (The elements it was given are in there.)
        let _ = p.raw("elements");
        p.parse("holds")?
    } else if p.has("elements") {
        p.parse("elements")?
    } else {
        let pts = picked_points(s, p)?.into_iter();
        let lines = s.selection.iter().filter_map(|pk| match *pk {
            Pick::SketchEntity { sketch, entity } if sketch == id => Some(Element::Segment { entity, index: 0 }),
            _ => picked_side(pk),
        });
        pts.chain(lines).collect()
    };
    let is_point = |e: &Element| matches!(e, Element::Point { .. } | Element::Origin { .. } | Element::Center { .. });
    // The distance runs to a side, or to its linked line, which holds still.
    let (els, side) = match els[..] {
        [a, b @ Element::BodyEdge { .. }] | [b @ Element::BodyEdge { .. }, a] if is_point(&a) || matches!(a, Element::Segment { .. }) => {
            let same = |c: &Constraint| matches!(*c, Constraint::PointDistance { a: x, b: y, .. } if (x, y) == (a, b));
            let kept = s.doc.sketch(id).is_some_and(|sk| sk.constraints.iter().any(same));
            let Some(side) = side_of(s, p, id, a, b, kept)? else { return Ok(json!({ "kind": "Distance" })) };
            (if is_point(&a) || side.on_body() { vec![a, side] } else { vec![side, a] }, Some((a, side)))
        }
        _ => (els, None),
    };
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let ok_point = |e: &Element| is_point_of(&sketch.entities, e);
    let ok_line = |e: &Element| matches!(*e, Element::Segment { entity, index } if index == 0 && matches!(sketch.entities.get(entity as usize), Some(SketchEntity::Line { .. })));
    let same = |o: &Constraint, a, b| matches!(*o, Constraint::PointDistance { a: x, b: y, .. } if (x, y) == (a, b) || (x, y) == (b, a));
    let is_kept = |a, b| sketch.constraints.iter().any(|o| same(o, a, b));
    let (a, b) = match els[..] {
        [a, b]
            if side.is_some()
                && b.on_body()
                && (ok_point(&a) || (ok_line(&a) && (recorded || line_gap(&sketch.entities, a, b).is_some() || is_kept(a, b)))) =>
        {
            (a, b)
        }
        [a, b] if ok_point(&a) && (ok_point(&b) || ok_line(&b)) && a != b => (a, b),
        // A distance kept between two lines can be typed again even if they have turned: it makes them parallel.
        [a, b] if ok_line(&a) && ok_line(&b) && a != b && (line_gap(&sketch.entities, a, b).is_some() || is_kept(a, b)) => (a, b),
        _ => return Err(EngineError::NotAvailable("pick two points, a point and a line, or two parallel lines".into())),
    };
    let between_sketch_lines = ok_line(&a) && ok_line(&b);
    let c = keep_place(sketch, Constraint::PointDistance { a, b, value, spot: None });
    s.adding = Some(c.clone());
    sketch.constraints.retain(|o| !same(o, a, b));
    let mut all = sketch.constraints.clone();
    if between_sketch_lines {
        // One from an end of either line says the same.
        all.retain(|o| !keeps_gap(&sketch.entities, o, a, b));
        if !all.iter().any(|o| matches!(*o, Constraint::Parallel { a: x, b: y } if (x, y) == (a, b) || (x, y) == (b, a))) {
            all.push(Constraint::Parallel { a, b });
        }
    }
    all.push(c);
    // A linked line holds still, whichever of the two it is.
    let mut on_side = projected_lines(&all);
    on_side.extend(side.into_iter().flat_map(|(_, side)| side.curves()));
    on_side.retain(|line| [a, b].iter().any(|e| e.curves().contains(line)));
    let to_side = b.on_body() || !on_side.is_empty();
    let pinned = if to_side { on_side } else { pinned_curves(&[a], &[b]) };
    // An arc goes to a side as it is, for as long as nothing else holds it.
    let whole_arc = || {
        let moved = crate::links::arc_moved(sketch, a, segment_of(&sketch.entities, b)?, value)?;
        solve(&moved, &all, &pinned.iter().copied().chain(a.curves()).collect())
    };
    let solved = to_side
        .then(whole_arc)
        .flatten()
        .or_else(|| solve_added(&sketch.entities, &all, &pinned))
        .ok_or_else(|| EngineError::NotAvailable("Distance can't be added: it conflicts with the sketch's other constraints".into()))?;
    sketch.entities = solved;
    sketch.constraints = all;
    let index = sketch.constraints.len() - 1;
    if let Some((a, side)) = side
        && !s.replaying
    {
        crate::links::record_side(s, p, id, a, side);
    }
    Ok(json!({ "constraint": index, "kind": "Distance" }))
}

/// The Distance Type given as `key`, straight between the ends when there is none.
fn distance_type(p: &Params, key: &str) -> Result<Along> {
    match p.opt_str(key) {
        None | Some("absolute") => Ok(Along::Absolute),
        Some("horizontal") => Ok(Along::Horizontal),
        Some("vertical") => Ok(Along::Vertical),
        Some(other) => Err(EngineError::BadParams(format!("no distance type '{other}'"))),
    }
}

/// Puts `c`'s value where `from`, the same dimension, has it.
fn take_place(c: &mut Constraint, from: &Constraint) {
    match (c, from) {
        (Constraint::Distance { spot, .. }, Constraint::Distance { spot: to, .. })
        | (Constraint::PointDistance { spot, .. }, Constraint::PointDistance { spot: to, .. }) => *spot = *to,
        (Constraint::Radius { spot, .. }, Constraint::Radius { spot: to, .. }) => *spot = *to,
        (Constraint::Angle { spot, .. }, Constraint::Angle { spot: to, .. }) => *spot = *to,
        _ => {}
    }
}

/// `c` with its value where the dimension it replaces had it, also when that one had its elements the other way round.
fn keep_place(sketch: &Sketch, mut c: Constraint) -> Constraint {
    if let Some(old) = sketch.constraints.iter().find(|o| o.same_dimension(&c)) {
        take_place(&mut c, old);
        return c;
    }
    // An angle between the same lines the other way round keeps its place, counted from the other side.
    if let Constraint::Angle { a, b, spot, .. } = &mut c
        && let Some(Constraint::Angle { spot: Some(old), .. }) =
            sketch.constraints.iter().find(|o| matches!(o, Constraint::Angle { a: x, b: y, .. } if (*a, *b) == (*y, *x)))
    {
        *spot = Some(shapecraft_doc::constraints::AngleSpot { out: old.out, along: 1.0 - old.along });
        return c;
    }
    let turned = |o: &&Constraint| matches!((&c, *o), (Constraint::PointDistance { a, b, .. }, Constraint::PointDistance { a: x, b: y, .. }) if (a, b) == (y, x));
    let label = sketch.constraints.iter().find(turned).and_then(|o| o.placed(&sketch.entities)).map(|at| at.label);
    label.and_then(|p| c.placed_at(&sketch.entities, p)).unwrap_or(c)
}

/// What Lock and Unlock work on: the curves in `entities` (else the selected ones) and the points in `elements` (only
/// those given). Either list may be empty, not both.
fn lock_targets(s: &Session, p: &Params) -> Result<(ItemId, Vec<u32>, Vec<Element>)> {
    let id = target_sketch(s, p)?;
    let sk = s.doc.sketch(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let ents: Vec<u32> = if p.has("entities") {
        p.u32s("entities")?
    } else {
        s.selection
            .iter()
            .filter_map(|pk| if let Pick::SketchEntity { sketch, entity } = *pk { (sketch == id).then_some(entity) } else { None })
            .collect()
    };
    if ents.iter().any(|&e| e as usize >= sk.entities.len()) {
        return Err(EngineError::BadParams("no such sketch element".into()));
    }
    // Points are only locked when given: the selection supplies curves.
    let elements: Vec<Element> = if p.has("elements") { p.parse("elements")? } else { Vec::new() };
    if ents.is_empty() && elements.is_empty() {
        return Err(EngineError::NotAvailable("select sketch elements first".into()));
    }
    Ok((id, ents, elements))
}

/// Holds the curves and points where they are: a `Lock` for each curve, a `LockPoint` for each point not held yet.
fn lock(s: &mut Session, p: &Params) -> Result<Value> {
    use shapecraft_doc::constraints::{lock_point, locked_at};
    let (id, ents, elements) = lock_targets(s, p)?;
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let before = sketch.constraints.len();
    for e in ents {
        let c = Constraint::Lock { entity: e };
        if !sketch.constraints.contains(&c) {
            sketch.constraints.push(c);
        }
    }
    for el in elements {
        let c = lock_point(&sketch.entities, el).ok_or_else(|| EngineError::BadParams("only points can be locked there".into()))?;
        if locked_at(&sketch.entities, &sketch.constraints, el).is_none() {
            sketch.constraints.push(c);
        }
    }
    if sketch.constraints.len() == before {
        return Err(EngineError::NotAvailable("already locked".into()));
    }
    Ok(json!({ "constraint": sketch.constraints.len() - 1, "kind": "Lock" }))
}

/// Frees the curves and points that [`lock`] held.
fn unlock(s: &mut Session, p: &Params) -> Result<Value> {
    use shapecraft_doc::constraints::locked_at;
    let (id, ents, elements) = lock_targets(s, p)?;
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let before = sketch.constraints.len();
    sketch.constraints.retain(|c| !matches!(c, Constraint::Lock { entity } if ents.contains(entity)));
    for el in elements {
        while let Some(at) = locked_at(&sketch.entities, &sketch.constraints, el) {
            sketch.constraints.remove(at);
        }
    }
    if sketch.constraints.len() == before {
        return Err(EngineError::NotAvailable("not locked".into()));
    }
    Ok(json!({"constraints": sketch.constraints.len()}))
}

/// Removes a dimension by kind and ordered elements, or a constraint by its list index.
fn delete_constraint(s: &mut Session, p: &Params) -> Result<Value> {
    let id = target_sketch(s, p)?;
    let dimension = if p.raw("kind").is_some() {
        let kind = p.str("kind")?;
        if p.raw("sketch").is_some() {
            p.id("sketch")?;
        }
        if s.active_sketch != Some(id) {
            return Err(EngineError::BadParams("only the open sketch's dimensions can be deleted".into()));
        }
        if kind == "distance" && p.raw("type").is_some() {
            p.str("type")?;
        }
        let elements: Vec<Element> = p.parse("elements")?;
        if let ("offset", &[source, copy]) = (kind, &elements[..]) {
            return delete_offset(s, id, source, copy);
        }
        Some(match (kind, &elements[..]) {
            ("distance", &[a]) => Constraint::Distance { a, value: 0.0, along: distance_type(p, "type")?, spot: None },
            ("point_distance", &[a, b]) => Constraint::PointDistance { a, b, value: 0.0, spot: None },
            ("radius", &[a]) => Constraint::Radius { a, value: 0.0, spot: None },
            ("angle", &[a, b]) => Constraint::Angle { a, b, value: 0.0, spot: None },
            _ => return Err(EngineError::BadParams("those aren't a dimension's kind and elements".into())),
        })
    } else {
        None
    };
    let no_sketch = || EngineError::BadParams(format!("no sketch {}", id.0));
    if s.replaying {
        let was = p.raw("was").and_then(|was| serde_json::from_value(was.clone()).ok());
        if let Some(gone) = dimension.as_ref().or(was.as_ref()) {
            crate::links::settle(s, id, gone);
        }
    }
    let on_edge = dimension.as_ref().is_some_and(Constraint::on_body);
    let index = if s.replaying && on_edge && (p.has("holds") || p.has("was")) {
        // Found by its edge, wherever that is now.
        crate::links::to_delete(s, p, id, -1.0)?
    } else if let Some(dimension) = dimension {
        match s.doc.sketch(id).ok_or_else(no_sketch)?.constraints.iter().position(|c| c.same_dimension(&dimension)) {
            Some(index) if on_edge => crate::links::to_delete(s, p, id, index as f64)?,
            Some(index) => Some(index),
            None if s.replaying => return Ok(json!({})),
            None => return Err(EngineError::BadParams("there's no such dimension".into())),
        }
    } else {
        // By its place in the list; a link to a body is found again by its end on a rebuild.
        let index = p.f64("index")?;
        crate::links::to_delete(s, p, id, index)?
    };
    let Some(index) = index else {
        return Ok(json!({"constraints": s.doc.sketch(id).ok_or_else(no_sketch)?.constraints.len()}));
    };
    let sketch = s.doc.sketch_mut(id).ok_or_else(no_sketch)?;
    sketch.constraints.remove(index);
    Ok(json!({"constraints": sketch.constraints.len()}))
}

/// Removes the offset that holds `copy` to `source`, whichever of its pairs they are. The copy stays where it is, its
/// curves' touching ends joined to each other (the offset was what held them).
fn delete_offset(s: &mut Session, id: ItemId, source: Element, copy: Element) -> Result<Value> {
    use shapecraft_doc::constraints::points;
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    match sketch.constraints.iter().position(|c| holds_pair(c, source, copy)) {
        Some(index) => {
            let removed = sketch.constraints.remove(index);
            let Constraint::Offset { pairs, .. } = removed else { return Ok(json!({"constraints": sketch.constraints.len()})) };
            let size = sketch.entities.iter().flat_map(points).fold(1.0f64, |m, p| m.max(p.length()));
            let copies: BTreeSet<u32> = pairs.iter().map(|p| p.copy.entity()).collect();
            // A line's or an arc's two ends.
            let ends: Vec<(Element, DVec2)> = copies
                .iter()
                .filter_map(|&e| Some((e, sketch.entities.get(e as usize)?)))
                .filter(|(_, c)| matches!(c, SketchEntity::Line { .. } | SketchEntity::Arc { .. }))
                .flat_map(|(entity, c)| points(c).into_iter().take(2).zip(0..).map(move |(p, index)| (Element::Point { entity, index }, p)))
                .collect();
            for (k, &(a, p)) in ends.iter().enumerate() {
                for &(b, q) in &ends[k + 1..] {
                    let joined =
                        |c: &Constraint| matches!(*c, Constraint::Coincident { a: x, b: y } if (x, y) == (a, b) || (x, y) == (b, a));
                    if a.entity() != b.entity() && p.distance(q) < size * 1e-6 && !sketch.constraints.iter().any(joined) {
                        sketch.constraints.push(Constraint::Coincident { a, b });
                    }
                }
            }
            Ok(json!({"constraints": sketch.constraints.len()}))
        }
        None if s.replaying => Ok(json!({})),
        None => Err(EngineError::BadParams("there's no such dimension".into())),
    }
}

/// Whether `c` is an offset with `copy` held to `source` in one of its pairs.
fn holds_pair(c: &Constraint, source: Element, copy: Element) -> bool {
    matches!(c, Constraint::Offset { pairs, .. } if pairs.iter().any(|p| (p.source, p.copy) == (source, copy)))
}

/// Puts a kept dimension's value somewhere else, identified by kind and ordered elements (an offset by one of its pairs).
fn place_dimension(s: &mut Session, p: &Params) -> Result<Value> {
    let bad = |m: &str| EngineError::BadParams(m.into());
    let number = |key: &str| p.f64(key).and_then(|v| if v.abs() <= 1e9 { Ok(v) } else { Err(bad("that's too far away")) });
    let id = target_sketch(s, p)?;
    let els: Vec<Element> = p.parse("elements")?;
    let on_line = || Ok::<_, EngineError>(Some(LineSpot { along: number("along")?, out: number("out")? }));
    let moved = match (p.str("kind")?, &els[..]) {
        ("distance", &[a]) => Constraint::Distance { a, value: 0.0, along: distance_type(p, "type")?, spot: on_line()? },
        ("point_distance", &[a, b]) => Constraint::PointDistance { a, b, value: 0.0, spot: on_line()? },
        ("radius", &[a]) => {
            Constraint::Radius { a, value: 0.0, spot: Some(RoundSpot { angle: number("angle")?.to_radians(), along: number("along")? }) }
        }
        ("angle", &[a, b]) => {
            Constraint::Angle { a, b, value: 0.0, spot: Some(shapecraft_doc::AngleSpot { out: number("out")?, along: number("along")? }) }
        }
        ("offset", &[source, copy]) => return place_offset(s, id, (source, copy), number("t")?, number("out")?),
        ("distance" | "point_distance" | "radius" | "angle" | "offset", _) => return Err(bad("those aren't a dimension's elements")),
        _ => return Err(bad("only a length, a distance, a radius, an angle or an offset can be moved")),
    };
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    // (A line without a length has nowhere to go, nor a diameter's value past the center.)
    let movable = moved.placed(&sketch.entities).is_some() || moved.placed_arc(&sketch.entities).is_some();
    if !movable && !s.replaying && sketch.constraints.iter().any(|c| c.same_dimension(&moved)) {
        return Err(bad("its value can't go there"));
    }
    match sketch.constraints.iter_mut().enumerate().find(|(_, c)| movable && c.same_dimension(&moved)) {
        Some((index, c)) => {
            take_place(c, &moved);
            Ok(json!({ "constraint": index }))
        }
        // An earlier step edited since may have taken it away: a label is no reason to fail the sketch.
        None if s.replaying => Ok(json!({})),
        None => Err(bad("there's no such dimension to move")),
    }
}

/// Puts an offset's value at `t` on the source of the pair it shows, `out` along its line (see `OffsetSpot`).
fn place_offset(s: &mut Session, id: ItemId, (source, copy): (Element, Element), t: f64, out: f64) -> Result<Value> {
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let found = sketch.constraints.iter().position(|c| holds_pair(c, source, copy));
    let (Some(index), Some(Constraint::Offset { pairs, value, .. })) = (found, found.and_then(|i| sketch.constraints.get(i))) else {
        return if s.replaying { Ok(json!({})) } else { Err(EngineError::BadParams("there's no such dimension to move".into())) };
    };
    let pair = pairs.iter().position(|p| (p.source, p.copy) == (source, copy)).unwrap_or_default() as u32;
    let at = shapecraft_doc::OffsetSpot { pair, t: Some(t), out: Some(out) };
    let moved = Constraint::Offset { pairs: pairs.clone(), value: *value, at };
    if moved.placed(&sketch.entities).is_none() {
        return if s.replaying { Ok(json!({})) } else { Err(EngineError::BadParams("its value can't go there".into())) };
    }
    if let Some(c) = sketch.constraints.get_mut(index) {
        *c = moved;
    }
    Ok(json!({ "constraint": index }))
}

fn target_sketch(s: &Session, p: &Params) -> Result<ItemId> {
    p.opt_id("sketch").or(s.active_sketch).ok_or_else(|| EngineError::NotAvailable("start a sketch first".into()))
}

fn add_entity(s: &mut Session, p: &Params, e: SketchEntity) -> Result<Value> {
    let id = target_sketch(s, p)?;
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    if sketch.entities.len() >= 100_000 {
        return Err(EngineError::BadParams("sketch is full".into()));
    }
    // A point drawn onto the origin (where its snap puts it) stays there: a shape drawn from
    // the origin with its sizes typed is fully defined.
    let origin = sketch.plane.to_local(glam::DVec3::ZERO);
    let index = sketch.entities.len();
    // (Read whether or not a point is on the origin, so the parameter always counts as known.)
    let anchored = p.bool_or("anchor", true);
    let anchor = shapecraft_doc::constraints::points(&e).iter().position(|p| p.distance(origin) < 1e-9).filter(|_| anchored);
    if let (Some(at), Some(o)) = (anchor, shapecraft_doc::Element::origin_at(origin)) {
        let a = shapecraft_doc::Element::Point { entity: index as u32, index: at as u32 };
        sketch.constraints.push(Constraint::Coincident { a, b: o });
    }
    sketch.entities.push(e);
    sketch.visible = true;
    Ok(json!({ "sketch": id.0, "entity": index }))
}

/// Records where a new rectangle (`out` from [`hold_rectangle`]) was started, for its mark: the corner at `corner`,
/// else its middle, which a rectangle started on the origin is held at (unless `anchor` is off).
fn mark_start(s: &mut Session, p: &Params, out: Value, corner: Option<glam::DVec2>) -> Result<Value> {
    use shapecraft_doc::{Constraint as C, Element as El};
    let (Some(id), Some(ents)) = (out["sketch"].as_u64(), out["entities"].as_array()) else { return Ok(out) };
    let e: Vec<u32> = ents.iter().filter_map(|v| v.as_u64().and_then(|n| u32::try_from(n).ok())).collect();
    let Ok(mut lines) = <[u32; 4]>::try_from(e) else { return Ok(out) };
    lines.sort_unstable();
    let anchor = p.bool_or("anchor", true);
    let Some(sketch) = s.doc.sketch_mut(ItemId(id)) else { return Ok(out) };
    let start = match corner {
        Some(c) => lines.iter().find_map(|&k| {
            let i = shapecraft_doc::constraints::points(sketch.entities.get(k as usize)?).iter().position(|q| q.distance(c) < 1e-9)?;
            Some(El::Point { entity: k, index: i as u32 })
        }),
        None => Some(El::Center { lines }),
    };
    let Some(start) = start else { return Ok(out) };
    sketch.starts.push(start);
    let origin = sketch.plane.to_local(glam::DVec3::ZERO);
    if anchor
        && matches!(start, El::Center { .. })
        && shapecraft_doc::constraints::point_of(&sketch.entities, start).is_some_and(|m| m.distance(origin) < 1e-9)
        && let Some(o) = El::origin_at(origin)
    {
        sketch.constraints.push(C::Coincident { a: start, b: o });
    }
    Ok(out)
}

/// Draws a line or arc; "hold" keeps its ends on what they touch. A replay draws one from a sketch with links to body
/// edges by what was recorded about it.
fn draw_held(s: &mut Session, p: &Params, e: SketchEntity) -> Result<Value> {
    let (id, hold) = (target_sketch(s, p)?, p.bool_or("hold", false));
    if let Some((holds, joins)) = crate::links::recorded(s, p, id, &e) {
        return crate::links::redraw(s, id, e, &holds, &joins);
    }
    let (entity, before) = s.doc.sketch(id).map_or((0, 0), |k| (k.entities.len(), k.constraints.len()));
    let out = add_entity(s, p, e)?;
    if !hold {
        return Ok(out);
    }
    let out = hold_ends(s, out).and_then(|out| hold_direction(s, out))?;
    if let Ok(entity) = u32::try_from(entity) {
        crate::links::record(s, p.all(), id, entity, before);
    }
    Ok(out)
}

/// Keeps the ends of the line or arc just drawn on the curves they touch, as Auto-constraining does, else on the body
/// edge or corner there (the end then moves to the exact place). An end drawn onto another curve's point is joined
/// there already.
fn hold_ends(s: &mut Session, out: Value) -> Result<Value> {
    use shapecraft_doc::{Element as El, constraints::points, sketch_ops::lies_on};
    let (Some(id), Some(entity)) = (out["sketch"].as_u64(), out["entity"].as_u64().and_then(|n| u32::try_from(n).ok())) else {
        return Ok(out);
    };
    let Some(sketch) = s.doc.sketch(ItemId(id)) else { return Ok(out) };
    let (Some(drawn), Some(before)) = (sketch.entities.get(entity as usize), sketch.entities.get(..entity as usize)) else {
        return Ok(out);
    };
    let (mut held_on_curves, mut linked) = (Vec::new(), Vec::new());
    for (end, index) in points(drawn).into_iter().zip(0..2) {
        let a = El::Point { entity, index };
        let held = sketch.constraints.iter().any(|c| matches!(c, Constraint::Coincident { a: held, .. } if *held == a));
        let touched: Vec<El> =
            (0..).zip(before).filter_map(|(k, e)| lies_on(std::slice::from_ref(e), usize::MAX, end).map(|on| on.with_entity(k))).collect();
        if touched.is_empty() {
            if !s.replaying
                && let Some((link, to)) = crate::links::link_at(s, ItemId(id), a, end)
                // The origin is a key point: along an edge the end stays on it.
                && !(held && matches!(link, Constraint::Coincident { b: El::BodyEdge { .. }, .. }))
            {
                linked.push((index, link, to));
            }
        } else if !held && !touched.iter().any(|on| matches!(on, El::Point { .. })) {
            // Where curves cross, two of them fix the end.
            held_on_curves.extend(touched.into_iter().take(2).map(|b| Constraint::Coincident { a, b }));
        }
    }
    // The ends move together: a curve that would be left with no length, or an arc with no circle, keeps all its
    // links to itself.
    let mut moved = drawn.clone();
    for (index, _, to) in &linked {
        moved = shapecraft_doc::constraints::with_point(&moved, *index as usize, *to).unwrap_or(moved);
    }
    if !crate::links::sound(&moved) {
        linked.clear();
        moved = drawn.clone();
    }
    let Some(sketch) = s.doc.sketch_mut(ItemId(id)) else { return Ok(out) };
    sketch.constraints.extend(held_on_curves);
    for (index, link, _) in linked {
        let a = El::Point { entity, index };
        // A point drawn onto the origin was held there; the body's corner there holds it instead.
        sketch.constraints.retain(|c| !matches!(c, Constraint::Coincident { a: held, b: El::Origin { .. } } if *held == a));
        sketch.constraints.push(link);
    }
    sketch.entities[entity as usize] = moved;
    Ok(out)
}

/// Keeps the line just drawn square to the one it continues, else level or upright, when it was drawn exactly so.
fn hold_direction(s: &mut Session, out: Value) -> Result<Value> {
    use shapecraft_doc::Element as El;
    const EXACT: f64 = 1e-9;
    let (Some(id), Some(entity)) = (out["sketch"].as_u64(), out["entity"].as_u64().and_then(|n| u32::try_from(n).ok())) else {
        return Ok(out);
    };
    let Some(sketch) = s.doc.sketch_mut(ItemId(id)) else { return Ok(out) };
    let Some((SketchEntity::Line { a, b }, before)) = sketch.entities.split_last() else { return Ok(out) };
    let Some(dir) = (b - a).try_normalize() else { return Ok(out) };
    let continued = (0..entity).zip(before).rev().find_map(|(k, e)| match e {
        SketchEntity::Line { a: p, b: q } if p.distance(*a) < 1e-6 || q.distance(*a) < 1e-6 => Some((k, (q - p).try_normalize()?)),
        _ => None,
    });
    let side = |entity| El::Segment { entity, index: 0 };
    let held = match continued {
        Some((earlier, d)) if d.dot(dir).abs() < EXACT => Constraint::Perpendicular { a: side(earlier), b: side(entity) },
        _ if dir.y.abs() < EXACT => Constraint::Horizontal { a: side(entity) },
        _ if dir.x.abs() < EXACT => Constraint::Vertical { a: side(entity) },
        _ => return Ok(out),
    };
    sketch.constraints.push(held);
    Ok(out)
}

/// Keeps four new lines a rectangle when one of them is dimensioned or dragged: corners joined and every corner
/// square, so the rectangle can still turn.
fn hold_rectangle(s: &mut Session, out: Value) -> Result<Value> {
    use shapecraft_doc::{Constraint as C, Element as El};
    let (Some(id), Some(ents)) = (out["sketch"].as_u64(), out["entities"].as_array()) else { return Ok(out) };
    let e: Vec<u32> = ents.iter().filter_map(|v| v.as_u64().and_then(|n| u32::try_from(n).ok())).collect();
    let [e0, e1, e2, e3] = e[..] else { return Ok(out) };
    let Some(sketch) = s.doc.sketch_mut(ItemId(id)) else { return Ok(out) };
    let side = |entity| El::Segment { entity, index: 0 };
    for (x, y) in [(e0, e1), (e1, e2), (e2, e3), (e3, e0)] {
        sketch.constraints.push(C::Coincident { a: El::Point { entity: x, index: 1 }, b: El::Point { entity: y, index: 0 } });
    }
    for (x, y) in [(e0, e1), (e1, e2), (e2, e3), (e3, e0)] {
        sketch.constraints.push(C::Perpendicular { a: side(x), b: side(y) });
    }
    Ok(out)
}

/// Adds several elements as one shape; reports the first and all of them.
fn add_lines(s: &mut Session, p: &Params, lines: [SketchEntity; 4]) -> Result<Value> {
    let mut entities = Vec::new();
    let mut sketch = Value::Null;
    for e in lines {
        let v = add_entity(s, p, e)?;
        sketch = v["sketch"].clone();
        entities.push(v["entity"].clone());
    }
    Ok(json!({ "sketch": sketch, "entity": entities[0], "entities": entities }))
}

/// Two lines and two arcs around a construction line, held together: ends joined, sides tangent, arcs equal and
/// centered on the line's ends, which is level or upright if it was drawn so.
fn slot(s: &mut Session, p: &Params) -> Result<Value> {
    use shapecraft_doc::{Constraint as C, Element as El};
    let b = p.vec2("b")?;
    let a = if p.has("middle") { p.vec2("middle")? * 2.0 - b } else { p.vec2("a")? };
    let r = p.f64("radius")?;
    let Some(d) = (b - a).try_normalize().filter(|_| a.is_finite() && b.is_finite() && a.distance(b) > 1e-6) else {
        return Err(EngineError::BadParams("a slot's two centers can't be in one place".into()));
    };
    if !(r.is_finite() && r > 1e-6 && r < 1e6) {
        return Err(EngineError::BadParams("a slot's radius must be a positive number".into()));
    }
    let n = d.perp() * r;
    let curves = [
        SketchEntity::Line { a: a + n, b: b + n },
        SketchEntity::Arc { a: b + n, mid: b + d * r, b: b - n },
        SketchEntity::Line { a: b - n, b: a - n },
        SketchEntity::Arc { a: a - n, mid: a - d * r, b: a + n },
        SketchEntity::Line { a, b },
    ];
    let mut e = Vec::new();
    let mut sketch = Value::Null;
    for c in curves {
        let v = add_entity(s, p, c)?;
        sketch = v["sketch"].clone();
        e.extend(v["entity"].as_u64().and_then(|n| u32::try_from(n).ok()));
    }
    let (Some(id), &[top, right, bottom, left, middle]) = (sketch.as_u64(), e.as_slice()) else {
        return Err(EngineError::BadParams("the slot couldn't be drawn".into()));
    };
    let sk = s.doc.sketch_mut(ItemId(id)).ok_or_else(|| EngineError::BadParams(format!("no sketch {id}")))?;
    sk.construction.insert(middle);
    let point = |entity, index| El::Point { entity, index };
    let side = |entity| El::Segment { entity, index: 0 };
    let round = |entity| El::Curve { entity };
    for (x, y) in [(top, right), (right, bottom), (bottom, left), (left, top)] {
        sk.constraints.push(C::Coincident { a: point(x, 1), b: point(y, 0) });
    }
    for (x, y) in [(top, right), (bottom, right), (bottom, left), (top, left)] {
        sk.constraints.push(C::Tangent { a: side(x), b: round(y), inside: false });
    }
    sk.constraints.push(C::Equal { a: round(right), b: round(left) });
    sk.constraints.push(C::Coincident { a: point(middle, 0), b: point(left, 2) });
    sk.constraints.push(C::Coincident { a: point(middle, 1), b: point(right, 2) });
    if d.y.abs() < 1e-9 {
        sk.constraints.push(C::Horizontal { a: side(middle) });
    } else if d.x.abs() < 1e-9 {
        sk.constraints.push(C::Vertical { a: side(middle) });
    }
    Ok(json!({ "sketch": id, "entity": top, "entities": e }))
}

fn extend(s: &mut Session, p: &Params) -> Result<Value> {
    use shapecraft_doc::{Constraint as C, Element as El, constraints, sketch_ops};
    let id = target_sketch(s, p)?;
    let entity = p.f64("entity")?;
    let at: [f64; 2] = p.parse("at")?;
    if !entity.is_finite() || entity < 0.0 || !at.iter().all(|v| v.is_finite()) {
        return Err(EngineError::BadParams("extend needs a curve index and a finite point".into()));
    }
    let index = entity as usize;
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let out = sketch_ops::extend(&sketch.entities, index, glam::DVec2::from_array(at)).map_err(|m| EngineError::NotAvailable(m.into()))?;
    let on = sketch_ops::lies_on(&sketch.entities, index, out.to);
    let end = El::Point { entity: index as u32, index: out.end };
    if let Some(e) = sketch.entities.get_mut(index) {
        *e = out.curve;
    }
    // What held the old end goes, and so do the sizes that don't fit any more; the new end stays on what it reached.
    let entities = &sketch.entities;
    sketch.constraints.retain(|c| {
        let mine = c.entities().contains(&(index as u32));
        !mine || (!c.elements().contains(&end) && constraints::residuals(entities, c).is_some_and(|r| r.iter().all(|v| v.abs() < 1e-5)))
    });
    if let Some(b) = on {
        sketch.constraints.push(C::Coincident { a: end, b });
    }
    s.selection.retain(|pk| !matches!(pk, Pick::SketchEntity { sketch, .. } if *sketch == id));
    Ok(json!({ "sketch": id.0, "entity": index, "to": out.to.to_array() }))
}

fn trim(s: &mut Session, p: &Params) -> Result<Value> {
    let id = target_sketch(s, p)?;
    let entity = p.f64("entity")?;
    let at: [f64; 2] = p.parse("at")?;
    if !entity.is_finite() || entity < 0.0 || !at.iter().all(|v| v.is_finite()) {
        return Err(EngineError::BadParams("trim needs a curve index and a finite point".into()));
    }
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let trimmed = shapecraft_doc::sketch_ops::trim(&sketch.entities, entity as usize, glam::DVec2::from_array(at))
        .map_err(|m| EngineError::NotAvailable(m.into()))?;
    crate::links::renumber(&mut s.left_out, |c| trimmed.renamed(&sketch.entities, c));
    sketch.constraints = trimmed.constraints(&sketch.entities, &sketch.constraints);
    sketch.construction = trimmed.construction(&sketch.construction);
    let kept = trimmed.kept();
    sketch.entities = trimmed.entities;
    hold_cut_ends(sketch, kept);
    let count = sketch.entities.len();
    s.renumbered = Some(id);
    s.selection.retain(|pk| !matches!(pk, Pick::SketchEntity { sketch, .. } if *sketch == id));
    Ok(json!({ "sketch": id.0, "entities": count }))
}

/// Holds each end of what a trim left (`kept`) to the end of another drawn curve it lands on, so the two stay
/// one corner when the sketch is solved again.
fn hold_cut_ends(sketch: &mut shapecraft_doc::Sketch, kept: std::ops::Range<usize>) {
    use shapecraft_doc::constraints::{Element, points};
    use shapecraft_doc::sketch_ops::JOIN_TOL;
    let ends = |e: &shapecraft_doc::SketchEntity| points(e).into_iter().take(2).collect::<Vec<_>>();
    let mut held = Vec::new();
    for piece in kept.clone() {
        let Some(own) = sketch.entities.get(piece).map(ends) else { continue };
        for (k, p) in own.into_iter().enumerate() {
            let mut other =
                sketch.entities.iter().enumerate().filter(|(j, _)| !kept.contains(j) && !sketch.construction.contains(&(*j as u32)));
            let Some((j, i)) = other.find_map(|(j, e)| ends(e).iter().position(|q| q.distance(p) < JOIN_TOL).map(|i| (j, i))) else {
                continue;
            };
            let (a, b) = (Element::Point { entity: piece as u32, index: k as u32 }, Element::Point { entity: j as u32, index: i as u32 });
            let known = |c: &Constraint| matches!(*c, Constraint::Coincident { a: x, b: y } if (x == a && y == b) || (x == b && y == a));
            if !sketch.constraints.iter().any(known) {
                held.push(Constraint::Coincident { a, b });
            }
        }
    }
    sketch.constraints.extend(held);
}

/// Whether a corner cut off took the end that `c` links to a body off its edge.
fn cut_off_body(c: &Constraint, before: &[SketchEntity], after: &[SketchEntity]) -> bool {
    let off = |es: &[SketchEntity]| shapecraft_doc::constraints::error(es, std::slice::from_ref(c));
    // (The solver leaves a link that holds off by a little.)
    c.on_body() && off(after) > off(before) + 1e-6
}

/// A corner cut off moves the point a lock holds: the cut is refused, as a drag of that point is.
/// Each lock is compared with itself before the cut, so one a solve left a hair off its spot doesn't count.
fn refuse_moved_point_locks(cs: &[Constraint], before: &[SketchEntity], list: &[SketchEntity]) -> Result<()> {
    use shapecraft_doc::constraints::residuals;
    let moved = cs.iter().filter(|c| matches!(c, Constraint::LockPoint { .. })).any(|c| match (residuals(before, c), residuals(list, c)) {
        (Some(a), Some(b)) => a.iter().zip(&b).any(|(x, y)| (x - y).abs() > 1e-9),
        _ => true,
    });
    if moved {
        return Err(EngineError::NotAvailable("Locked point can't be moved.".into()));
    }
    Ok(())
}

fn sketch_fillet(s: &mut Session, p: &Params) -> Result<Value> {
    let id = target_sketch(s, p)?;
    let r = p.f64("radius")?;
    if !(r.is_finite() && r > 1e-6 && r < 1e6) {
        return Err(EngineError::BadParams("the fillet radius must be a positive number".into()));
    }
    let picked: Vec<usize> = if p.has("entities") {
        p.parse::<Vec<f64>>("entities")?.into_iter().filter(|e| e.is_finite() && *e >= 0.0).map(|e| e as usize).collect()
    } else {
        s.selection
            .iter()
            .filter_map(|pk| match *pk {
                Pick::SketchEntity { sketch, entity } if sketch == id => Some(entity as usize),
                _ => None,
            })
            .collect()
    };
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let corners: Vec<glam::DVec2> = if p.has("corners") {
        let raw: Vec<[f64; 2]> = p.parse("corners")?;
        if raw.len() > 10_000 || !raw.iter().flatten().all(|v| v.is_finite()) {
            return Err(EngineError::BadParams("corners must be finite points".into()));
        }
        raw.into_iter().map(glam::DVec2::from_array).collect()
    } else {
        shapecraft_doc::sketch_ops::line_corners(&sketch.entities, (!picked.is_empty()).then_some(picked.as_slice()))
    };
    let list =
        shapecraft_doc::sketch_ops::fillet_corners(&sketch.entities, &corners, r).map_err(|m| EngineError::NotAvailable(m.into()))?;
    refuse_moved_point_locks(&sketch.constraints, &sketch.entities, &list)?;
    let first = sketch.entities.len();
    let added = list.len() - first;
    // The lines keep their numbers and the order of their ends, so their constraints still point at them; but the
    // corners rounded off are no longer where two ends meet, or at the origin (#125: a Coincident left behind pulled the sides
    // together, tilting them, at the next solve).
    use shapecraft_doc::constraints::{Element, residuals};
    let broke = |c: &Constraint| {
        matches!(c, Constraint::Coincident { a: Element::Point { .. }, b: Element::Point { .. } | Element::Origin { .. } })
            && residuals(&sketch.entities, c).is_some_and(|r| r.iter().all(|v| v.abs() < 1e-9))
            && residuals(&list, c).is_some_and(|r| r.iter().any(|v| v.abs() > 1e-9))
    };
    sketch.constraints.retain(|c| !broke(c) && !cut_off_body(c, &sketch.entities, &list));
    sketch.entities = list;
    // As observed (#125): each arc's ends stay on its lines' ends and it's held tangent to both, and the arcs of one
    // Fillet are held equal, so one radius changes them all.
    let mut held = Vec::new();
    for arc in first..sketch.entities.len() {
        let curve = Element::Curve { entity: arc as u32 };
        if let Some(lines) = shapecraft_doc::sketch_ops::fillet_lines(&sketch.entities, arc) {
            let ends = shapecraft_doc::constraints::points(&sketch.entities[arc]);
            for (line, _) in lines {
                held.push(Constraint::Tangent { a: Element::Segment { entity: line as u32, index: 0 }, b: curve, inside: false });
                let line_pts = shapecraft_doc::constraints::points(&sketch.entities[line]);
                for (k, q) in ends.iter().take(2).enumerate() {
                    if let Some(j) = line_pts.iter().position(|p| p.distance(*q) < 1e-9) {
                        held.push(Constraint::Coincident {
                            a: Element::Point { entity: line as u32, index: j as u32 },
                            b: Element::Point { entity: arc as u32, index: k as u32 },
                        });
                    }
                }
            }
        }
        if arc > first {
            held.push(Constraint::Equal { a: Element::Curve { entity: first as u32 }, b: curve });
        }
    }
    sketch.constraints.extend(held);
    Ok(json!({ "sketch": id.0, "arcs": added }))
}

/// Corners cut straight (#127): the sides keep their lines, each cut's ends held on them.
fn sketch_chamfer(s: &mut Session, p: &Params) -> Result<Value> {
    use shapecraft_doc::constraints::{Element, residuals};
    let id = target_sketch(s, p)?;
    let d1 = p.f64("distance")?;
    let d2 = if p.has("distance2") { p.f64("distance2")? } else { d1 };
    if !(d1.is_finite() && d1 > 1e-6 && d1 < 1e6 && d2.is_finite() && d2 > 1e-6 && d2 < 1e6) {
        return Err(EngineError::BadParams("the chamfer distance must be a positive number".into()));
    }
    let picked: Vec<usize> = if p.has("entities") {
        p.parse::<Vec<f64>>("entities")?.into_iter().filter(|e| e.is_finite() && *e >= 0.0).map(|e| e as usize).collect()
    } else {
        s.selection
            .iter()
            .filter_map(|pk| match *pk {
                Pick::SketchEntity { sketch, entity } if sketch == id => Some(entity as usize),
                _ => None,
            })
            .collect()
    };
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let corners: Vec<glam::DVec2> = if p.has("corners") {
        let raw: Vec<[f64; 2]> = p.parse("corners")?;
        if raw.len() > 10_000 || !raw.iter().flatten().all(|v| v.is_finite()) {
            return Err(EngineError::BadParams("corners must be finite points".into()));
        }
        raw.into_iter().map(glam::DVec2::from_array).collect()
    } else {
        shapecraft_doc::sketch_ops::line_corners(&sketch.entities, (!picked.is_empty()).then_some(picked.as_slice()))
    };
    let list =
        shapecraft_doc::sketch_ops::chamfer_corners(&sketch.entities, &corners, d1, d2).map_err(|m| EngineError::NotAvailable(m.into()))?;
    refuse_moved_point_locks(&sketch.constraints, &sketch.entities, &list)?;
    let first = sketch.entities.len();
    let added = list.len() - first;
    // Corners cut off no longer hold two ends together, or at the origin (as with Fillet, #125).
    let broke = |c: &Constraint| {
        matches!(c, Constraint::Coincident { a: Element::Point { .. }, b: Element::Point { .. } | Element::Origin { .. } })
            && residuals(&sketch.entities, c).is_some_and(|r| r.iter().all(|v| v.abs() < 1e-9))
            && residuals(&list, c).is_some_and(|r| r.iter().any(|v| v.abs() > 1e-9))
    };
    sketch.constraints.retain(|c| !broke(c) && !cut_off_body(c, &sketch.entities, &list));
    sketch.entities = list;
    let mut held = Vec::new();
    for cut in first..sketch.entities.len() {
        let ends = shapecraft_doc::constraints::points(&sketch.entities[cut]);
        for (line, entity) in sketch.entities.iter().enumerate().take(first) {
            if !matches!(entity, SketchEntity::Line { .. }) {
                continue;
            }
            let line_pts = shapecraft_doc::constraints::points(entity);
            for (k, q) in ends.iter().take(2).enumerate() {
                if let Some(j) = line_pts.iter().take(2).position(|p| p.distance(*q) < 1e-9) {
                    held.push(Constraint::Coincident {
                        a: Element::Point { entity: line as u32, index: j as u32 },
                        b: Element::Point { entity: cut as u32, index: k as u32 },
                    });
                }
            }
        }
    }
    sketch.constraints.extend(held);
    Ok(json!({ "sketch": id.0, "cuts": added }))
}

/// A new radius for a sketch fillet: the arc, and every arc held equal to it, rounds the same corner with it.
fn fillet_radius(s: &mut Session, p: &Params) -> Result<Value> {
    use shapecraft_doc::constraints::Element;
    let id = target_sketch(s, p)?;
    let entity = p.f64("entity")?;
    let r = p.f64("radius")?;
    if !(r.is_finite() && r > 1e-6 && r < 1e6) {
        return Err(EngineError::BadParams("the fillet radius must be a positive number".into()));
    }
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let start = entity.max(0.0) as u32;
    // The arcs held equal to it, one Equal after another.
    let mut group = vec![start];
    let mut k = 0;
    while k < group.len() && group.len() <= 10_000 {
        let at = group[k];
        for c in &sketch.constraints {
            if let Constraint::Equal { a: Element::Curve { entity: x }, b: Element::Curve { entity: y } } = *c {
                for (from, to) in [(x, y), (y, x)] {
                    if from == at && !group.contains(&to) {
                        group.push(to);
                    }
                }
            }
        }
        k += 1;
    }
    let mut list = sketch.entities.clone();
    let mut changed = 0;
    for &arc in &group {
        match shapecraft_doc::sketch_ops::refillet(&list, arc as usize, r) {
            Some(edits) => {
                for (i, e) in edits {
                    list[i] = e;
                }
                changed += 1;
            }
            None if arc == start => {
                return Err(EngineError::NotAvailable("that isn't a fillet between two lines, or the radius doesn't fit them".into()));
            }
            // A fillet held equal that's no longer between two lines (one was deleted, say) is left as it is.
            None if shapecraft_doc::sketch_ops::fillet_lines(&list, arc as usize).is_none() => {}
            None => return Err(EngineError::NotAvailable("that radius doesn't fit the sides".into())),
        }
    }
    sketch.entities = list;
    for c in &mut sketch.constraints {
        if let Constraint::Radius { a, value, .. } = c
            && group.contains(&a.entity())
        {
            *value = r;
        }
    }
    Ok(json!({ "sketch": id.0, "arcs": changed }))
}

fn offset_edge(s: &mut Session, p: &Params) -> Result<Value> {
    let distance = p.f64("distance")?;
    if !distance.is_finite() || distance.abs() < 1e-9 || distance.abs() > 1e6 {
        return Err(EngineError::BadParams("offset distance must be a non-zero number".into()));
    }
    // A flat body face: its outline offset into a new sketch on it (s24-008..010).
    if p.has("face") {
        let (body, face) = (p.id("body")?, p.f64("face")? as u32);
        let (plane, on_body, added) = face_offset(s, body, face, distance)?;
        let id = s.doc.alloc_id();
        let name = s.doc.next_sketch_name();
        let mut sketch = Sketch::new(id, name.clone(), plane, on_body);
        sketch.entities = added;
        s.doc.sketches.push(sketch);
        s.selection.clear();
        return Ok(json!({ "sketch": id.0, "name": name }));
    }
    // Edges of bodies lying on the sketch's plane (a board's outline): only their offset goes into the sketch.
    if p.has("edges") {
        let id = target_sketch(s, p)?;
        let edges: Vec<(ItemId, u32)> = p
            .raw("edges")
            .and_then(Value::as_array)
            .ok_or_else(|| EngineError::BadParams("edges is a list of {body, edge}".into()))?
            .iter()
            .take(10_001)
            .map(|e| match (e["body"].as_u64(), e["edge"].as_u64()) {
                (Some(b), Some(k)) if k <= u64::from(u32::MAX) => Ok((ItemId(b), k as u32)),
                _ => Err(EngineError::BadParams("each edge is {\"body\": id, \"edge\": n}".into())),
            })
            .collect::<Result<_>>()?;
        if edges.len() > 10_000 {
            return Err(EngineError::BadParams("too many edges".into()));
        }
        let added = offset_body_edges(s, id, &edges, distance)?;
        let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
        if sketch.entities.len() + added.len() > 100_000 {
            return Err(EngineError::BadParams("too many curves".into()));
        }
        let first = sketch.entities.len() as u32;
        let n = added.len() as u32;
        sketch.entities.extend(added);
        sketch.visible = true;
        s.selection = (first..first + n).map(|entity| Pick::SketchEntity { sketch: id, entity }).collect();
        return Ok(json!({ "sketch": id.0, "entities": (first..first + n).collect::<Vec<_>>() }));
    }
    let (id, entities, region): (ItemId, Vec<u32>, Option<u32>) = if p.has("region") {
        (target_sketch(s, p)?, Vec::new(), Some(p.f64("region")? as u32))
    } else if p.has("entities") {
        (
            target_sketch(s, p)?,
            p.parse::<Vec<f64>>("entities")?.into_iter().filter(|e| e.is_finite() && *e >= 0.0).map(|e| e as u32).collect(),
            None,
        )
    } else if let Some((sketch, region)) = s.selection.iter().find_map(|pk| match *pk {
        Pick::Region { sketch, region } => Some((sketch, region)),
        _ => None,
    }) {
        (sketch, Vec::new(), Some(region))
    } else {
        let mut sketch = None;
        let mut ents = Vec::new();
        for pk in &s.selection {
            if let Pick::SketchEntity { sketch: sk, entity } = *pk
                && sketch.is_none_or(|x| x == sk)
            {
                sketch = Some(sk);
                ents.push(entity);
            }
        }
        (sketch.ok_or_else(|| EngineError::NotAvailable("select sketch curves or a region to offset".into()))?, ents, None)
    };
    if entities.len() > 10_000 {
        return Err(EngineError::BadParams("too many curves".into()));
    }
    let dimension = p.bool_or("dimension", false);
    let at = if dimension && p.has("at") { Some(p.vec2("at")?) } else { None };
    let added = offset_entities(s, id, &entities, region, distance)?;
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    if sketch.entities.len() + added.len() > 100_000 {
        return Err(EngineError::BadParams("too many curves".into()));
    }
    let first = sketch.entities.len() as u32;
    let n = added.len() as u32;
    let sources = if let (Some(r), true) = (region, dimension) { sketch.region_entities(r) } else { entities };
    sketch.entities.extend(added);
    sketch.visible = true;
    if !(dimension && hold_offset(sketch, &sources, first, distance.abs(), at)) && region.is_none() {
        link_offsets(sketch, &sources, first, distance.abs());
    }
    s.selection = (first..first + n).map(|entity| Pick::SketchEntity { sketch: id, entity }).collect();
    Ok(json!({ "sketch": id.0, "entities": (first..first + n).collect::<Vec<_>>() }))
}

/// Holds the curves from `first` on at `distance` from the sources they were offset from, with one dimension on the
/// source nearest `at` (else in the middle of the first). False, adding nothing, when one of them isn't a plain offset
/// of a source (a spline, say): one number couldn't move them all.
fn hold_offset(sketch: &mut Sketch, sources: &[u32], first: u32, distance: f64, at: Option<DVec2>) -> bool {
    use shapecraft_doc::OffsetSpot;
    use shapecraft_doc::constraints::{error, offset_ends, offset_spot};
    let es = &sketch.entities;
    let size = es.iter().flat_map(shapecraft_doc::constraints::points).fold(1.0f64, |m, p| m.max(p.length()));
    let tol = size * 1e-6;
    let pairs = pair_copies(es, sources, first, distance, tol);
    let Some(pairs) = pairs.filter(|p| !p.is_empty()) else { return false };
    let spot = at.and_then(|at| {
        let held = |spot| Constraint::Offset { pairs: pairs.clone(), value: distance, at: spot };
        (0..)
            .zip(&pairs)
            .filter_map(|(pair, p)| {
                let spot = OffsetSpot { pair, t: Some(offset_spot(es, p.source, at)?), out: None };
                Some((offset_ends(es, &held(spot))?.0.distance(at), spot))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, spot)| spot)
    });
    let mut all = sketch.constraints.clone();
    all.push(Constraint::Offset { pairs, value: distance, at: spot.unwrap_or_default() });
    let holds = error(es, &all) < tol * 100.0;
    if holds {
        sketch.constraints = all;
    }
    holds
}

/// Each curve from `first` on with the source it's `distance` away from, or `None` when one has none. A copy can lie
/// as far from a neighbour of its source as from the source itself (two circles around one center, a step twice the
/// distance), so the copies that fit the fewest sources choose first, each source goes to one copy while others are
/// free, and of those left a copy belongs to the one it runs beside.
fn pair_copies(es: &[SketchEntity], sources: &[u32], first: u32, distance: f64, tol: f64) -> Option<Vec<shapecraft_doc::OffsetPair>> {
    use shapecraft_doc::constraints::{Element, offset_pair, point_of};
    let middle = |el: Element| match es.get(el.entity() as usize) {
        Some(SketchEntity::Arc { mid, .. }) => *mid,
        _ => point_of(es, el).unwrap_or_default(),
    };
    let mut open: Vec<(u32, Vec<_>)> = (first..es.len() as u32)
        .map(|copy| {
            let mut fits: Vec<_> = sources
                .iter()
                .filter_map(|&source| offset_pair(es, source, copy, distance, tol))
                .map(|p| (middle(p.source).distance(middle(p.copy)), p))
                .collect();
            fits.sort_by(|a, b| a.0.total_cmp(&b.0));
            (copy, fits)
        })
        .collect();
    let mut pairs = Vec::with_capacity(open.len());
    while !open.is_empty() {
        let apart = |fits: &[(f64, _)]| fits.first().map_or(0.0, |f| f.0);
        let order = |a: &(u32, Vec<_>), b: &(u32, Vec<_>)| a.1.len().cmp(&b.1.len()).then(apart(&a.1).total_cmp(&apart(&b.1)));
        let next = open.iter().enumerate().min_by(|a, b| order(a.1, b.1))?.0;
        let (_, fits) = open.swap_remove(next);
        let pair = fits.first()?.1;
        pairs.push(pair);
        for (_, fits) in &mut open {
            if fits.iter().any(|(_, p)| p.source != pair.source) {
                fits.retain(|(_, p)| p.source != pair.source);
            }
        }
    }
    pairs.sort_by_key(|p| p.copy.entity());
    Some(pairs)
}

/// A new distance for the offset a picked curve is a copy in: every copy moves to it, the curves they came from hold
/// still.
fn set_offset(s: &mut Session, p: &Params) -> Result<Value> {
    let (id, ents) = picked_entities(s, p)?;
    let value = p.f64("value")?;
    if !(value.is_finite() && value > 1e-9 && value < 1e9) {
        return Err(EngineError::BadParams("a dimension must be a positive number".into()));
    }
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let mut all = sketch.constraints.clone();
    let found = all.iter_mut().enumerate().find_map(|(index, c)| match c {
        Constraint::Offset { pairs, value, .. } if pairs.iter().any(|p| ents.contains(&p.copy.entity())) => Some((index, pairs, value)),
        _ => None,
    });
    let Some((index, pairs, held)) = found else {
        return Err(EngineError::NotAvailable("pick a curve made by Offset Edge".into()));
    };
    *held = value;
    let sources: BTreeSet<u32> = pairs.iter().map(|p| p.source.entity()).collect();
    sketch.entities = shapecraft_doc::constraints::solve(&sketch.entities, &all, &sources)
        .ok_or_else(|| EngineError::NotAvailable("that distance doesn't fit the offset or the sketch's other constraints".into()))?;
    sketch.constraints = all;
    Ok(json!({ "constraint": index, "kind": "Offset" }))
}

/// Offset copies stay linked to their curves: a line keeps parallel at the offset (a driving distance), a circle or
/// arc concentric. Each new curve is matched to the source it was offset from by its geometry.
fn link_offsets(sketch: &mut Sketch, sources: &[u32], first: u32, distance: f64) {
    use shapecraft_doc::constraints::{Element, curve};
    let size = sketch.entities.iter().flat_map(shapecraft_doc::constraints::points).fold(1.0f64, |m, p| m.max(p.length()));
    let tol = size * 1e-6;
    let mut added = Vec::new();
    for j in first as usize..sketch.entities.len() {
        let made = &sketch.entities[j];
        for &i in sources {
            let Some(src) = sketch.entities.get(i as usize) else { continue };
            match (src, made) {
                (SketchEntity::Line { a, b }, SketchEntity::Line { a: c, b: d }) => {
                    let u = (*b - *a).normalize_or_zero();
                    let parallel = u.perp_dot((*d - *c).normalize_or_zero()).abs() < 1e-9;
                    if parallel && ((*c - *a).perp_dot(u).abs() - distance).abs() < tol {
                        added.push(Constraint::Parallel {
                            a: Element::Segment { entity: i, index: 0 },
                            b: Element::Segment { entity: j as u32, index: 0 },
                        });
                        added.push(Constraint::PointDistance {
                            a: Element::Point { entity: j as u32, index: 0 },
                            b: Element::Segment { entity: i, index: 0 },
                            value: distance,
                            spot: None,
                        });
                        break;
                    }
                }
                (SketchEntity::Circle { .. } | SketchEntity::Arc { .. }, SketchEntity::Circle { .. } | SketchEntity::Arc { .. }) => {
                    if let (Some((c0, r0)), Some((c1, r1))) = (curve(src), curve(made))
                        && c0.distance(c1) < tol
                        && ((r0 - r1).abs() - distance).abs() < tol
                    {
                        added.push(Constraint::Concentric { a: Element::Curve { entity: i }, b: Element::Curve { entity: j as u32 } });
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    let mut all = sketch.constraints.clone();
    all.extend(added);
    if shapecraft_doc::constraints::error(&sketch.entities, &all) < tol * 100.0 {
        sketch.constraints = all;
    }
}

/// Offset Edge on a body edge, as observed (347–350): the copy lands in a new sketch on the face, nothing else
/// changes.
fn offset_body_edge(s: &mut Session, p: &Params) -> Result<Value> {
    let (body, edge, face) = (p.id("body")?, p.f64("edge")? as u32, p.f64("face")? as u32);
    let distance = p.f64("distance")?;
    if !distance.is_finite() || distance.abs() < 1e-9 || distance.abs() > 1e6 {
        return Err(EngineError::BadParams("offset distance must be a non-zero number".into()));
    }
    let on_face = json!({ "body": body.0, "face": face });
    let (plane, on_body) =
        plane_from(s, &Params::new(&on_face))?.ok_or_else(|| EngineError::NotAvailable("the edge's face isn't flat".into()))?;
    let b = s.doc.body(body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
    let fp = s.kernel.face_plane(&b.shape, face)?.ok_or_else(|| EngineError::NotAvailable("the edge's face isn't flat".into()))?;
    let curve = edge_entity(&plane, s.kernel.edge_curve(&b.shape, edge)?)
        .ok_or_else(|| EngineError::NotAvailable("that edge can't be offset".into()))?;
    // Into the face: whichever side brings the curve's middle nearer the face's middle.
    let center = plane.to_local(fp.origin);
    let middle = |e: &SketchEntity| {
        let o = e.outline();
        o.get(o.len() / 2).copied().unwrap_or(DVec2::ZERO)
    };
    let pick = |d: f64| shapecraft_doc::sketch_ops::offset(&curve, d);
    let (a, b) = (pick(distance), pick(-distance));
    let inward = match (a, b) {
        (Some(a), Some(b)) => {
            let (da, db) = (middle(&a).distance(center), middle(&b).distance(center));
            if (da < db) == (distance > 0.0) { a } else { b }
        }
        (Some(e), None) | (None, Some(e)) => e,
        (None, None) => return Err(EngineError::NotAvailable("that offset would collapse the curve".into())),
    };
    let id = s.doc.alloc_id();
    let name = s.doc.next_sketch_name();
    let mut sketch = Sketch::new(id, name.clone(), plane, on_body);
    sketch.entities.push(inward);
    s.doc.sketches.push(sketch);
    s.selection.clear();
    Ok(json!({ "sketch": id.0, "name": name }))
}

/// An edge flattened onto a sketch plane: exact when it lies in the plane, else a line or spline.
pub(crate) fn edge_entity(plane: &SketchPlane, curve: EdgeCurve) -> Option<SketchEntity> {
    let n = plane.normal();
    let flat = |v: DVec3| v.cross(n).length() < 1e-6 * v.length().max(1e-12);
    let local = |q: DVec3| plane.to_local(q);
    match curve {
        EdgeCurve::Line { a, b } => shapecraft_doc::sketch_ops::fit_polyline(&[local(a), local(b)]),
        EdgeCurve::Circle { center, normal, radius } if flat(normal) => Some(SketchEntity::Circle { center: local(center), radius }),
        EdgeCurve::Circle { center, normal, radius } => {
            shapecraft_doc::sketch_ops::fit_polyline(&circle3_points(center, normal, radius, 48).into_iter().map(local).collect::<Vec<_>>())
        }
        EdgeCurve::Arc { a, mid, b } if flat((mid - a).cross(b - a)) => {
            Some(SketchEntity::Arc { a: local(a), mid: local(mid), b: local(b) })
        }
        EdgeCurve::Arc { a, mid, b } => {
            shapecraft_doc::sketch_ops::fit_polyline(&arc3_points(a, mid, b, 32).into_iter().map(local).collect::<Vec<_>>())
        }
        EdgeCurve::Other { points } => shapecraft_doc::sketch_ops::fit_polyline(&points.into_iter().map(local).collect::<Vec<_>>()),
    }
}

/// A kernel shape's edges (an offset's result) as curves of a sketch on `plane`.
fn shape_entities(s: &Session, plane: &SketchPlane, shape: &shapecraft_kernel::Shape) -> Result<Vec<SketchEntity>> {
    let n = s.kernel.edge_count(shape)?;
    Ok((0..n.min(10_000)).filter_map(|i| s.kernel.edge_curve(shape, i).ok().and_then(|c| edge_entity(plane, c))).collect())
}

/// A flat body face's outline offset as a whole (outwards when positive), flattened onto the face's sketch plane.
pub fn face_offset(s: &Session, body: ItemId, face: u32, distance: f64) -> Result<(SketchPlane, Option<ItemId>, Vec<SketchEntity>)> {
    let on_face = json!({ "body": body.0, "face": face });
    let (plane, on_body) = plane_from(s, &Params::new(&on_face))?.ok_or_else(|| EngineError::NotAvailable("the face isn't flat".into()))?;
    let b = s.doc.body(body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
    let shape = s.kernel.offset_face_outline(&s.kernel.face(&b.shape, face)?, distance)?;
    let out = shape_entities(s, &plane, &shape)?;
    if out.is_empty() {
        return Err(EngineError::NotAvailable("that offset would collapse the face's outline".into()));
    }
    Ok((plane, on_body, out))
}

/// Body edges lying on a sketch's plane, as curves of it (in its coordinates). An edge off the plane is refused.
pub fn body_edge_entities(s: &Session, sketch: ItemId, edges: &[(ItemId, u32)]) -> Result<Vec<SketchEntity>> {
    let sk = s.doc.sketch(sketch).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", sketch.0)))?;
    edges
        .iter()
        .map(|&(body, edge)| {
            let b = s.doc.body(body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
            let k = b.mesh.edge_ids.iter().position(|e| *e == edge).ok_or_else(|| EngineError::BadParams(format!("no edge {edge}")))?;
            let on = b.mesh.edges.get(k).is_some_and(|line| sk.plane.contains_mesh_edge(line));
            if !on {
                return Err(EngineError::NotAvailable("pick edges that lie on the sketch's plane".into()));
            }
            edge_entity(&sk.plane, s.kernel.edge_curve(&b.shape, edge)?)
                .ok_or_else(|| EngineError::NotAvailable("that edge's curve can't be drawn in the sketch".into()))
        })
        .collect()
}

/// A flat face's edges as curves of `sketch` (whichever can be drawn in it).
fn face_outline(s: &Session, sketch: ItemId, body: ItemId, face: u32) -> Vec<SketchEntity> {
    let Some(b) = s.doc.body(body) else { return Vec::new() };
    let edges: Vec<(ItemId, u32)> = b
        .mesh
        .edge_faces
        .iter()
        .zip(&b.mesh.edge_ids)
        .filter(|(faces, _)| faces.contains(&face))
        .map(|(_, &e)| (body, e))
        .take(2000)
        .collect();
    edges.iter().filter_map(|e| body_edge_entities(s, sketch, std::slice::from_ref(e)).ok()).flatten().collect()
}

/// Offset Edge on body edges lying on the sketch's plane: their offset, connected ones offset as one chain.
pub fn offset_body_edges(s: &Session, sketch: ItemId, edges: &[(ItemId, u32)], distance: f64) -> Result<Vec<SketchEntity>> {
    let sk = s.doc.sketch(sketch).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", sketch.0)))?;
    offset_curves_of(s, sk, body_edge_entities(s, sketch, edges)?, distance)
}

/// What Offset Edge adds to a sketch: a region's outline offset as a whole, a connected chain of curves with
/// joined corners, or each curve on its own. Positive is outwards (or to the left of a lone line).
pub fn offset_entities(s: &Session, sketch: ItemId, entities: &[u32], region: Option<u32>, distance: f64) -> Result<Vec<SketchEntity>> {
    let sk = s.doc.sketch(sketch).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", sketch.0)))?;
    if let Some(r) = region {
        let face = &sk.region(r).ok_or_else(|| EngineError::BadParams(format!("no region {r}")))?.face;
        return shape_entities(s, &sk.plane, &s.kernel.offset_face_outline(face, distance)?);
    }
    let picked: Vec<SketchEntity> = entities
        .iter()
        .map(|&i| sk.entities.get(i as usize).cloned().ok_or_else(|| EngineError::BadParams(format!("no sketch curve {i}"))))
        .collect::<Result<_>>()?;
    offset_curves_of(s, sk, picked, distance)
}

/// Curves in `sk`'s plane offset: connected ones as one chain with joined corners, else each on its own.
fn offset_curves_of(s: &Session, sk: &Sketch, picked: Vec<SketchEntity>, distance: f64) -> Result<Vec<SketchEntity>> {
    if picked.len() >= 2 {
        let mut one = sk.clone();
        one.entities = picked.clone();
        one.construction.clear();
        if let Ok(shape) = s.kernel.offset_curves(sk.frame(), &one.curves(), distance) {
            let out = shape_entities(s, &sk.plane, &shape)?;
            if !out.is_empty() {
                return Ok(out);
            }
        }
    }
    picked
        .iter()
        .map(|e| {
            shapecraft_doc::sketch_ops::offset(e, distance)
                .ok_or_else(|| EngineError::NotAvailable("that offset would collapse the curve (or it's an ellipse)".into()))
        })
        .collect()
}

/// Points along the 3D arc a → mid → b.
fn arc3_points(a: DVec3, mid: DVec3, b: DVec3, n: usize) -> Vec<DVec3> {
    let Some(plane) = SketchPlane::from_normal(a, (mid - a).cross(b - a)) else { return vec![a, mid, b] };
    let l = |p: DVec3| plane.to_local(p);
    shapecraft_doc::arc_points(l(a), l(mid), l(b), n).into_iter().map(|p| plane.to_world(p)).collect()
}

fn circle3_points(center: DVec3, normal: DVec3, radius: f64, n: usize) -> Vec<DVec3> {
    let Some(plane) = SketchPlane::from_normal(center, normal) else { return Vec::new() };
    (0..=n).map(|i| plane.to_world(DVec2::from_angle(i as f64 / n as f64 * std::f64::consts::TAU) * radius)).collect()
}

fn project_sketch(s: &mut Session, p: &Params) -> Result<Value> {
    let to: Value = p.parse("to")?;
    // A construction plane target is {"plane": id}; the sketch command calls it "construction".
    let on = match to.get("plane").and_then(Value::as_u64) {
        Some(id) => json!({ "construction": id }),
        None => to.clone(),
    };
    let (plane, on_body) =
        plane_from(s, &Params::new(&on))?.ok_or_else(|| EngineError::NotAvailable("project onto a flat face or a plane".into()))?;
    let items: Vec<Value> = p.parse("items")?;
    let (mut edges, mut faces) = (Vec::new(), Vec::new());
    for v in items.iter().take(10_000) {
        if v.get("edge").is_some() {
            edges.push(v.clone());
        } else if v.get("face").is_some() {
            faces.push(v.clone());
        }
    }
    if edges.is_empty() && faces.is_empty() {
        return Err(EngineError::NotAvailable("pick edges or faces to project".into()));
    }
    let id = s.doc.alloc_id();
    let name = s.doc.next_sketch_name();
    s.doc.sketches.push(Sketch::new(id, name.clone(), plane, on_body));
    project(s, &Params::new(&json!({ "sketch": id.0, "edges": edges, "faces": faces })))?;
    s.selection.clear();
    Ok(json!({ "sketch": id.0, "name": name }))
}

/// A curve of another sketch that Project copied, as its step keeps it, so that a replay finds the curve again after the
/// sketch changed: the curve as it was, how many curves its sketch had, and what it became. A curve that's gone leaves its
/// last copy.
#[derive(serde::Serialize, serde::Deserialize)]
struct Projected {
    sketch: u64,
    entity: u32,
    was: SketchEntity,
    of: usize,
    copy: Vec<SketchEntity>,
}

/// Whether two curves are the same one in the same place.
fn same_curve(a: &SketchEntity, b: &SketchEntity) -> bool {
    if a == b {
        return true;
    }
    if std::mem::discriminant(a) != std::mem::discriminant(b) || matches!(a, SketchEntity::Text { .. }) {
        return false;
    }
    let (p, q) = (a.outline(), b.outline());
    p.len() == q.len() && p.iter().zip(&q).all(|(p, q)| p.distance(*q) < 1e-6)
}

/// Points a Project step about to be replayed at the other sketches' curves as they are now.
pub(crate) fn follow_projected(s: &Session, e: &mut shapecraft_doc::LogEntry) {
    let id = e.params.get("sketch").and_then(Value::as_u64).map(ItemId).or(e.active_sketch);
    let Some(to) = id.and_then(|id| s.doc.sketch(id)).map(|k| k.plane) else { return };
    let Some(curves) = e.params.get_mut("curves").and_then(Value::as_array_mut) else { return };
    for v in curves {
        let Ok(mut c) = serde_json::from_value::<Projected>(v.clone()) else { continue };
        let Some(from) = s.doc.sketch(ItemId(c.sketch)).filter(|k| Some(k.id) != id) else { continue };
        let kind = |e: &&SketchEntity| std::mem::discriminant(*e) == std::mem::discriminant(&c.was);
        let own = from.entities.get(c.entity as usize);
        let at = if own.is_some_and(|e| same_curve(e, &c.was)) {
            Some(c.entity as usize)
        } else {
            // Moved along the list by a deletion, or changed in its place.
            let edited = own.filter(|_| from.entities.len() >= c.of).filter(kind).map(|_| c.entity as usize);
            from.entities.iter().position(|e| same_curve(e, &c.was)).or(edited)
        };
        let Some((at, now)) = at.and_then(|i| Some((i, from.entities.get(i)?))) else { continue };
        let copy = shapecraft_doc::sketch_ops::flatten(now, crate::formats::plane_to_plane(&from.plane, &to));
        (c.entity, c.was, c.of, c.copy) = (at as u32, now.clone(), from.entities.len(), copy);
        if let Ok(now) = serde_json::to_value(&c) {
            *v = now;
        }
    }
}

/// The other sketches' curves a Project call names: `{"sketch": id, "entity": n}`, `"entities": [n]`, or all of them.
fn curves_named(s: &Session, v: &Value, out: &mut Vec<(ItemId, u32)>) -> Result<()> {
    let c = Params::new(v);
    let sketch = c.id("sketch")?;
    let count = s.doc.sketch(sketch).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", sketch.0)))?.entities.len();
    let list = match (c.has("entity"), c.has("entities")) {
        (true, _) => vec![c.f64("entity")? as u32],
        (_, true) => c.u32s("entities")?,
        _ => (0..count as u32).collect(),
    };
    if let Some(n) = list.iter().find(|n| **n as usize >= count) {
        return Err(EngineError::BadParams(format!("sketch {} has no curve {n}", sketch.0)));
    }
    for e in list {
        if !out.contains(&(sketch, e)) {
            out.push((sketch, e));
        }
        if out.len() > 10_000 {
            return Err(EngineError::BadParams("too many curves".into()));
        }
    }
    Ok(())
}

fn project(s: &mut Session, p: &Params) -> Result<Value> {
    let id = target_sketch(s, p)?;
    if p.bool_or("linked", false) {
        return project_linked(s, p, id);
    }
    let mut edges: Vec<(ItemId, u32)> = Vec::new();
    let mut faces: Vec<(ItemId, u32)> = Vec::new();
    let mut curves: Vec<(ItemId, u32)> = Vec::new();
    // What another sketch's curves came to when the step ran, for its replay.
    let mut copies: Vec<SketchEntity> = Vec::new();
    if p.has("edges") || p.has("faces") || p.has("curves") {
        for v in p.parse::<Vec<Value>>("edges").unwrap_or_default() {
            let e = Params::new(&v);
            edges.push((e.id("body")?, e.f64("edge")? as u32));
        }
        for v in p.parse::<Vec<Value>>("faces").unwrap_or_default() {
            let f = Params::new(&v);
            faces.push((f.id("body")?, f.f64("face")? as u32));
        }
        let named = if p.has("curves") { p.parse::<Vec<Value>>("curves")? } else { Vec::new() };
        for v in named {
            match serde_json::from_value::<Projected>(v.clone()) {
                Ok(c) if s.replaying => copies.extend(c.copy),
                _ => curves_named(s, &v, &mut curves)?,
            }
        }
        if curves.iter().any(|(sketch, _)| *sketch == id) {
            return Err(EngineError::BadParams("those curves are already in this sketch".into()));
        }
    } else {
        for pk in &s.selection {
            match *pk {
                Pick::Edge { body, edge } => edges.push((body, edge)),
                Pick::Face { body, face } => faces.push((body, face)),
                Pick::SketchEntity { sketch, entity } if sketch != id => curves.push((sketch, entity)),
                _ => {}
            }
        }
    }
    if edges.len() + faces.len() + curves.len() > 10_000 {
        return Err(EngineError::BadParams("too many edges".into()));
    }
    let picked = (edges.clone(), faces.clone());
    for (body, face) in faces {
        let b = s.doc.body(body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
        for e in s.kernel.face_edges(&b.shape, face)? {
            if !edges.contains(&(body, e)) {
                edges.push((body, e));
            }
        }
    }
    if edges.is_empty() && curves.is_empty() && copies.is_empty() && !s.replaying {
        return Err(EngineError::NotAvailable("select edges, faces or another sketch's curves to project".into()));
    }
    let target = s.doc.sketch(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let plane = target.plane;
    let mut made = Vec::new();
    for (body, edge) in edges {
        let b = s.doc.body(body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
        made.extend(edge_entity(&plane, s.kernel.edge_curve(&b.shape, edge)?));
    }
    made.extend(copies);
    // A curve copied before isn't copied again: the copy that's there is picked.
    let mut there: Vec<u32> = Vec::new();
    let mut kept: Vec<Projected> = Vec::new();
    for (sketch, entity) in curves {
        let from = s.doc.sketch(sketch).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", sketch.0)))?;
        let Some(was) = from.entities.get(entity as usize) else { continue };
        let copy = shapecraft_doc::sketch_ops::flatten(was, crate::formats::plane_to_plane(&from.plane, &plane));
        if copy.is_empty() {
            continue;
        }
        let same: Option<Vec<u32>> = copy.iter().map(|c| target.entities.iter().position(|e| same_curve(e, c)).map(|i| i as u32)).collect();
        if let Some(same) = same {
            there.extend(same);
            continue;
        }
        made.extend(copy.iter().cloned());
        kept.push(Projected { sketch: sketch.0, entity, was: was.clone(), of: from.entities.len(), copy });
    }
    if made.is_empty() && there.is_empty() && !s.replaying {
        return Err(EngineError::NotAvailable("that runs straight at the sketch, so there's no curve to copy".into()));
    }
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    if sketch.entities.len() + made.len() > 100_000 {
        return Err(EngineError::BadParams("sketch is full".into()));
    }
    let first = sketch.entities.len() as u32;
    let last = first + made.len() as u32;
    sketch.entities.extend(made);
    let entities: Vec<u32> = there.into_iter().chain(first..last).collect();
    s.selection = entities.iter().map(|&entity| Pick::SketchEntity { sketch: id, entity }).collect();
    if !kept.is_empty() && !s.replaying {
        let (edges, faces) = picked;
        let mut logged = p.all().as_object().cloned().unwrap_or_default();
        logged.insert("edges".into(), edges.iter().map(|(b, e)| json!({ "body": b.0, "edge": e })).collect());
        logged.insert("faces".into(), faces.iter().map(|(b, f)| json!({ "body": b.0, "face": f })).collect());
        logged.insert("curves".into(), json!(kept));
        s.log_params = Some(Value::Object(logged));
    }
    Ok(json!({ "sketch": id.0, "entities": entities }))
}

/// A body's side off the sketch's plane brought in as a linked line, or the one there is: its number.
fn project_linked(s: &mut Session, p: &Params, id: ItemId) -> Result<Value> {
    let refuse = |why: &str| EngineError::NotAvailable(why.into());
    if p.parse::<Vec<Value>>("faces").is_ok_and(|f| !f.is_empty()) {
        return Err(refuse("a linked projection takes one edge, not a face"));
    }
    let edges: Vec<Value> = p.parse("edges")?;
    let [edge] = edges.as_slice() else { return Err(refuse("a linked projection takes one edge")) };
    let e = Params::new(edge);
    let (body, edge) = (e.id("body")?, e.f64("edge")?);
    // (A whole number from 0 up, so the cast keeps it.)
    let whole = Some(edge).filter(|n| n.is_finite() && *n >= 0.0 && n.fract() == 0.0 && *n < 1e15).map(|n| n as u64);
    let edge = whole.and_then(|n| u32::try_from(n).ok()).ok_or_else(|| EngineError::BadParams("'edge' must be an edge number".into()))?;
    if !s.replaying && !crate::links::off_plane(s, id, body, edge) {
        return Err(refuse("pick a body edge off the sketch's plane"));
    }
    let line = crate::links::linked_line(s, p, id, body, edge, None)?;
    if !s.replaying {
        crate::links::record_projected(s, p, id, line);
    }
    Ok(json!({ "sketch": id.0, "entity": line }))
}
