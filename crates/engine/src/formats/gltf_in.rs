//! glTF 2.0 meshes (binary `.glb` or `.gltf` with its buffers beside it or inside it as `data:` addresses): every
//! triangle mesh the default scene places, with its node transforms, as one part per mesh placement, coloured from
//! its material. glTF is Y-up metres; parts come out Z-up millimetres (the inverse of what our GLB export does).

use std::path::Path;

use glam::{DMat4, DQuat, DVec3};
use serde_json::Value;

use super::threemf::Part;

/// Most triangles read from one file (a scanned museum piece is a few million).
const MOST_TRIANGLES: usize = 20_000_000;
/// Deepest node tree followed (a loop in a broken file stops here).
const MOST_DEPTH: usize = 64;

/// Reads a `.glb` or `.gltf`; `dir` is where a `.gltf`'s separate buffers are.
pub fn read_gltf(bytes: &[u8], dir: Option<&Path>) -> Result<Vec<Part>, String> {
    let (mut doc, glb_bin) = if bytes.get(..4) == Some(b"glTF") { split_glb(bytes)? } else { (parse_json(bytes)?, Vec::new()) };
    let mut buffers: Vec<Vec<u8>> = doc["buffers"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, b)| {
            // A meshopt file's fallback buffer may hold nothing: its views are unpacked from the compressed ones.
            let fallback = ["EXT_meshopt_compression", "KHR_meshopt_compression"]
                .iter()
                .any(|e| b["extensions"][e]["fallback"].as_bool() == Some(true));
            if fallback && b["uri"].is_null() && i > 0 { Ok(Vec::new()) } else { buffer(b, i, &glb_bin, dir) }
        })
        .collect::<Result<_, _>>()?;
    unpack_meshopt(&mut doc, &mut buffers)?;
    let used = |list: &str| doc[list].as_array().into_iter().flatten();
    let reader = Reader { doc: &doc, buffers: &buffers };
    let scene = doc["scene"].as_u64().unwrap_or(0) as usize;
    let roots: Vec<usize> = match doc["scenes"].get(scene).and_then(|s| s["nodes"].as_array()) {
        Some(n) => n.iter().filter_map(Value::as_u64).map(|n| n as usize).collect(),
        // No scene: every node no other node holds.
        None => {
            let held: std::collections::HashSet<u64> =
                used("nodes").flat_map(|n| n["children"].as_array().into_iter().flatten().filter_map(Value::as_u64)).collect();
            (0..used("nodes").count()).filter(|i| !held.contains(&(*i as u64))).collect()
        }
    };
    // Y-up metres → Z-up millimetres.
    let to_ours = DMat4::from_scale(DVec3::splat(1000.0)) * DMat4::from_rotation_x(std::f64::consts::FRAC_PI_2);
    let mut parts = Vec::new();
    let mut triangles = 0;
    let mut stack: Vec<(usize, DMat4, usize)> = roots.into_iter().map(|n| (n, to_ours, 0)).collect();
    while let Some((n, parent, depth)) = stack.pop() {
        let node = &doc["nodes"][n];
        if node.is_null() || depth > MOST_DEPTH {
            continue;
        }
        let at = parent * local(node);
        if let Some(m) = node["mesh"].as_u64() {
            let name = node["name"].as_str().or(doc["meshes"][m as usize]["name"].as_str()).map(str::to_string);
            let (part, n_tris) = reader.mesh(m as usize, at, name)?;
            triangles += n_tris;
            if triangles > MOST_TRIANGLES {
                return Err("the file has too many triangles (20 million at most)".into());
            }
            parts.extend(part);
        }
        for c in node["children"].as_array().into_iter().flatten().filter_map(Value::as_u64) {
            stack.push((c as usize, at, depth + 1));
        }
    }
    if parts.is_empty() {
        return Err("the glTF file has no triangle meshes in it".into());
    }
    Ok(parts)
}

