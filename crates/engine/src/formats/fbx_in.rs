//! FBX meshes (binary 7.x, and text FBX 6 and 7): every mesh model with its node transforms (pivots, pre/post
//! rotations, geometric offsets), coloured from its first material. The file's up axis and unit are taken into
//! account; parts come out Z-up millimetres.

use std::collections::HashMap;

use glam::{DMat4, DQuat, DVec3, EulerRot};

use super::threemf::Part;

/// Most triangles read from one file.
const MOST_TRIANGLES: usize = 20_000_000;
/// Deepest node nesting followed (a broken file stops here).
const MOST_DEPTH: usize = 64;
/// Largest array unpacked (elements).
const MOST_ARRAY: usize = 200_000_000;

#[derive(Clone, Debug)]
enum Prop {
    Int(i64),
    Num(f64),
    Str(String),
    Arr(Vec<f64>),
    Other,
}

impl Prop {
    fn num(&self) -> Option<f64> {
        match self {
            Prop::Int(i) => Some(*i as f64),
            Prop::Num(n) => Some(*n),
            _ => None,
        }
    }
    fn str(&self) -> Option<&str> {
        match self {
            Prop::Str(s) => Some(s),
            _ => None,
        }
    }
    /// An object's id: a number (FBX 7) or its name (FBX 6).
    fn id(&self) -> Option<String> {
        match self {
            Prop::Int(i) => Some(i.to_string()),
            Prop::Num(n) => Some((*n as i64).to_string()),
            Prop::Str(s) => Some(s.clone()),
            _ => None,
        }
    }
}

#[derive(Debug, Default)]
struct Node {
    name: String,
    props: Vec<Prop>,
    children: Vec<Node>,
}

impl Node {
    fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }
    /// The numbers it holds: a binary array, a text array (`*N { a: … }`), or plain values.
    fn numbers(&self) -> Vec<f64> {
        if let Some(Prop::Arr(a)) = self.props.first() {
            return a.clone();
        }
        if let Some(a) = self.child("a") {
            return a.numbers();
        }
        self.props.iter().filter_map(Prop::num).collect()
    }
    /// `Properties70` / `Properties60` values by name: the values after the name and its type words.
    fn property(&self, key: &str) -> Option<Vec<f64>> {
        let list = self.child("Properties70").or_else(|| self.child("Properties60"))?;
        let p = list.children.iter().find(|p| p.props.first().and_then(Prop::str) == Some(key))?;
        Some(p.props.iter().skip(1).filter_map(Prop::num).collect())
    }
    fn vec3(&self, key: &str, or: DVec3) -> DVec3 {
        match self.property(key).as_deref() {
            Some([.., x, y, z]) => DVec3::new(*x, *y, *z),
            _ => or,
        }
    }
}

/// Reads an `.fbx` (binary or text).
pub fn read_fbx(bytes: &[u8]) -> Result<Vec<Part>, String> {
    let root = if bytes.starts_with(b"Kaydara FBX Binary") {
        binary(bytes)?
    } else {
        let text = String::from_utf8_lossy(bytes);
        if !text.trim_start().starts_with(';') && !text.contains("FBXHeaderExtension") {
            return Err("this isn't an FBX file ShapeCraft can read".into());
        }
        Node { children: text_nodes(&text)?, ..Default::default() }
    };
    meshes(&root)
}

// ——— Binary ———

struct Bin<'a> {
    b: &'a [u8],
    at: usize,
    wide: bool,
}

impl Bin<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], String> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.b.len()).ok_or("the FBX file is cut short")?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, String> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn u64(&mut self) -> Result<u64, String> {
        let s = self.take(8)?;
        Ok(u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
    }
    fn word(&mut self) -> Result<u64, String> {
        if self.wide { self.u64() } else { self.u32().map(u64::from) }
    }

