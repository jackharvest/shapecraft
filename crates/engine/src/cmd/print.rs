//! The Print workspace's commands: check bodies for printing, find the best way down, set a body's print pose, cut
//! teardrop holes, chamfer the base, make a fit-test coupon, snap colours to real spools, list printers and spools.

use glam::{DQuat, DVec3};
use serde_json::{Value, json};

use super::{CommandSpec, model};
use crate::print::{self, analysis, mesh::PMesh, orient, printers, spools};
use crate::{EngineError, Params, Result, Session};
use shapecraft_doc::{ItemId, Pick};

fn has_bodies(s: &Session) -> bool {
    !s.doc.bodies.is_empty()
}

fn has_exact_bodies(s: &Session) -> bool {
    s.doc.bodies.iter().any(|b| !b.is_mesh())
}

pub(super) fn commands() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "print_check",
            label: "Check for Printing",
            menu: "Print/Check for Printing",
            shortcut: None,
            help: "How bodies will print in their print pose: overhangs, bridges, islands, thin walls, narrow gaps, clearances between parts, the plate, filament",
            params: r#"{"items": [ids]? (default: the selected bodies, else every visible one), "printer": id? (print_printers; default bambu-h2s), "size": [x, y, z]? (a custom printer), "overhang": 45 (degrees from vertical), "bridge": 15 (mm), "wall": 0.8, "gap": 0.2, "layer": 0.2, "density": 1.24 (g/cm³), "price": 20 (per kg), "infill": 0.15, "walls": 2}"#,
            modifies: false,
            enabled: has_bodies,
            run: check,
        },
        CommandSpec {
            id: "print_orient",
            label: "Find Print Orientation",
            menu: "Print/Find Print Orientation",
            shortcut: None,
            help: "The best ways to lay a body on the plate (least support, low, steady), best first",
            params: r#"{"body": id (default: the selected body), "keep": 5, "overhang": 45, "printer": id?}"#,
            modifies: false,
            enabled: has_bodies,
            run: orient_cmd,
        },
        CommandSpec {
            id: "print_pose",
            label: "Print Orientation",
            menu: "Print/Print Orientation",
            shortcut: None,
            help: "Lay a body on the plate another way for printing (the model itself doesn't turn)",
            params: r#"{"items": [ids]? (default: the selected bodies), "down": [x, y, z] (the model direction that faces the plate) | "quat": [x, y, z, w] | "reset": true}"#,
            modifies: true,
            enabled: has_bodies,
            run: pose_cmd,
        },
        CommandSpec {
            id: "print_teardrop",
            label: "Teardrop Hole",
            menu: "Print/Teardrop Hole",
            shortcut: None,
            help: "Give a round hole on its side a pointed (or flat) roof so it prints without support",
            params: r#"{"body": id, "face": n (the hole's wall; default: the selected face), "flat": false, "all": false (every side hole of the body at least "min_radius" mm, default 1.5)}"#,
            modifies: true,
            enabled: has_exact_bodies,
            run: teardrop_cmd,
        },
        CommandSpec {
            id: "print_base_chamfer",
            label: "Base Chamfer",
            menu: "Print/Base Chamfer",
            shortcut: None,
            help: "Bevel the edges on the plate so the squashed first layer doesn't bulge out (elephant's foot)",
            params: r#"{"body": id (default: the selected body), "distance": 0.4}"#,
            modifies: true,
            enabled: has_exact_bodies,
            run: base_chamfer,
        },
        CommandSpec {
            id: "print_fit_test",
            label: "Fit Test",
            menu: "Print/Fit Test",
            shortcut: None,
            help: "A test bar with a hole per clearance and a peg, to find which clearance your printer needs",
            params: r#"{"diameter": 8, "clearances": [0.1, 0.15, 0.2, 0.25, 0.3, 0.4]}"#,
            modifies: true,
            enabled: |_| true,
            run: fit_test,
        },
        CommandSpec {
            id: "print_snap_colors",
            label: "Snap Colors to Spools",
            menu: "Print/Snap Colors to Spools",
            shortcut: None,
            help: "Change body and face colours that are slightly off a real filament to that filament's colour",
            params: r#"{"items": [ids]? (default: the selected bodies, else every body), "within": 12 (ΔE: colours further off stay), "colors": [[r,g,b], …]? (only these colours)}"#,
            modifies: true,
            enabled: has_bodies,
            run: snap_colors,
        },
        CommandSpec {
            id: "print_printers",
            label: "Printers",
            menu: "",
            shortcut: None,
            help: "The printers the Print workspace knows, with their build volumes",
            params: "{}",
            modifies: false,
            enabled: |_| true,
            run: |_, _| Ok(json!(printers::PRINTERS)),
        },
        CommandSpec {
            id: "print_spools",
            label: "Spool Colors",
            menu: "",
            shortcut: None,
            help: "Real filament colours, or the nearest one to a colour",
            params: r#"{"color": [r,g,b]? (0–1: the nearest spool and how far off it is)}"#,
            modifies: false,
            enabled: |_| true,
            run: |_, p| {
                if p.has("color") {
                    let c = color_param(p, "color")?;
                    let (sp, d) = spools::nearest(c);
                    return Ok(json!({ "spool": sp, "label": sp.label(), "hex": sp.hex(), "delta_e": d }));
                }
                Ok(json!(spools::SPOOLS))
            },
        },
    ]
}

