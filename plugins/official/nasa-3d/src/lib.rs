//! Shape Warehouse store for NASA's 3D Resources (github.com/nasa/NASA-3D-Resources): spacecraft and objects as GLB
//! ("3D Models") and printable STLs ("3D Printing"), each in a folder with a picture of it.

use shapecraft_plugin::{Guest, Value, Values, http, json, oauth::encode};

struct Nasa;

const TREE: &str = "https://api.github.com/repos/nasa/NASA-3D-Resources/git/trees/master?recursive=1";
const RAW: &str = "https://raw.githubusercontent.com/nasa/NASA-3D-Resources/master/";
const PER_PAGE: usize = 40;

fn raw(path: &str) -> String {
    let parts: Vec<String> = path.split('/').map(encode).collect();
    format!("{RAW}{}", parts.join("/"))
}

struct Model {
    path: String,
    folder: String,
    printable: bool,
    size: u64,
}

fn tree() -> Result<Vec<Value>, String> {
    let r = http::get(TREE, &[("Accept", "application/vnd.github+json")])?;
    match r.status {
        200 => Ok(http::json(&r)?["tree"].as_array().cloned().unwrap_or_default()),
        403 | 429 => Err("GitHub's hourly limit for browsing without an account is reached: try NASA again in a little while".into()),
        s => Err(format!("GitHub answered {s} (try again in a moment)")),
    }
}

fn search(v: &Values) -> Result<String, String> {
    let entries = tree()?;
    let blobs: Vec<(&str, u64)> = entries
        .iter()
        .filter(|e| e["type"] == "blob")
        .filter_map(|e| Some((e["path"].as_str()?, e["size"].as_u64().unwrap_or(0))))
        .collect();
    let picture = |folder: &str| -> Option<String> {
        blobs
            .iter()
            .find(|(p, _)| p.rsplit_once('/').is_some_and(|(d, f)| d == folder && (f.ends_with(".png") || f.ends_with(".jpg"))))
            .map(|(p, _)| raw(p))
    };
    let query = v.str("query").to_lowercase();
    let terms: Vec<&str> = query.split_whitespace().collect();
    let models: Vec<Model> = blobs
        .iter()
        .filter_map(|(p, size)| {
            let lower = p.to_lowercase();
            let printable = lower.starts_with("3d printing/") && lower.ends_with(".stl");
            let model = lower.starts_with("3d models/") && lower.ends_with(".glb");
            if !(printable || model) {
                return None;
            }
            let (folder, _) = p.rsplit_once('/')?;
            terms.iter().all(|t| lower.contains(t)).then(|| Model {
                path: p.to_string(),
                folder: folder.to_string(),
                printable,
                size: *size,
            })
        })
        .collect();
    let start: usize = v.str("page").parse().unwrap_or(0);
    let items: Vec<Value> = models
        .iter()
        .skip(start)
        .take(PER_PAGE)
        .map(|m| {
            let name = m.folder.rsplit('/').next().unwrap_or(&m.folder);
            let file = m.path.rsplit('/').next().unwrap_or("");
            let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
            let title = if stem.eq_ignore_ascii_case(name) { name.to_string() } else { format!("{name}: {stem}") };
            json!({
                "id": m.path,
                "title": title,
                "author": "NASA",
                "license": "NASA media guidelines",
                "thumbnail": picture(&m.folder).unwrap_or_default(),
                "formats": [if m.printable { "stl" } else { "glb" }],
                "page": format!("https://github.com/nasa/NASA-3D-Resources/tree/master/{}", m.folder.split('/').map(encode).collect::<Vec<_>>().join("/")),
                "detail": format!("{}{}", if m.printable { "Printable · " } else { "" }, size_text(m.size)),
            })
        })
        .collect();
    let next = (start + PER_PAGE < models.len()).then(|| (start + PER_PAGE).to_string());
    Ok(json!({ "items": items, "next": next, "note": format!("{} models", models.len()) }).to_string())
}

fn files(v: &Values) -> Result<String, String> {
    let path = v.str("id");
    let lower = path.to_lowercase();
    if path.contains("..") || !(lower.starts_with("3d models/") || lower.starts_with("3d printing/")) {
        return Err("that isn't one of NASA's models".into());
    }
    let title = path.rsplit_once('/').map_or(path.as_str(), |(d, _)| d).rsplit('/').next().unwrap_or("").to_string();
    Ok(json!({
        "files": [{ "url": raw(&path) }],
        "title": title,
        "author": "NASA",
        "license": "NASA media guidelines (no endorsement implied)",
        "page": "https://nasa3d.arc.nasa.gov",
    })
    .to_string())
}

impl Guest for Nasa {
    fn start() -> Result<(), String> {
        Ok(())
    }

    fn panel(_id: String, _values: String) -> Result<String, String> {
        Ok(json!({ "title": "NASA 3D Resources", "controls": [
            { "kind": "note", "text": "NASA's spacecraft, landing sites and printable models. Open Shape Warehouse from the right-hand column to search them." }
        ]})
        .to_string())
    }

    fn run(action: String, values: String) -> Result<String, String> {
        let v = Values::parse(&values);
        match action.as_str() {
            "store.search" => search(&v),
            "store.files" => files(&v),
            other => Err(format!("unknown action {other}")),
        }
    }
}

shapecraft_plugin::export!(Nasa with_types_in shapecraft_plugin::bindings);

/// "2.1 MB", or "48 KB" under a tenth of a megabyte.
fn size_text(b: u64) -> String {
    if b < 104_858 { format!("{} KB", (b / 1024).max(1)) } else { format!("{:.1} MB", b as f64 / 1_048_576.0) }
}
