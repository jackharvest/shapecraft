//! Collada (`.dae`) meshes: every geometry the visual scene places (node matrices, translate/rotate/scale, nested
//! and library nodes), coloured from its material's diffuse color. The file's unit and up axis are taken into
//! account; parts come out Z-up millimetres.

use std::collections::HashMap;

use glam::{DMat4, DVec3};
use roxmltree::{Document, Node};

use super::threemf::Part;

const MOST_TRIANGLES: usize = 20_000_000;
const MOST_DEPTH: usize = 64;

fn nums(text: Option<&str>) -> Vec<f64> {
    // Some exporters write the decimal point as a comma ("1,45").
    text.unwrap_or_default().split_ascii_whitespace().filter_map(|w| w.parse().ok().or_else(|| w.replace(',', ".").parse().ok())).collect()
}

fn kid<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(name))
}

fn kids<'a, 'i: 'a>(n: Node<'a, 'i>, name: &'a str) -> impl Iterator<Item = Node<'a, 'i>> + 'a {
    n.children().filter(move |c| c.has_tag_name(name))
}

fn url(n: Node, attr: &str) -> Option<String> {
    n.attribute(attr).map(|u| u.trim_start_matches('#').to_string())
}

struct Mesh {
    points: Vec<DVec3>,
    tris: Vec<[u32; 3]>,
}

/// One `<geometry>`'s triangles (triangles, polylist, polygons, trifans, tristrips).
fn mesh(g: Node, sources: &HashMap<String, Vec<f64>>) -> Option<Mesh> {
    let m = kid(g, "mesh")?;
    let verts = kid(m, "vertices")?;
    let pos_src = kids(verts, "input").find(|i| i.attribute("semantic") == Some("POSITION")).and_then(|i| url(i, "source"))?;
    let raw = sources.get(&pos_src)?;
    let points: Vec<DVec3> = raw.as_chunks::<3>().0.iter().map(|p| DVec3::new(p[0], p[1], p[2])).collect();
    let n = points.len() as u32;
    let mut tris = Vec::new();
    for prim in m.children().filter(|c| c.is_element()) {
        let kind = prim.tag_name().name();
        if !matches!(kind, "triangles" | "polylist" | "polygons" | "trifans" | "tristrips") {
            continue;
        }
        let inputs: Vec<Node> = kids(prim, "input").collect();
        let stride = inputs.iter().filter_map(|i| i.attribute("offset")?.parse::<usize>().ok()).max().map_or(1, |m| m + 1);
        let off = inputs
            .iter()
            .find(|i| i.attribute("semantic") == Some("VERTEX"))
            .and_then(|i| i.attribute("offset")?.parse().ok())
            .unwrap_or(0usize);
        let corners = |p: &[f64]| -> Vec<u32> { p.chunks(stride).filter_map(|c| c.get(off)).map(|v| *v as u32).collect() };
        let mut polys: Vec<Vec<u32>> = Vec::new();
        match kind {
            "triangles" => {
                let c = corners(&nums(kid(prim, "p").and_then(|p| p.text())));
                polys.extend(c.as_chunks::<3>().0.iter().map(|t| t.to_vec()));
            }
            "polylist" => {
                let c = corners(&nums(kid(prim, "p").and_then(|p| p.text())));
                let mut at = 0;
                for k in nums(kid(prim, "vcount").and_then(|v| v.text())) {
                    let k = k as usize;
                    if let Some(p) = c.get(at..at + k) {
                        polys.push(p.to_vec());
                    }
                    at += k;
                }
            }
            "polygons" | "trifans" => polys.extend(kids(prim, "p").map(|p| corners(&nums(p.text())))),
            _ => {
                for p in kids(prim, "p") {
                    let c = corners(&nums(p.text()));
                    for (k, w) in c.windows(3).enumerate() {
                        polys.push(if k % 2 == 0 { w.to_vec() } else { vec![w[1], w[0], w[2]] });
                    }
                }
            }
        }
        for p in polys {
            for k in 1..p.len().saturating_sub(1) {
                let t = [p[0], p[k], p[k + 1]];
                if t.iter().all(|v| *v < n) {
                    tris.push(t);
                }
            }
        }
    }
    Some(Mesh { points, tris })
}