fn color_param(p: &Params, key: &str) -> Result<[f32; 3]> {
    let c: [f32; 3] = p.parse(key)?;
    if !c.iter().all(|v| v.is_finite()) {
        return Err(EngineError::BadParams(format!("{key} must be finite")));
    }
    Ok(c.map(|v| v.clamp(0.0, 1.0)))
}

/// The limits from params (printer, sizes) over the defaults.
pub fn limits(p: &Params) -> Result<analysis::Limits> {
    let printer = printers::resolve(p.opt_str("printer").unwrap_or(printers::DEFAULT), [0.0; 3]);
    let mut lim = analysis::Limits { bed: printer.size, nozzle: printer.nozzle, ..Default::default() };
    if p.has("size") {
        let v = p.vec3("size")?;
        lim.bed = [v.x, v.y, v.z];
    }
    lim.overhang = p.f64_or("overhang", lim.overhang)?;
    lim.bridge = p.f64_or("bridge", lim.bridge)?;
    lim.wall = p.f64_or("wall", lim.wall)?;
    lim.gap = p.f64_or("gap", lim.gap)?;
    lim.layer = p.f64_or("layer", lim.layer)?;
    Ok(lim.sanitized())
}

fn chosen(s: &Session, p: &Params) -> Result<Vec<ItemId>> {
    let ids = if p.has("items") {
        p.ids("items")?
    } else {
        let mut v: Vec<ItemId> = Vec::new();
        for b in s.selection.iter().filter_map(Pick::body) {
            if !v.contains(&b) {
                v.push(b);
            }
        }
        if v.is_empty() {
            v = s.doc.bodies.iter().filter(|b| s.doc.item_shown(b.id)).map(|b| b.id).collect();
        }
        v
    };
    for id in &ids {
        s.doc.body(*id).ok_or_else(|| EngineError::BadParams(format!("no body {}", id.0)))?;
    }
    if ids.is_empty() {
        return Err(EngineError::NotAvailable("there are no bodies to check".into()));
    }
    Ok(ids)
}

fn one_body(s: &Session, p: &Params) -> Result<ItemId> {
    if p.has("body") {
        let id = p.id("body")?;
        s.doc.body(id).ok_or_else(|| EngineError::BadParams(format!("no body {}", id.0)))?;
        return Ok(id);
    }
    s.selection.iter().find_map(Pick::body).ok_or_else(|| EngineError::NotAvailable("select a body".into()))
}

fn v3(v: DVec3) -> [f64; 3] {
    let r = |x: f64| (x * 1000.0).round() / 1000.0;
    [r(v.x), r(v.y), r(v.z)]
}