/// Unpacks every meshopt-compressed buffer view (EXT/KHR_meshopt_compression) into a buffer of its own and points
/// the view at it, so the rest of the reader sees plain data.
fn unpack_meshopt(doc: &mut Value, buffers: &mut Vec<Vec<u8>>) -> Result<(), String> {
    let bad = || "the glTF file's meshopt-compressed data is damaged".to_string();
    let n = doc["bufferViews"].as_array().map_or(0, Vec::len);
    for v in 0..n {
        let view = &doc["bufferViews"][v];
        let Some(ext) =
            ["EXT_meshopt_compression", "KHR_meshopt_compression"].iter().map(|e| &view["extensions"][e]).find(|e| e.is_object())
        else {
            continue;
        };
        let buf = buffers.get(ext["buffer"].as_u64().ok_or_else(bad)? as usize).ok_or_else(bad)?;
        let start = ext["byteOffset"].as_u64().unwrap_or(0) as usize;
        let len = ext["byteLength"].as_u64().ok_or_else(bad)? as usize;
        let src = buf.get(start..start.checked_add(len).ok_or_else(bad)?).ok_or_else(bad)?;
        let stride = ext["byteStride"].as_u64().ok_or_else(bad)? as usize;
        let count = ext["count"].as_u64().ok_or_else(bad)? as usize;
        if stride == 0 || stride > 256 || count.checked_mul(stride).is_none_or(|b| b > 1 << 31) {
            return Err(bad());
        }
        let mode = ext["mode"].as_str().unwrap_or("ATTRIBUTES").to_string();
        let filter = ext["filter"].as_str().unwrap_or("NONE").to_string();
        // (A damaged stream must not take the app down with it.)
        let out = std::panic::catch_unwind(|| meshopt_decode(src, &mode, stride, count)).ok().flatten().ok_or_else(bad)?;
        let mut out = out;
        if filter == "EXPONENTIAL" {
            // Each 32-bit value: a 24-bit signed mantissa and an 8-bit signed exponent.
            for w in out.as_chunks_mut::<4>().0 {
                let v = u32::from_le_bytes([w[0], w[1], w[2], w[3]]);
                let (m, e) = (((v << 8) as i32) >> 8, (v as i32) >> 24);
                let f = (m as f32) * 2f32.powi(e);
                w.copy_from_slice(&f.to_le_bytes());
            }
        }
        buffers.push(out);
        let at = buffers.len() - 1;
        let view = &mut doc["bufferViews"][v];
        view["buffer"] = Value::from(at);
        view["byteOffset"] = Value::from(0);
        view["byteLength"] = Value::from(count * stride);
        if mode == "ATTRIBUTES" {
            view["byteStride"] = Value::from(stride);
        }
    }
    Ok(())
}

fn meshopt_decode(src: &[u8], mode: &str, stride: usize, count: usize) -> Option<Vec<u8>> {
    use meshopt_rs::{index, vertex};
    match mode {
        "TRIANGLES" | "INDICES" => {
            let mut idx = vec![0u32; count];
            if mode == "TRIANGLES" {
                index::buffer::decode_index_buffer(&mut idx, src).ok()?;
            } else {
                index::sequence::decode_index_sequence(&mut idx, src).ok()?;
            }
            Some(match stride {
                2 => idx.iter().flat_map(|i| (*i as u16).to_le_bytes()).collect(),
                4 => idx.iter().flat_map(|i| i.to_le_bytes()).collect(),
                _ => return None,
            })
        }
        _ => {
            fn rows<const N: usize>(src: &[u8], count: usize) -> Option<Vec<u8>> {
                let mut out = vec![[0u8; N]; count];
                vertex::buffer::decode_vertex_buffer(&mut out, src).ok()?;
                Some(out.into_iter().flatten().collect())
            }
            macro_rules! strides { ($($n:literal)*) => { match stride { $($n => rows::<$n>(src, count),)* _ => None } } }
            strides!(4 8 12 16 20 24 28 32 36 40 44 48 52 56 60 64 68 72 76 80 84 88 92 96 100 104 108 112 116 120 124 128
                132 136 140 144 148 152 156 160 164 168 172 176 180 184 188 192 196 200 204 208 212 216 220 224 228 232 236 240
                244 248 252 256)
        }
    }
}

fn parse_json(bytes: &[u8]) -> Result<Value, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("the glTF file couldn't be read: {e}"))
}

