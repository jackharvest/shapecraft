//! PLY meshes (Stanford triangle format: text, or binary in either byte order), common for 3D scans. Points with
//! their faces (any polygon, split into triangles); a point cloud without faces is refused. PLY carries no unit or up
//! axis: the numbers are taken as millimetres, Z up, as for STL.

use glam::DVec3;

use super::threemf::Part;

const MOST_TRIANGLES: usize = 20_000_000;

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Ascii,
    Little,
    Big,
}

#[derive(Clone)]
enum Prop {
    Scalar(String, String),
    /// A list: its count type, item type and name.
    List(String, String, String),
}

struct Element {
    name: String,
    count: usize,
    props: Vec<Prop>,
}

fn width(t: &str) -> Option<usize> {
    Some(match t {
        "char" | "uchar" | "int8" | "uint8" => 1,
        "short" | "ushort" | "int16" | "uint16" => 2,
        "int" | "uint" | "float" | "int32" | "uint32" | "float32" => 4,
        "double" | "float64" => 8,
        _ => return None,
    })
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
    format: Format,
    words: std::str::SplitAsciiWhitespace<'a>,
}

impl Reader<'_> {
    fn value(&mut self, t: &str) -> Result<f64, String> {
        let short = || "the PLY file is cut short".to_string();
        if self.format == Format::Ascii {
            return self
                .words
                .next()
                .ok_or_else(short)?
                .parse::<f64>()
                .map_err(|_| "the PLY file has a value that isn't a number".to_string());
        }
        let w = width(t).ok_or_else(|| format!("the PLY file uses a value type ShapeCraft doesn't know ({t})"))?;
        let s = self.b.get(self.at..self.at + w).ok_or_else(short)?;
        self.at += w;
        let mut a = [0u8; 8];
        a[..w].copy_from_slice(s);
        if self.format == Format::Big {
            a[..w].reverse();
        }
        Ok(match t {
            "char" | "int8" => a[0] as i8 as f64,
            "uchar" | "uint8" => a[0] as f64,
            "short" | "int16" => i16::from_le_bytes([a[0], a[1]]) as f64,
            "ushort" | "uint16" => u16::from_le_bytes([a[0], a[1]]) as f64,
            "int" | "int32" => i32::from_le_bytes([a[0], a[1], a[2], a[3]]) as f64,
            "uint" | "uint32" => u32::from_le_bytes([a[0], a[1], a[2], a[3]]) as f64,
            "float" | "float32" => f32::from_le_bytes([a[0], a[1], a[2], a[3]]) as f64,
            _ => f64::from_le_bytes(a),
        })
    }
}