fn check(s: &mut Session, p: &Params) -> Result<Value> {
    let ids = chosen(s, p)?;
    let lim = limits(p)?;
    let (density, price) = (p.f64_or("density", 1.24)?, p.f64_or("price", 20.0)?);
    let (infill, walls) = (p.f64_or("infill", 0.15)?, p.f64_or("walls", 2.0)?);
    if ![density, price, infill, walls].iter().all(|v| v.is_finite() && *v >= 0.0) {
        return Err(EngineError::BadParams("density, price, infill and walls must be zero or more".into()));
    }
    let mut bodies = Vec::new();
    let mut models = Vec::new();
    for id in &ids {
        let Some(b) = s.doc.body(*id) else { continue };
        let pm = PMesh::new(&b.mesh, s.doc.print.pose(*id));
        let f = analysis::analyze(&pm, &lim);
        let e = analysis::estimate(&f, &lim, density, price, infill, walls);
        let holes = print::side_holes(s, *id, 1.5)?;
        bodies.push(json!({
            "body": id.0,
            "name": b.name,
            "posed": s.doc.print.has_pose(*id),
            "size": v3(f.hi - f.lo),
            "fits": f.fits,
            "turn_to_fit": f.turn_to_fit,
            "support_area": f.support_area.round(),
            "support_volume": f.support_volume.round(),
            "steep_triangles": f.steep.len(),
            "contact_area": f.contact_area.round(),
            "bridges": f.spans.iter().filter(|x| x.kind == analysis::SpanKind::Bridge).map(|x| json!({"length": (x.length * 10.0).round() / 10.0, "at": v3(x.center), "too_long": x.length > lim.bridge})).collect::<Vec<_>>(),
            "ledges": f.spans.iter().filter(|x| x.kind == analysis::SpanKind::Ledge).map(|x| json!({"length": (x.length * 10.0).round() / 10.0, "at": v3(x.center)})).collect::<Vec<_>>(),
            "islands": f.islands.iter().map(|q| v3(*q)).collect::<Vec<_>>(),
            "thin_walls": f.thin.len(),
            "thinnest": f.thin.iter().map(|x| x.1).fold(f64::INFINITY, f64::min).min(1e9),
            "narrow_gaps": f.narrow.len(),
            "side_holes": holes.iter().map(|h| json!({"face": h.face, "radius": (h.radius * 100.0).round() / 100.0})).collect::<Vec<_>>(),
            "volume": f.volume.round(),
            "grams": (e.grams * 10.0).round() / 10.0,
            "meters": (e.meters * 100.0).round() / 100.0,
            "cost": (e.cost * 100.0).round() / 100.0,
            "minutes": e.minutes.round(),
        }));
        models.push(PMesh::new(&b.mesh, DQuat::IDENTITY));
    }
    let clear: Vec<Value> = analysis::clearances(&models, lim.gap.max(0.05), 1.0)
        .into_iter()
        .filter(|c| c.overlap || c.min < lim.gap)
        .map(|c| json!({ "a": ids[c.a].0, "b": ids[c.b].0, "min_gap": (c.min * 1000.0).round() / 1000.0, "overlap": c.overlap }))
        .collect();
    Ok(json!({ "bodies": bodies, "clearances": clear, "limits": lim }))
}

fn orient_cmd(s: &mut Session, p: &Params) -> Result<Value> {
    let id = one_body(s, p)?;
    let lim = limits(p)?;
    let keep = p.f64_or("keep", 5.0)?.clamp(1.0, 20.0) as usize;
    let b = s.doc.body(id).ok_or_else(|| EngineError::BadParams(format!("no body {}", id.0)))?;
    let pm = PMesh::new(&b.mesh, DQuat::IDENTITY);
    let poses = orient::best_poses(&pm, &lim, keep);
    let as_modelled = orient::score(
        &pm,
        DVec3::NEG_Z,
        lim.overhang.to_radians().sin(),
        &lim,
        pm.surface().max(1e-9),
        (pm.hi - pm.lo).length().max(1e-9),
        1,
    );
    Ok(json!({ "body": id.0, "poses": poses, "as_modelled": as_modelled }))
}

fn pose_cmd(s: &mut Session, p: &Params) -> Result<Value> {
    let ids = if p.has("items") { p.ids("items")? } else { chosen(s, p)? };
    let q = if p.bool_or("reset", false) {
        DQuat::IDENTITY
    } else if p.has("quat") {
        let q: [f64; 4] = p.parse("quat")?;
        let q = DQuat::from_xyzw(q[0], q[1], q[2], q[3]);
        if !q.is_finite() || q.length_squared() < 1e-12 {
            return Err(EngineError::BadParams("quat must be a finite, non-zero rotation".into()));
        }
        q.normalize()
    } else {
        let d = p.vec3("down")?;
        if !d.is_finite() || d.length_squared() < 1e-18 {
            return Err(EngineError::BadParams("down must be a finite, non-zero direction".into()));
        }
        print::pose_for(d)
    };
    for id in &ids {
        s.doc.body(*id).ok_or_else(|| EngineError::BadParams(format!("no body {}", id.0)))?;
        s.doc.print.set_pose(*id, q);
    }
    Ok(json!({ "posed": ids.len(), "quat": [q.x, q.y, q.z, q.w] }))
}