/// A node's own transform: its matrix / translate / rotate / scale elements in order.
fn transform(n: Node) -> DMat4 {
    let mut m = DMat4::IDENTITY;
    for c in n.children().filter(|c| c.is_element()) {
        let v = nums(c.text());
        m *= match (c.tag_name().name(), v.as_slice()) {
            ("matrix", v) if v.len() == 16 => {
                // Row-major in the file.
                DMat4::from_cols_array(&[
                    v[0], v[4], v[8], v[12], v[1], v[5], v[9], v[13], v[2], v[6], v[10], v[14], v[3], v[7], v[11], v[15],
                ])
            }
            ("translate", [x, y, z]) => DMat4::from_translation(DVec3::new(*x, *y, *z)),
            ("rotate", [x, y, z, a]) => {
                let axis = DVec3::new(*x, *y, *z);
                if axis.length_squared() > 1e-12 { DMat4::from_axis_angle(axis.normalize(), a.to_radians()) } else { DMat4::IDENTITY }
            }
            ("scale", [x, y, z]) => DMat4::from_scale(DVec3::new(*x, *y, *z)),
            _ => DMat4::IDENTITY,
        };
    }
    m
}

/// Reads a `.dae`.
pub fn read_dae(bytes: &[u8]) -> Result<Vec<Part>, String> {
    let wide: String;
    let text = match bytes {
        // UTF-16 with its byte-order mark.
        [0xFF, 0xFE, rest @ ..] | [0xFE, 0xFF, rest @ ..] => {
            let le = bytes[0] == 0xFF;
            let units: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
                .collect();
            wide = String::from_utf16_lossy(&units);
            wide.as_str()
        }
        [0xEF, 0xBB, 0xBF, rest @ ..] => std::str::from_utf8(rest).map_err(|_| "the Collada file isn't text")?,
        _ => std::str::from_utf8(bytes).map_err(|_| "the Collada file isn't text")?,
    };
    let opts = roxmltree::ParsingOptions { allow_dtd: true, nodes_limit: u32::MAX };
    let doc = Document::parse_with_options(text, opts).map_err(|e| format!("the Collada file is damaged ({e})"))?;
    let root = doc.root_element();
    if !root.has_tag_name("COLLADA") {
        return Err("this isn't a Collada file".into());
    }
    let asset = kid(root, "asset");
    let meter =
        asset.and_then(|a| kid(a, "unit")).and_then(|u| nums(u.attribute("meter")).first().copied()).filter(|m| *m > 0.0).unwrap_or(1.0);
    let up = asset.and_then(|a| kid(a, "up_axis")).and_then(|u| u.text()).unwrap_or("Y_UP").trim().to_string();
    let axes = match up.as_str() {
        "Z_UP" => DMat4::IDENTITY,
        "X_UP" => DMat4::from_rotation_y(-std::f64::consts::FRAC_PI_2),
        _ => DMat4::from_rotation_x(std::f64::consts::FRAC_PI_2),
    };
    let to_ours = DMat4::from_scale(DVec3::splat(meter * 1000.0)) * axes;

    let by_id: HashMap<&str, Node> = root.descendants().filter_map(|n| Some((n.attribute("id")?, n))).collect();
    let sources: HashMap<String, Vec<f64>> = root
        .descendants()
        .filter(|n| n.has_tag_name("source"))
        .filter_map(|s| Some((s.attribute("id")?.to_string(), nums(kid(s, "float_array")?.text()))))
        .collect();
    // material id → diffuse color (material → effect → profile_COMMON → technique → diffuse → color).
    let diffuse = |mat: &str| -> Option<[f32; 3]> {
        let effect = by_id.get(mat).and_then(|m| kid(*m, "instance_effect")).and_then(|e| url(e, "url"))?;
        let e = by_id.get(effect.as_str())?;
        let d = e.descendants().find(|n| n.has_tag_name("diffuse"))?;
        let c = nums(kid(d, "color")?.text());
        (c.len() >= 3).then(|| [c[0] as f32, c[1] as f32, c[2] as f32])
    };

    let scene = kid(root, "scene").and_then(|s| kid(s, "instance_visual_scene")).and_then(|i| url(i, "url"));
    let vs = scene
        .and_then(|s| by_id.get(s.as_str()).copied())
        .or_else(|| root.descendants().find(|n| n.has_tag_name("visual_scene")))
        .ok_or("the Collada file has no scene")?;

    let mut parts = Vec::new();
    let mut triangles = 0;
    let mut cache: HashMap<String, Option<Mesh>> = HashMap::new();
    let mut stack: Vec<(Node, DMat4, usize)> = kids(vs, "node").map(|n| (n, to_ours, 0)).collect();
    while let Some((node, parent, depth)) = stack.pop() {
        if depth > MOST_DEPTH {
            continue;
        }
        let at = parent * transform(node);
        for c in kids(node, "node") {
            stack.push((c, at, depth + 1));
        }
        for i in kids(node, "instance_node") {
            if let Some(n) = url(i, "url").and_then(|u| by_id.get(u.as_str()).copied()) {
                stack.push((n, at, depth + 1));
            }
        }
        // A skinned mesh is placed through its controller (`<skin source="#geometry">`), in its bind pose.
        let placed = kids(node, "instance_geometry").filter_map(|ig| Some((ig, url(ig, "url")?))).chain(
            kids(node, "instance_controller").filter_map(|ic| {
                let c = by_id.get(url(ic, "url")?.as_str())?;
                let skin = c.descendants().find(|n| n.has_tag_name("skin") || n.has_tag_name("morph"))?;
                Some((ic, url(skin, "source")?))
            }),
        );
        let placed: Vec<(Node, String)> = placed.collect();
        for (ig, gid) in placed {
            let m = cache.entry(gid.clone()).or_insert_with(|| by_id.get(gid.as_str()).and_then(|g| mesh(*g, &sources)));
            let Some(m) = m else { continue };
            if m.tris.is_empty() {
                continue;
            }
            triangles += m.tris.len();
            if triangles > MOST_TRIANGLES {
                return Err("the file has too many triangles (20 million at most)".into());
            }
            let flip = at.determinant() < 0.0;
            let points: Vec<DVec3> = m.points.iter().map(|p| at.transform_point3(*p)).collect();
            if points.iter().any(|p| !p.is_finite()) {
                return Err("the Collada file has points that aren't numbers".into());
            }
            let tris = m.tris.iter().map(|t| if flip { [t[0], t[2], t[1]] } else { *t }).collect();
            let mat = ig.descendants().find(|n| n.has_tag_name("instance_material")).and_then(|m| url(m, "target"));
            let name = node.attribute("name").or(node.attribute("id")).map(str::to_string);
            parts.push(Part { name, color: mat.and_then(|m| diffuse(&m)), points, triangles: tris });
        }
    }
    if parts.is_empty() {
        return Err("the Collada file has no meshes".into());
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_placed_triangle() {
        let dae = r##"<?xml version="1.0"?>
<COLLADA xmlns="http://www.collada.org/2005/11/COLLADASchema" version="1.4.1">
  <asset><unit meter="0.01"/><up_axis>Z_UP</up_axis></asset>
  <library_geometries><geometry id="g"><mesh>
    <source id="p"><float_array count="9">0 0 0 1 0 0 0 1 0</float_array></source>
    <vertices id="v"><input semantic="POSITION" source="#p"/></vertices>
    <triangles count="1"><input semantic="VERTEX" source="#v" offset="0"/><p>0 1 2</p></triangles>
  </mesh></geometry></library_geometries>
  <library_visual_scenes><visual_scene id="s"><node name="Tri"><translate>5 0 0</translate>
    <instance_geometry url="#g"/></node></visual_scene></library_visual_scenes>
  <scene><instance_visual_scene url="#s"/></scene>
</COLLADA>"##;
        let p = read_dae(dae.as_bytes()).unwrap();
        assert_eq!(p[0].name.as_deref(), Some("Tri"));
        // cm → mm; translated 5 cm.
        assert!((p[0].points[1] - DVec3::new(60.0, 0.0, 0.0)).length() < 1e-9);
    }
}