/// A GLB's JSON and its binary chunk.
fn split_glb(bytes: &[u8]) -> Result<(Value, Vec<u8>), String> {
    let word =
        |at: usize| -> Option<usize> { bytes.get(at..at + 4).and_then(|b| b.try_into().ok()).map(|b| u32::from_le_bytes(b) as usize) };
    if word(4) != Some(2) {
        return Err("only glTF 2.0 files can be read".into());
    }
    let (mut json, mut bin) = (None, Vec::new());
    let mut at = 12;
    while let (Some(len), Some(kind)) = (word(at), word(at + 4)) {
        let Some(chunk) = at.checked_add(8).and_then(|a| bytes.get(a..a.checked_add(len)?)) else { break };
        match kind {
            0x4E4F_534A => json = Some(chunk),
            0x004E_4942 => bin = chunk.to_vec(),
            _ => {}
        }
        at += 8 + len;
    }
    Ok((parse_json(json.ok_or("that isn't a GLB file")?)?, bin))
}

fn buffer(b: &Value, i: usize, glb_bin: &[u8], dir: Option<&Path>) -> Result<Vec<u8>, String> {
    let Some(uri) = b["uri"].as_str() else {
        // The GLB's own chunk is buffer 0.
        return if i == 0 { Ok(glb_bin.to_vec()) } else { Err(format!("buffer {i} has no data")) };
    };
    if let Some(rest) = uri.strip_prefix("data:") {
        let data = rest.split_once(";base64,").map(|(_, d)| d).ok_or("a buffer's data address isn't base64")?;
        return base64(data).ok_or_else(|| "a buffer's data couldn't be decoded".into());
    }
    let name = percent_decode(uri);
    // Only files beside the .gltf (no climbing out of its folder, no web addresses).
    if name.contains("..") || name.contains("://") || Path::new(&name).is_absolute() {
        return Err(format!("the glTF file names a buffer outside its folder ({name})"));
    }
    let dir = dir.ok_or("the glTF file's buffers are separate files")?;
    std::fs::read(dir.join(&name)).map_err(|e| format!("couldn't read {name} beside the glTF file: {e}"))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn base64(text: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32)
    };
    let clean: Vec<u8> = text.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=').collect();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    for chunk in clean.chunks(4) {
        let mut acc = 0u32;
        for (k, c) in chunk.iter().enumerate() {
            acc |= val(*c)? << (18 - 6 * k);
        }
        let n = chunk.len().saturating_sub(1);
        out.extend_from_slice(&acc.to_be_bytes()[1..1 + n]);
    }
    Some(out)
}

/// A node's own transform: its matrix, or translation · rotation · scale.
fn local(node: &Value) -> DMat4 {
    let f = |v: &Value, or: f64| v.as_f64().filter(|x| x.is_finite()).unwrap_or(or);
    if let Some(m) = node["matrix"].as_array().filter(|m| m.len() == 16) {
        let cols: Vec<f64> = m.iter().map(|v| f(v, 0.0)).collect();
        if let Ok(a) = <[f64; 16]>::try_from(cols) {
            return DMat4::from_cols_array(&a);
        }
    }
    let t = DVec3::new(f(&node["translation"][0], 0.0), f(&node["translation"][1], 0.0), f(&node["translation"][2], 0.0));
    let r = DQuat::from_xyzw(
        f(&node["rotation"][0], 0.0),
        f(&node["rotation"][1], 0.0),
        f(&node["rotation"][2], 0.0),
        f(&node["rotation"][3], 1.0),
    );
    let r = if r.length_squared() > 1e-12 { r.normalize() } else { DQuat::IDENTITY };
    let s = DVec3::new(f(&node["scale"][0], 1.0), f(&node["scale"][1], 1.0), f(&node["scale"][2], 1.0));
    DMat4::from_scale_rotation_translation(s, r, t)
}

struct Reader<'a> {
    doc: &'a Value,
    buffers: &'a [Vec<u8>],
}