    /// One node record, or None at a list's end marker.
    fn node(&mut self, depth: usize) -> Result<Option<Node>, String> {
        if depth > MOST_DEPTH {
            return Err("the FBX file nests too deep".into());
        }
        let end = self.word()? as usize;
        let count = self.word()?;
        let _list_len = self.word()?;
        let name_len = self.u8()? as usize;
        if end == 0 {
            return Ok(None);
        }
        if end > self.b.len() || end < self.at {
            return Err("the FBX file is damaged".into());
        }
        let name = String::from_utf8_lossy(self.take(name_len)?).into_owned();
        let mut props = Vec::new();
        for _ in 0..count.min(1 << 20) {
            props.push(self.prop()?);
        }
        let mut children = Vec::new();
        while self.at < end {
            match self.node(depth + 1)? {
                Some(n) => children.push(n),
                None => break,
            }
        }
        self.at = end;
        Ok(Some(Node { name, props, children }))
    }

    fn prop(&mut self) -> Result<Prop, String> {
        let t = self.u8()?;
        Ok(match t {
            b'Y' => {
                let s = self.take(2)?;
                Prop::Int(i16::from_le_bytes([s[0], s[1]]) as i64)
            }
            b'C' => Prop::Int(self.u8()? as i64),
            b'I' => Prop::Int(self.u32()? as i32 as i64),
            b'L' => Prop::Int(self.u64()? as i64),
            b'F' => {
                let s = self.take(4)?;
                Prop::Num(f32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f64)
            }
            b'D' => Prop::Num(f64::from_bits(self.u64()?)),
            b'S' => {
                let n = self.u32()? as usize;
                // Names are "Name\0\x01Class": the name first.
                let raw = String::from_utf8_lossy(self.take(n)?).into_owned();
                Prop::Str(raw.split("\u{0}\u{1}").next().unwrap_or_default().to_string())
            }
            b'R' => {
                let n = self.u32()? as usize;
                self.take(n)?;
                Prop::Other
            }
            b'f' | b'd' | b'l' | b'i' | b'b' | b'c' => {
                let len = self.u32()? as usize;
                let enc = self.u32()?;
                let size = self.u32()? as usize;
                let raw = self.take(size)?;
                if len > MOST_ARRAY {
                    return Err("the FBX file has an array too large to read".into());
                }
                let width = match t {
                    b'f' | b'i' => 4,
                    b'd' | b'l' => 8,
                    _ => 1,
                };
                let data = if enc == 1 {
                    miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(raw, len * width)
                        .map_err(|_| "the FBX file has a damaged compressed array".to_string())?
                } else {
                    raw.to_vec()
                };
                if data.len() < len * width {
                    return Err("the FBX file has a short array".into());
                }
                let at = |i: usize| &data[i * width..(i + 1) * width];
                let v: Vec<f64> = (0..len)
                    .map(|i| {
                        let s = at(i);
                        match t {
                            b'f' => f32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f64,
                            b'd' => f64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]),
                            b'l' => i64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]) as f64,
                            b'i' => i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f64,
                            _ => s[0] as f64,
                        }
                    })
                    .collect();
                Prop::Arr(v)
            }
            _ => return Err(format!("the FBX file has a value of an unknown kind ({t})")),
        })
    }
}

fn binary(b: &[u8]) -> Result<Node, String> {
    if b.len() < 27 {
        return Err("the FBX file is cut short".into());
    }
    let version = u32::from_le_bytes([b[23], b[24], b[25], b[26]]);
    let mut r = Bin { b, at: 27, wide: version >= 7500 };
    let mut root = Node::default();
    while r.at + if r.wide { 25 } else { 13 } <= b.len() {
        match r.node(0)? {
            Some(n) => root.children.push(n),
            None => break,
        }
    }
    Ok(root)
}

// ——— Text ———

#[derive(Debug)]
enum Tok {
    Key(String),
    Val(Prop),
    Open,
    Close,
    Comma,
    Line,
}