fn teardrop_cmd(s: &mut Session, p: &Params) -> Result<Value> {
    let flat = p.bool_or("flat", false);
    let (body, faces) = if p.bool_or("all", false) {
        let body = one_body(s, p)?;
        let min_r = p.f64_or("min_radius", 1.5)?;
        (body, print::side_holes(s, body, if min_r.is_finite() { min_r.max(0.0) } else { 1.5 })?.into_iter().map(|h| h.face).collect())
    } else if p.has("face") {
        (one_body(s, p)?, vec![p.parse::<u32>("face")?])
    } else {
        match s.selection.iter().find_map(|k| match k {
            Pick::Face { body, face } => Some((*body, *face)),
            _ => None,
        }) {
            Some((b, f)) => (b, vec![f]),
            None => return Err(EngineError::NotAvailable("select a round hole's wall".into())),
        }
    };
    if faces.is_empty() {
        return Err(EngineError::NotAvailable("no round holes lie on their side here".into()));
    }
    // Each cut changes the face numbers, so the holes are found again by where they are.
    let holes: Vec<print::SideHole> = print::side_holes(s, body, 0.0)?.into_iter().filter(|h| faces.contains(&h.face)).collect();
    if holes.is_empty() {
        let shape = print::teardrop(s, body, faces[0], flat)?;
        model::set_body_shape(s, body, shape)?;
        s.selection.clear();
        return Ok(json!({ "body": body.0, "holes": 1 }));
    }
    let mut done = 0;
    for h in &holes {
        let now = print::side_holes(s, body, 0.0)?;
        let Some(face) = now.iter().find(|x| (x.center - h.center).length() < 1e-3 && (x.radius - h.radius).abs() < 1e-3).map(|x| x.face)
        else {
            continue;
        };
        let shape = print::teardrop(s, body, face, flat)?;
        model::set_body_shape(s, body, shape)?;
        done += 1;
    }
    s.selection.clear();
    Ok(json!({ "body": body.0, "holes": done }))
}

fn base_chamfer(s: &mut Session, p: &Params) -> Result<Value> {
    let body = one_body(s, p)?;
    let d = p.f64_or("distance", 0.4)?;
    if !(d.is_finite() && d > 0.0 && d < 100.0) {
        return Err(EngineError::BadParams("the distance must be more than 0 mm".into()));
    }
    let b = s.doc.body(body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
    if b.is_mesh() {
        return Err(EngineError::NotAvailable("a mesh body's edges can't be chamfered".into()));
    }
    let edges = print::base_edges(s, body)?;
    if edges.is_empty() {
        return Err(EngineError::NotAvailable(format!("{} has no edges on the plate", b.name)));
    }
    let shape = s.kernel.chamfer_edges(&b.shape, &edges, d)?;
    model::set_body_shape(s, body, shape)?;
    s.selection.clear();
    Ok(json!({ "body": body.0, "edges": edges.len() }))
}

fn fit_test(s: &mut Session, p: &Params) -> Result<Value> {
    let d = p.f64_or("diameter", 8.0)?;
    if !(d.is_finite() && (1.0..=100.0).contains(&d)) {
        return Err(EngineError::BadParams("the diameter must be 1 to 100 mm".into()));
    }
    let clear: Vec<f64> = if p.has("clearances") { p.parse("clearances")? } else { vec![0.1, 0.15, 0.2, 0.25, 0.3, 0.4] };
    if clear.is_empty() || clear.len() > 12 || !clear.iter().all(|c| c.is_finite() && (0.0..=5.0).contains(c)) {
        return Err(EngineError::BadParams("give 1 to 12 clearances of 0 to 5 mm".into()));
    }
    let mut clear = clear;
    clear.sort_by(f64::total_cmp);
    let (bar, peg) = print::fit_test(s, d, &clear)?;
    let a = model::add_result(s, bar, false)?;
    let b = model::add_result(s, peg, false)?;
    let names = (format!("Fit Test {}", clear.iter().map(|c| format!("{c}")).collect::<Vec<_>>().join("-")), format!("Fit Test Peg {d}"));
    if let Some(x) = s.doc.body_mut(a) {
        x.name = names.0;
    }
    if let Some(x) = s.doc.body_mut(b) {
        x.name = names.1;
    }
    Ok(json!({ "bodies": [a.0, b.0], "clearances": clear }))
}

fn snap_colors(s: &mut Session, p: &Params) -> Result<Value> {
    let within = p.f64_or("within", spools::SLIGHTLY_OFF)?;
    let only: Option<Vec<[f32; 3]>> = if p.has("colors") { Some(p.parse("colors")?) } else { None };
    let ids = if p.has("items") {
        p.ids("items")?
    } else {
        let sel: Vec<ItemId> = s.selection.iter().filter_map(Pick::body).collect();
        if sel.is_empty() { s.doc.bodies.iter().map(|b| b.id).collect() } else { sel }
    };
    let wanted = |c: [f32; 3]| only.as_ref().is_none_or(|l| l.iter().any(|o| spools::delta_e(*o, c) < 0.5));
    let snap = |c: [f32; 3]| {
        let (sp, d) = spools::nearest(c);
        (d > spools::EXACT && d <= within && wanted(c)).then(|| sp.color())
    };
    let mut changed = 0;
    for id in ids {
        let Some(b) = s.doc.body_mut(id) else { continue };
        if let Some(a) = b.appearance.as_mut()
            && let Some(c) = snap(a.color)
        {
            a.color = c;
            changed += 1;
        }
        for (_, c) in b.face_colors.iter_mut() {
            if let Some(n) = snap(*c) {
                *c = n;
                changed += 1;
            }
        }
    }
    Ok(json!({ "changed": changed }))
}
