//! 3DS meshes (3D Studio): each named triangle mesh, coloured from its first material's diffuse color. 3DS keeps
//! points already placed, Z up, with no unit: they're taken as millimetres, as for STL.

use std::collections::HashMap;

use glam::DVec3;

use super::threemf::Part;

const MOST_TRIANGLES: usize = 20_000_000;
const MOST_DEPTH: usize = 32;

struct Chunk<'a> {
    id: u16,
    data: &'a [u8],
}

/// The chunks laid one after another in `b`.
fn chunks(b: &[u8]) -> Vec<Chunk<'_>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 6 <= b.len() {
        let id = u16::from_le_bytes([b[at], b[at + 1]]);
        let len = u32::from_le_bytes([b[at + 2], b[at + 3], b[at + 4], b[at + 5]]) as usize;
        if len < 6 || at + len > b.len() {
            break;
        }
        out.push(Chunk { id, data: &b[at + 6..at + len] });
        at += len;
    }
    out
}

fn cstr(b: &[u8]) -> (String, &[u8]) {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    (String::from_utf8_lossy(&b[..end]).into_owned(), b.get(end + 1..).unwrap_or_default())
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?]))
}

fn f32_at(b: &[u8], i: usize) -> Option<f32> {
    Some(f32::from_le_bytes([*b.get(i)?, *b.get(i + 1)?, *b.get(i + 2)?, *b.get(i + 3)?]))
}

fn color(b: &[u8]) -> Option<[f32; 3]> {
    for c in chunks(b) {
        match c.id {
            0x0010 | 0x0013 => return Some([f32_at(c.data, 0)?, f32_at(c.data, 4)?, f32_at(c.data, 8)?]),
            0x0011 | 0x0012 => {
                let d = c.data.get(..3)?;
                return Some([d[0] as f32 / 255.0, d[1] as f32 / 255.0, d[2] as f32 / 255.0]);
            }
            _ => {}
        }
    }
    None
}

/// Reads a `.3ds`.
pub fn read_3ds(bytes: &[u8]) -> Result<Vec<Part>, String> {
    let main = chunks(bytes).into_iter().find(|c| c.id == 0x4D4D).ok_or("this isn't a 3DS file")?;
    let mut materials: HashMap<String, [f32; 3]> = HashMap::new();
    let mut parts = Vec::new();
    let mut triangles = 0;
    let mut stack = vec![(main.data, 0usize)];
    while let Some((b, depth)) = stack.pop() {
        if depth > MOST_DEPTH {
            continue;
        }
        for c in chunks(b) {
            match c.id {
                // Editor data and keyframes hold what follows.
                0x3D3D => stack.push((c.data, depth + 1)),
                0xAFFF => {
                    let mut name = String::new();
                    let mut diffuse = None;
                    for m in chunks(c.data) {
                        match m.id {
                            0xA000 => name = cstr(m.data).0,
                            0xA020 => diffuse = color(m.data),
                            _ => {}
                        }
                    }
                    if let Some(d) = diffuse {
                        materials.insert(name, d);
                    }
                }
                0x4000 => {
                    let (name, rest) = cstr(c.data);
                    for m in chunks(rest).into_iter().filter(|m| m.id == 0x4100) {
                        let (mut points, mut tris, mut mat) = (Vec::new(), Vec::new(), None);
                        for s in chunks(m.data) {
                            match s.id {
                                0x4110 => {
                                    let n = u16_at(s.data, 0).unwrap_or(0) as usize;
                                    for i in 0..n {
                                        let o = 2 + i * 12;
                                        let (Some(x), Some(y), Some(z)) = (f32_at(s.data, o), f32_at(s.data, o + 4), f32_at(s.data, o + 8))
                                        else {
                                            break;
                                        };
                                        points.push(DVec3::new(x as f64, y as f64, z as f64));
                                    }
                                }
                                0x4120 => {
                                    let n = u16_at(s.data, 0).unwrap_or(0) as usize;
                                    for i in 0..n {
                                        let o = 2 + i * 8;
                                        let (Some(a), Some(b), Some(c)) = (u16_at(s.data, o), u16_at(s.data, o + 2), u16_at(s.data, o + 4))
                                        else {
                                            break;
                                        };
                                        tris.push([a as u32, b as u32, c as u32]);
                                    }
                                    // Material groups follow the face list.
                                    if let Some(rest) = s.data.get(2 + n * 8..) {
                                        for g in chunks(rest).into_iter().filter(|g| g.id == 0x4130) {
                                            mat = mat.or_else(|| Some(cstr(g.data).0));
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        let n = points.len() as u32;
                        tris.retain(|t: &[u32; 3]| t.iter().all(|v| *v < n));
                        if tris.is_empty() {
                            continue;
                        }
                        triangles += tris.len();
                        if triangles > MOST_TRIANGLES {
                            return Err("the file has too many triangles (20 million at most)".into());
                        }
                        if points.iter().any(|p| !p.is_finite()) {
                            return Err("the 3DS file has points that aren't numbers".into());
                        }
                        parts.push((Part { name: Some(name.clone()), color: None, points, triangles: tris }, mat));
                    }
                }
                _ => {}
            }
        }
    }
    if parts.is_empty() {
        return Err("the 3DS file has no meshes".into());
    }
    Ok(parts
        .into_iter()
        .map(|(mut p, m)| {
            p.color = m.and_then(|m| materials.get(&m).copied());
            p
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(id: u16, body: &[u8]) -> Vec<u8> {
        let mut v = id.to_le_bytes().to_vec();
        v.extend(((body.len() + 6) as u32).to_le_bytes());
        v.extend(body);
        v
    }

    #[test]
    fn one_triangle() {
        let mut verts = 3u16.to_le_bytes().to_vec();
        for f in [0.0f32, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0] {
            verts.extend(f.to_le_bytes());
        }
        let mut faces = 1u16.to_le_bytes().to_vec();
        for i in [0u16, 1, 2, 0] {
            faces.extend(i.to_le_bytes());
        }
        let mesh = chunk(0x4100, &[chunk(0x4110, &verts), chunk(0x4120, &faces)].concat());
        let object = chunk(0x4000, &[b"Tri\0".to_vec(), mesh].concat());
        let file = chunk(0x4D4D, &chunk(0x3D3D, &object));
        let p = read_3ds(&file).unwrap();
        assert_eq!(p[0].name.as_deref(), Some("Tri"));
        assert_eq!(p[0].triangles, vec![[0, 1, 2]]);
        assert!(read_3ds(b"nope").is_err());
    }
}