fn tokens(text: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut it = text.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        match c {
            ';' => {
                while it.peek().is_some_and(|(_, c)| *c != '\n') {
                    it.next();
                }
            }
            '\n' => out.push(Tok::Line),
            '{' => out.push(Tok::Open),
            '}' => out.push(Tok::Close),
            ',' => out.push(Tok::Comma),
            '"' => {
                let mut s = String::new();
                for (_, c) in it.by_ref() {
                    if c == '"' {
                        break;
                    }
                    s.push(c);
                }
                // FBX 6 names carry their class: "Model::Cube".
                out.push(Tok::Val(Prop::Str(s)));
            }
            '*' => {
                // An array's count (`*24 {`): only a marker.
                while it.peek().is_some_and(|(_, c)| c.is_ascii_digit()) {
                    it.next();
                }
            }
            c if c.is_whitespace() => {}
            _ => {
                let mut end = i + c.len_utf8();
                while let Some((j, c)) = it.peek().copied() {
                    if c.is_whitespace() || matches!(c, ',' | '{' | '}' | ':' | '"' | ';') {
                        break;
                    }
                    end = j + c.len_utf8();
                    it.next();
                }
                let word = &text[i..end];
                if it.peek().is_some_and(|(_, c)| *c == ':') {
                    it.next();
                    out.push(Tok::Key(word.to_string()));
                } else if let Ok(n) = word.parse::<i64>() {
                    out.push(Tok::Val(Prop::Int(n)));
                } else if let Ok(n) = word.parse::<f64>() {
                    out.push(Tok::Val(Prop::Num(n)));
                } else {
                    out.push(Tok::Val(Prop::Str(word.to_string())));
                }
            }
        }
    }
    out
}

fn text_nodes(text: &str) -> Result<Vec<Node>, String> {
    let toks = tokens(text);
    let mut at = 0;
    let nodes = text_list(&toks, &mut at, 0)?;
    Ok(nodes)
}

fn text_list(t: &[Tok], at: &mut usize, depth: usize) -> Result<Vec<Node>, String> {
    if depth > MOST_DEPTH {
        return Err("the FBX file nests too deep".into());
    }
    let mut nodes = Vec::new();
    while *at < t.len() {
        match &t[*at] {
            Tok::Close => {
                *at += 1;
                return Ok(nodes);
            }
            Tok::Key(name) => {
                *at += 1;
                let mut node = Node { name: name.clone(), ..Default::default() };
                let mut after_comma = false;
                while *at < t.len() {
                    match &t[*at] {
                        Tok::Val(v) => {
                            node.props.push(v.clone());
                            after_comma = false;
                            *at += 1;
                        }
                        Tok::Comma => {
                            after_comma = true;
                            *at += 1;
                        }
                        Tok::Line if after_comma => *at += 1,
                        Tok::Open => {
                            *at += 1;
                            node.children = text_list(t, at, depth + 1)?;
                            break;
                        }
                        _ => break,
                    }
                }
                nodes.push(node);
            }
            _ => *at += 1,
        }
    }
    Ok(nodes)
}

// ——— The scene ———

struct Geometry {
    points: Vec<DVec3>,
    polys: Vec<Vec<u32>>,
}

fn geometry(n: &Node) -> Option<Geometry> {
    let v = n.child("Vertices")?.numbers();
    let idx = n.child("PolygonVertexIndex")?.numbers();
    let points: Vec<DVec3> = v.as_chunks::<3>().0.iter().map(|p| DVec3::new(p[0], p[1], p[2])).collect();
    let mut polys = Vec::new();
    let mut cur = Vec::new();
    for i in idx {
        let i = i as i64;
        // A polygon's last corner is stored as -(index + 1).
        let (v, last) = if i < 0 { ((-i - 1) as u32, true) } else { (i as u32, false) };
        cur.push(v);
        if last {
            polys.push(std::mem::take(&mut cur));
        }
    }
    if cur.len() >= 3 {
        polys.push(cur);
    }
    Some(Geometry { points, polys })
}

fn euler(v: DVec3) -> DQuat {
    // FBX's default rotation order (eXYZ): X first, then Y, then Z.
    DQuat::from_euler(EulerRot::ZYX, v.z.to_radians(), v.y.to_radians(), v.x.to_radians())
}