impl Reader<'_> {
    /// One part per mesh placement (its primitives together), and how many triangles it has.
    fn mesh(&self, m: usize, at: DMat4, name: Option<String>) -> Result<(Option<Part>, usize), String> {
        let mut points = Vec::new();
        let mut triangles = Vec::new();
        let mut color = None;
        for prim in self.doc["meshes"][m]["primitives"].as_array().into_iter().flatten() {
            let mode = prim["mode"].as_u64().unwrap_or(4);
            if !matches!(mode, 4..=6) {
                continue;
            }
            let draco = &prim["extensions"]["KHR_draco_mesh_compression"];
            let base = points.len() as u32;
            let (pts, idx) = if draco.is_null() {
                let Some(pos) = prim["attributes"]["POSITION"].as_u64() else { continue };
                let pts = self.floats(pos as usize, 3)?;
                let idx = match prim["indices"].as_u64() {
                    Some(i) => Some(self.indices(i as usize)?),
                    None => None,
                };
                (pts, idx)
            } else {
                let (pts, idx) = self.draco(draco)?;
                (pts, Some(idx))
            };
            points.extend(pts.as_chunks::<3>().0.iter().map(|p| at.transform_point3(DVec3::new(p[0], p[1], p[2]))));
            let count = points.len() as u32 - base;
            let idx: Vec<u32> = idx.unwrap_or_else(|| (0..count).collect());
            let tris: Vec<[u32; 3]> = match mode {
                5 => idx.windows(3).enumerate().map(|(k, w)| if k % 2 == 0 { [w[0], w[1], w[2]] } else { [w[1], w[0], w[2]] }).collect(),
                6 => idx.get(1..).unwrap_or_default().windows(2).map(|w| [idx[0], w[0], w[1]]).collect(),
                _ => idx.as_chunks::<3>().0.to_vec(),
            };
            // A mirroring transform turns the triangles inside out: turn them back.
            let flip = at.determinant() < 0.0;
            for t in tris {
                if t.iter().any(|&v| v >= count) || t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
                    continue;
                }
                let t = t.map(|v| v + base);
                triangles.push(if flip { [t[0], t[2], t[1]] } else { t });
            }
            if color.is_none()
                && let Some(mat) = prim["material"].as_u64()
            {
                color = base_color(&self.doc["materials"][mat as usize]);
            }
        }
        let n = triangles.len();
        Ok(((n > 0).then_some(Part { name, color, points, triangles }), n))
    }

    /// A Draco-compressed primitive: its points (as `x y z` floats) and triangle corners.
    fn draco(&self, ext: &Value) -> Result<(Vec<f64>, Vec<u32>), String> {
        let bad = || "the glTF file's compressed mesh is damaged".to_string();
        let view = &self.doc["bufferViews"][ext["bufferView"].as_u64().ok_or_else(bad)? as usize];
        let buf = self.buffers.get(view["buffer"].as_u64().ok_or_else(bad)? as usize).ok_or_else(bad)?;
        let start = view["byteOffset"].as_u64().unwrap_or(0) as usize;
        let len = view["byteLength"].as_u64().ok_or_else(bad)? as usize;
        let bytes = buf.get(start..start.checked_add(len).ok_or_else(bad)?).ok_or_else(bad)?;
        let uid = ext["attributes"]["POSITION"].as_u64().ok_or_else(bad)? as u32;
        // (A damaged stream must not take the app down with it.)
        let decoded = std::panic::catch_unwind(|| {
            let mut buffer = draco_core::DecoderBuffer::new(bytes);
            let mut mesh = draco_core::Mesh::new();
            draco_core::MeshDecoder::new().decode(&mut buffer, &mut mesh).ok()?;
            let att = mesh.attribute_by_unique_id(uid)?;
            let pts: Vec<f64> = att.read_f32s(mesh.num_points(), 3).into_iter().map(f64::from).collect();
            let idx: Vec<u32> = mesh.faces().iter().flat_map(|f| f.map(|p| p.0)).collect();
            Some((pts, idx))
        });
        let (pts, idx) = decoded.ok().flatten().ok_or_else(bad)?;
        if pts.iter().any(|v| !v.is_finite()) {
            return Err("the glTF file has points that aren't numbers".into());
        }
        Ok((pts, idx))
    }

    /// The accessor's bytes: (buffer slice from its first element, element stride, count).
    fn view(&self, a: &Value, elem: usize) -> Result<(&[u8], usize, usize), String> {
        let bad = || "the glTF file's mesh data is damaged".to_string();
        let count = a["count"].as_u64().ok_or_else(bad)? as usize;
        let Some(v) = a["bufferView"].as_u64() else {
            return Err("the glTF file uses sparse meshes, which ShapeCraft can't read yet".into());
        };
        let view = &self.doc["bufferViews"][v as usize];
        let buf = self.buffers.get(view["buffer"].as_u64().ok_or_else(bad)? as usize).ok_or_else(bad)?;
        let start = view["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let stride = view["byteStride"].as_u64().map_or(elem, |s| s as usize).max(elem);
        let need = if count == 0 { 0 } else { (count - 1).checked_mul(stride).and_then(|n| n.checked_add(elem)).ok_or_else(bad)? };
        let bytes = buf.get(start..start.checked_add(need).ok_or_else(bad)?).ok_or_else(bad)?;
        Ok((bytes, stride, count))
    }

    /// An accessor of `n`-component vectors as f64s (floats, or normalized / plain integers).
    fn floats(&self, i: usize, n: usize) -> Result<Vec<f64>, String> {
        let a = &self.doc["accessors"][i];
        let ct = a["componentType"].as_u64().unwrap_or(0);
        let norm = a["normalized"].as_bool().unwrap_or(false);
        let size = match ct {
            5126 | 5125 => 4,
            5122 | 5123 => 2,
            5120 | 5121 => 1,
            _ => return Err("the glTF file stores points in a way ShapeCraft can't read".into()),
        };
        let (bytes, stride, count) = self.view(a, size * n)?;
        let mut out = Vec::with_capacity(count * n);
        for e in 0..count {
            for k in 0..n {
                let at = e * stride + k * size;
                let b = &bytes[at..at + size];
                let v = match ct {
                    5126 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
                    5125 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
                    5122 => {
                        let x = i16::from_le_bytes([b[0], b[1]]) as f64;
                        if norm { (x / 32767.0).max(-1.0) } else { x }
                    }
                    5123 => {
                        let x = u16::from_le_bytes([b[0], b[1]]) as f64;
                        if norm { x / 65535.0 } else { x }
                    }
                    5120 => {
                        let x = b[0] as i8 as f64;
                        if norm { (x / 127.0).max(-1.0) } else { x }
                    }
                    _ => {
                        let x = b[0] as f64;
                        if norm { x / 255.0 } else { x }
                    }
                };
                if !v.is_finite() {
                    return Err("the glTF file has points that aren't numbers".into());
                }
                out.push(v);
            }
        }
        Ok(out)
    }

    fn indices(&self, i: usize) -> Result<Vec<u32>, String> {
        let a = &self.doc["accessors"][i];
        let size = match a["componentType"].as_u64() {
            Some(5125) => 4,
            Some(5123) => 2,
            Some(5121) => 1,
            _ => return Err("the glTF file stores triangles in a way ShapeCraft can't read".into()),
        };
        let (bytes, stride, count) = self.view(a, size)?;
        Ok((0..count)
            .map(|e| {
                let b = &bytes[e * stride..e * stride + size];
                match size {
                    4 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                    2 => u16::from_le_bytes([b[0], b[1]]) as u32,
                    _ => b[0] as u32,
                }
            })
            .collect())
    }
}