/// Reads a `.ply`.
pub fn read_ply(bytes: &[u8]) -> Result<Vec<Part>, String> {
    if !bytes.starts_with(b"ply") {
        return Err("this isn't a PLY file".into());
    }
    let end = bytes.windows(10).position(|w| w == b"end_header").ok_or("the PLY file has no end to its header")?;
    let header = String::from_utf8_lossy(&bytes[..end]);
    let mut body = end + 10;
    // The line ending after end_header.
    while bytes.get(body).is_some_and(|c| *c == b'\r' || *c == b' ') {
        body += 1;
    }
    if bytes.get(body) == Some(&b'\n') {
        body += 1;
    }
    let mut format = None;
    let mut elements: Vec<Element> = Vec::new();
    for line in header.lines() {
        let w: Vec<&str> = line.split_whitespace().collect();
        match w.as_slice() {
            ["format", f, ..] => {
                format = Some(match *f {
                    "ascii" => Format::Ascii,
                    "binary_little_endian" => Format::Little,
                    "binary_big_endian" => Format::Big,
                    _ => return Err("the PLY file is in a format ShapeCraft doesn't know".into()),
                })
            }
            ["element", name, count] => elements.push(Element {
                name: name.to_string(),
                count: count.parse().map_err(|_| "the PLY header is damaged")?,
                props: Vec::new(),
            }),
            ["property", "list", c, t, name] => {
                if let Some(e) = elements.last_mut() {
                    e.props.push(Prop::List(c.to_string(), t.to_string(), name.to_string()))
                }
            }
            ["property", t, name] => {
                if let Some(e) = elements.last_mut() {
                    e.props.push(Prop::Scalar(t.to_string(), name.to_string()))
                }
            }
            _ => {}
        }
    }
    let format = format.ok_or("the PLY header doesn't say its format")?;
    let text = if format == Format::Ascii { std::str::from_utf8(&bytes[body..]).map_err(|_| "the PLY file isn't text")? } else { "" };
    let mut r = Reader { b: bytes, at: body, format, words: text.split_ascii_whitespace() };
    let mut points: Vec<DVec3> = Vec::new();
    let mut colors: Vec<[f32; 3]> = Vec::new();
    let mut tris: Vec<[u32; 3]> = Vec::new();
    for e in &elements {
        let vertex = e.name == "vertex";
        let face = e.name == "face";
        for _ in 0..e.count {
            let mut p = [0.0; 3];
            let mut c = [None::<f64>; 3];
            let mut poly: Vec<u32> = Vec::new();
            for prop in &e.props {
                match prop {
                    Prop::Scalar(t, name) => {
                        let v = r.value(t)?;
                        if vertex {
                            match name.as_str() {
                                "x" => p[0] = v,
                                "y" => p[1] = v,
                                "z" => p[2] = v,
                                "red" | "r" => c[0] = Some(v),
                                "green" | "g" => c[1] = Some(v),
                                "blue" | "b" => c[2] = Some(v),
                                _ => {}
                            }
                        }
                    }
                    Prop::List(ct, it, name) => {
                        let n = r.value(ct)? as usize;
                        if n > 1 << 16 {
                            return Err("the PLY file has a face with too many corners".into());
                        }
                        for _ in 0..n {
                            let v = r.value(it)?;
                            if face && (name == "vertex_indices" || name == "vertex_index") {
                                poly.push(v as u32);
                            }
                        }
                    }
                }
            }
            if vertex {
                points.push(DVec3::from_array(p));
                if let [Some(r), Some(g), Some(b)] = c {
                    let k = if r > 1.0 || g > 1.0 || b > 1.0 { 255.0 } else { 1.0 };
                    colors.push([(r / k) as f32, (g / k) as f32, (b / k) as f32]);
                }
            }
            for k in 1..poly.len().saturating_sub(1) {
                tris.push([poly[0], poly[k], poly[k + 1]]);
            }
            if tris.len() > MOST_TRIANGLES {
                return Err("the file has too many triangles (20 million at most)".into());
            }
        }
    }
    if tris.is_empty() {
        return Err("the PLY file has no faces (a point cloud can't become a body)".into());
    }
    if points.iter().any(|p| !p.is_finite()) {
        return Err("the PLY file has points that aren't numbers".into());
    }
    let n = points.len() as u32;
    tris.retain(|t| t.iter().all(|v| *v < n));
    // One color for the body: the points' average, if they have colors.
    let color = (!colors.is_empty()).then(|| {
        let k = colors.len() as f32;
        let s = colors.iter().fold([0.0f32; 3], |a, c| [a[0] + c[0], a[1] + c[1], a[2] + c[2]]);
        [s[0] / k, s[1] / k, s[2] / k]
    });
    Ok(vec![Part { name: None, color, points, triangles: tris }])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_and_binary_squares() {
        let text = "ply\nformat ascii 1.0\nelement vertex 4\nproperty float x\nproperty float y\nproperty float z\n\
                    element face 1\nproperty list uchar int vertex_indices\nend_header\n0 0 0\n1 0 0\n1 1 0\n0 1 0\n4 0 1 2 3\n";
        let p = read_ply(text.as_bytes()).unwrap();
        assert_eq!((p[0].points.len(), p[0].triangles.len()), (4, 2));

        let mut b = b"ply\nformat binary_little_endian 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nelement face 1\nproperty list uchar uint vertex_indices\nend_header\n".to_vec();
        for v in [0.0f32, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 2.0, 0.0] {
            b.extend(v.to_le_bytes());
        }
        b.push(3);
        for i in [0u32, 1, 2] {
            b.extend(i.to_le_bytes());
        }
        let p = read_ply(&b).unwrap();
        assert_eq!(p[0].triangles, vec![[0, 1, 2]]);
        assert_eq!(p[0].points[1], DVec3::new(2.0, 0.0, 0.0));
    }

    #[test]
    fn a_point_cloud_is_refused() {
        let text = "ply\nformat ascii 1.0\nelement vertex 1\nproperty float x\nproperty float y\nproperty float z\nend_header\n0 0 0\n";
        assert!(read_ply(text.as_bytes()).is_err_and(|e| e.contains("point cloud")));
    }
}