/// A model's local transform (FBX SDK order), and the one applied to its geometry only.
fn local(m: &Node) -> (DMat4, DMat4) {
    let t = DMat4::from_translation(m.vec3("Lcl Translation", DVec3::ZERO));
    let r = DMat4::from_quat(euler(m.vec3("Lcl Rotation", DVec3::ZERO)));
    let s = DMat4::from_scale(m.vec3("Lcl Scaling", DVec3::ONE));
    let pre = DMat4::from_quat(euler(m.vec3("PreRotation", DVec3::ZERO)));
    let post = DMat4::from_quat(euler(m.vec3("PostRotation", DVec3::ZERO)));
    let rp = DMat4::from_translation(m.vec3("RotationPivot", DVec3::ZERO));
    let sp = DMat4::from_translation(m.vec3("ScalingPivot", DVec3::ZERO));
    let roff = DMat4::from_translation(m.vec3("RotationOffset", DVec3::ZERO));
    let soff = DMat4::from_translation(m.vec3("ScalingOffset", DVec3::ZERO));
    let l = t * roff * rp * pre * r * post.inverse() * rp.inverse() * soff * sp * s * sp.inverse();
    let g = DMat4::from_translation(m.vec3("GeometricTranslation", DVec3::ZERO))
        * DMat4::from_quat(euler(m.vec3("GeometricRotation", DVec3::ZERO)))
        * DMat4::from_scale(m.vec3("GeometricScaling", DVec3::ONE));
    (l, g)
}