/// A material's base colour (sRGB), if it says one.
fn base_color(m: &Value) -> Option<[f32; 3]> {
    let c = m["pbrMetallicRoughness"]["baseColorFactor"].as_array()?;
    let ch = |k: usize| c.get(k).and_then(Value::as_f64).filter(|x| x.is_finite()).map(|x| x.clamp(0.0, 1.0) as f32);
    let srgb = |v: f32| if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    Some([srgb(ch(0)?), srgb(ch(1)?), srgb(ch(2)?)])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-triangle .gltf with its buffer inline, placed by a node moved 1 m up (glTF Y).
    fn triangle_gltf(extra_node: &str) -> String {
        // Three f32 points (0,0,0), (1,0,0), (0,1,0) and u16 indices 0,1,2 (+ 2 bytes padding).
        let mut b = Vec::new();
        for p in [[0f32, 0., 0.], [1., 0., 0.], [0., 1., 0.]] {
            for v in p {
                b.extend_from_slice(&v.to_le_bytes());
            }
        }
        for i in [0u16, 1, 2, 0] {
            b.extend_from_slice(&i.to_le_bytes());
        }
        let data = b64(&b);
        format!(
            r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],
            "nodes":[{{"mesh":0,"name":"Tri","translation":[0,1,0]{extra_node}}}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1,"material":0}}]}}],
            "materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[1,0,0,1]}}}}],
            "buffers":[{{"byteLength":44,"uri":"data:application/octet-stream;base64,{data}"}}],
            "bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":36,"byteLength":6}}],
            "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},{{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}}]}}"#
        )
    }

    fn b64(bytes: &[u8]) -> String {
        const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut s = String::new();
        for c in bytes.chunks(3) {
            let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            for k in 0..4 {
                if k <= c.len() {
                    s.push(A[(n >> (18 - 6 * k) & 63) as usize] as char);
                } else {
                    s.push('=');
                }
            }
        }
        s
    }

    #[test]
    fn reads_a_triangle_into_z_up_millimetres() -> Result<(), String> {
        let parts = read_gltf(triangle_gltf("").as_bytes(), None)?;
        assert_eq!(parts.len(), 1);
        let p = &parts[0];
        assert_eq!(p.name.as_deref(), Some("Tri"));
        assert_eq!(p.triangles, vec![[0, 1, 2]]);
        // glTF (0,1,0) m up → our Z 1000 mm; glTF +Y point (0,1,0) of the mesh → Z too; +X stays X.
        let close = |a: DVec3, b: DVec3| (a - b).length() < 1e-6;
        assert!(close(p.points[0], DVec3::new(0.0, 0.0, 1000.0)), "{:?}", p.points[0]);
        assert!(close(p.points[1], DVec3::new(1000.0, 0.0, 1000.0)));
        assert!(close(p.points[2], DVec3::new(0.0, 0.0, 2000.0)));
        assert!(p.color.is_some_and(|c| (c[0] - 1.0).abs() < 1e-4 && c[1] == 0.0 && c[2] == 0.0));
        Ok(())
    }

    #[test]
    fn a_mirrored_node_keeps_its_triangles_facing_out() -> Result<(), String> {
        let parts = read_gltf(triangle_gltf(r#","scale":[-1,1,1]"#).as_bytes(), None)?;
        assert_eq!(parts[0].triangles, vec![[0, 2, 1]]);
        Ok(())
    }

    #[test]
    fn compressed_and_broken_files_say_why() {
        let bad_meshopt = r#"{"asset":{"version":"2.0"},"buffers":[{"byteLength":4}],"bufferViews":[{"buffer":0,"byteLength":12,
            "extensions":{"EXT_meshopt_compression":{"buffer":0,"byteLength":4,"byteStride":12,"count":1}}}]}"#;
        assert!(read_gltf(bad_meshopt.as_bytes(), None).is_err_and(|e| e.contains("meshopt")));
        assert!(read_gltf(b"{not json", None).is_err());
        let outside = r#"{"asset":{"version":"2.0"},"buffers":[{"uri":"../secret.bin","byteLength":4}]}"#;
        assert!(read_gltf(outside.as_bytes(), Some(Path::new("/tmp"))).is_err_and(|e| e.contains("outside")));
        assert!(read_gltf(br#"{"asset":{"version":"2.0"}}"#, None).is_err_and(|e| e.contains("no triangle")));
    }

    #[test]
    fn a_meshopt_compressed_box_reads_like_the_plain_one() -> Result<(), String> {
        // The Khronos sample box (CC BY 4.0), packed with meshopt (attributes, indices, exponential filter).
        let parts = read_gltf(include_bytes!("testdata/box-meshopt.glb"), None)?;
        let pts: Vec<DVec3> = parts.iter().flat_map(|p| p.points.iter().copied()).collect();
        let (lo, hi) = pts.iter().fold((DVec3::MAX, DVec3::MIN), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
        assert_eq!(parts.iter().map(|p| p.triangles.len()).sum::<usize>(), 12);
        assert!(((hi - lo) - DVec3::splat(1000.0)).abs().max_element() < 1.0, "{lo} {hi}");
        Ok(())
    }
}