fn meshes(root: &Node) -> Result<Vec<Part>, String> {
    let objects = root.child("Objects").ok_or("the FBX file has no objects")?;
    // The file's axes and unit (GlobalSettings).
    let global = root.child("GlobalSettings");
    let setting = |k: &str| global.and_then(|g| g.property(k)).and_then(|v| v.first().copied());
    let unit = setting("UnitScaleFactor").filter(|u| *u > 0.0 && u.is_finite()).unwrap_or(1.0);
    let up = setting("UpAxis").unwrap_or(1.0) as i64;
    let up_sign = setting("UpAxisSign").unwrap_or(1.0).signum();
    // File units (cm × UnitScaleFactor) → mm, and the up axis onto Z.
    let axes = match up {
        2 => DMat4::IDENTITY,
        0 => DMat4::from_rotation_y(-std::f64::consts::FRAC_PI_2),
        _ => DMat4::from_rotation_x(std::f64::consts::FRAC_PI_2),
    };
    let flip = if up_sign < 0.0 { DMat4::from_rotation_x(std::f64::consts::PI) } else { DMat4::IDENTITY };
    let to_ours = DMat4::from_scale(DVec3::splat(unit * 10.0)) * flip * axes;

    let mut models: HashMap<String, &Node> = HashMap::new();
    let mut geoms: HashMap<String, &Node> = HashMap::new();
    let mut mats: HashMap<String, &Node> = HashMap::new();
    for o in &objects.children {
        let Some(id) = o.props.first().and_then(Prop::id) else { continue };
        match o.name.as_str() {
            "Model" => {
                models.insert(id.clone(), o);
                // FBX 6 keeps a mesh's geometry inside its model.
                if o.child("Vertices").is_some() {
                    geoms.insert(format!("{id}#own"), o);
                }
            }
            "Geometry" => {
                geoms.insert(id, o);
            }
            "Material" => {
                mats.insert(id, o);
            }
            _ => {}
        }
    }
    // Links: child → parent (object to object), FBX 7 `C: "OO", child, parent` or FBX 6 `Connect: "OO", "child", "parent"`.
    let mut parent: HashMap<String, String> = HashMap::new();
    let mut geom_of: HashMap<String, Vec<String>> = HashMap::new();
    let mut mat_of: HashMap<String, String> = HashMap::new();
    if let Some(conns) = root.child("Connections") {
        for c in &conns.children {
            if c.props.first().and_then(Prop::str) != Some("OO") {
                continue;
            }
            let (Some(child), Some(par)) = (c.props.get(1).and_then(Prop::id), c.props.get(2).and_then(Prop::id)) else { continue };
            if geoms.contains_key(&child) && models.contains_key(&par) {
                geom_of.entry(par).or_default().push(child);
            } else if models.contains_key(&child) {
                parent.insert(child, par);
            } else if mats.contains_key(&child) && models.contains_key(&par) {
                mat_of.entry(par).or_insert(child);
            }
        }
    }
    for id in models.keys() {
        if geoms.contains_key(&format!("{id}#own")) {
            geom_of.entry(id.clone()).or_default().push(format!("{id}#own"));
        }
    }

    let world = |id: &str| -> DMat4 {
        let mut m = DMat4::IDENTITY;
        let mut at = Some(id.to_string());
        let mut depth = 0;
        while let Some(i) = at {
            let Some(node) = models.get(&i) else { break };
            m = local(node).0 * m;
            at = parent.get(&i).cloned();
            depth += 1;
            if depth > MOST_DEPTH {
                break;
            }
        }
        m
    };

    let mut parts = Vec::new();
    let mut triangles = 0;
    let mut ids: Vec<&String> = geom_of.keys().collect();
    ids.sort();
    for id in ids {
        let Some(model) = models.get(id) else { continue };
        let at = to_ours * world(id) * local(model).1;
        let flip = at.determinant() < 0.0;
        let mut points = Vec::new();
        let mut tris = Vec::new();
        for gid in &geom_of[id] {
            let Some(g) = geoms.get(gid).and_then(|n| geometry(n)) else { continue };
            let base = points.len() as u32;
            points.extend(g.points.iter().map(|p| at.transform_point3(*p)));
            let n = g.points.len() as u32;
            for poly in g.polys {
                if poly.iter().any(|v| *v >= n) {
                    continue;
                }
                for k in 1..poly.len().saturating_sub(1) {
                    let t = [poly[0] + base, poly[k] + base, poly[k + 1] + base];
                    tris.push(if flip { [t[0], t[2], t[1]] } else { t });
                }
            }
        }
        if tris.is_empty() {
            continue;
        }
        triangles += tris.len();
        if triangles > MOST_TRIANGLES {
            return Err("the file has too many triangles (20 million at most)".into());
        }
        if points.iter().any(|p| !p.is_finite()) {
            return Err("the FBX file has points that aren't numbers".into());
        }
        let name = model.props.get(1).and_then(Prop::str).map(|n| n.trim_start_matches("Model::").to_string());
        let color = mat_of.get(id).and_then(|m| mats.get(m)).and_then(|m| {
            let c = m.property("DiffuseColor").or_else(|| m.property("Diffuse"))?;
            let c = &c[c.len().checked_sub(3)?..];
            Some([c[0] as f32, c[1] as f32, c[2] as f32])
        });
        parts.push(Part { name, color, points, triangles: tris });
    }
    if parts.is_empty() {
        return Err("the FBX file has no meshes".into());
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_fbx_7_reads_a_mesh_with_its_transform() {
        let text = r#"; FBX 7.4.0 project file
FBXHeaderExtension:  {
}
GlobalSettings:  {
	Properties70:  {
		P: "UpAxis", "int", "Integer", "",1
		P: "UnitScaleFactor", "double", "Number", "",1
	}
}
Objects:  {
	Geometry: 10, "Geometry::Box", "Mesh" {
		Vertices: *12 {
			a: 0,0,0,1,0,0,1,1,0,0,1,0
		}
		PolygonVertexIndex: *4 {
			a: 0,1,2,-4
		}
	}
	Model: 20, "Model::Box", "Mesh" {
		Properties70:  {
			P: "Lcl Translation", "Lcl Translation", "", "A",5,0,0
		}
	}
}
Connections:  {
	C: "OO",10,20
	C: "OO",20,0
}
"#;
        let parts = read_fbx(text.as_bytes()).unwrap();
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].triangles.len(), 2);
        assert_eq!(parts[0].name.as_deref(), Some("Box"));
        // 5 cm along X → 50 mm; Y-up's (1,1,0) → Z-up (x, 0, z).
        let max = parts[0].points.iter().fold(DVec3::splat(-1e9), |a, p| a.max(*p));
        assert!((max - DVec3::new(60.0, 0.0, 10.0)).length() < 1e-9, "{max}");
    }

    #[test]
    fn junk_is_refused() {
        assert!(read_fbx(b"hello").is_err());
        assert!(read_fbx(b"Kaydara FBX Binary  \0\x1a\0").is_err());
    }
}
