//! Shape Warehouse store for the Smithsonian's 3D scans (Open Access, CC0): the API lists files, grouped here into
//! one item per scanned object; the plain (uncompressed) GLB is what's downloaded, in the units its document says.

use std::collections::BTreeMap;

use shapecraft_plugin::{Guest, Value, Values, http, json, oauth::encode};

struct Smithsonian;

const API: &str = "https://3d-api.si.edu";
/// File rows asked for per page (a scan has ten to twenty).
const ROWS: usize = 600;

fn get(url: &str) -> Result<Value, String> {
    let r = http::get(url, &[("Accept", "application/json")])?;
    if r.status != 200 {
        return Err(format!("the Smithsonian answered {} (try again in a moment)", r.status));
    }
    http::json(&r)
}

/// Titles come with <em> marks around the words that matched.
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in s.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            c if !inside => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&").replace("&quot;", "\"").replace("&#39;", "'")
}

#[derive(Default)]
struct Scan {
    title: String,
    thumb: Option<String>,
    glb: Option<(u8, String)>,
}

fn search(v: &Values) -> Result<String, String> {
    let query = v.str("query");
    let q = if query.trim().is_empty() { "*".to_string() } else { encode(query.trim()) };
    let page: usize = v.str("page").parse().unwrap_or(0);
    let res = get(&format!("{API}/api/v1.0/content/file/search?q={q}&rows={ROWS}&start={}", page * ROWS))?;
    let rows = res["rows"].as_array().cloned().unwrap_or_default();
    let mut scans: BTreeMap<String, Scan> = BTreeMap::new();
    let mut order = Vec::new();
    for r in &rows {
        let c = &r["content"];
        let Some(model) = c["model_url"].as_str() else { continue };
        let uri = c["uri"].as_str().unwrap_or_default().to_string();
        if !scans.contains_key(model) {
            order.push(model.to_string());
        }
        let s = scans.entry(model.to_string()).or_default();
        if s.title.is_empty() {
            s.title = plain(r["title"].as_str().unwrap_or_default());
        }
        match (c["usage"].as_str(), c["file_type"].as_str(), c["quality"].as_str()) {
            (Some("Image2D"), _, Some("Thumb")) => s.thumb = Some(uri),
            (Some("Image2D"), _, _) if s.thumb.is_none() => s.thumb = Some(uri),
            // The download GLB: low resolution first (a few MB), plain before Draco-compressed, then whatever there is.
            (Some("Download3D"), Some("glb"), q) => {
                let draco = c["draco_compressed"].as_bool() == Some(true) || uri.contains("draco");
                let rank = match q {
                    Some("Low_resolution") => 0,
                    Some("Medium_resolution") => 2,
                    _ => 4,
                } + u8::from(draco);
                if s.glb.as_ref().is_none_or(|(r, _)| rank < *r) {
                    s.glb = Some((rank, uri));
                }
            }
            _ => {}
        }
    }
    let items: Vec<Value> = order
        .iter()
        .filter_map(|m| {
            let s = scans.get(m)?;
            s.glb.as_ref()?;
            Some(json!({
                "id": s.glb.as_ref().map(|(_, u)| u.clone()),
                "title": s.title,
                "author": "Smithsonian Institution",
                "license": "CC0",
                "thumbnail": s.thumb.clone().unwrap_or_default(),
                "formats": ["glb"],
                "page": format!("https://3d.si.edu/search?edan_q={q}"),
                "detail": "3D scan",
            }))
        })
        .collect();
    let next = (rows.len() >= ROWS).then(|| (page + 1).to_string());
    let note = if query.trim().is_empty() { "From the collections".to_string() } else { String::new() };
    Ok(json!({ "items": items, "next": next, "note": note }).to_string())
}

/// The item's id is its GLB's address (the API can't look a scan up by its package), so the package (for its units)
/// comes from that.
fn files(v: &Values) -> Result<String, String> {
    let url = v.str("id");
    let prefix = format!("{API}/content/document/");
    let package = url.strip_prefix(&prefix).and_then(|r| r.split('/').next()).filter(|p| p.starts_with("3d_package:"));
    let Some(package) = package else { return Err("that isn't a Smithsonian scan".into()) };
    let units = get(&format!("{prefix}{package}/document.json"))
        .ok()
        .and_then(|d| d["models"][0]["units"].as_str().or(d["scenes"][0]["units"].as_str()).map(str::to_string))
        .unwrap_or_else(|| "mm".to_string());
    Ok(json!({
        "files": [{ "url": url }],
        "units": units,
        "author": "Smithsonian Institution",
        "license": "CC0 (Smithsonian Open Access)",
        "page": "https://3d.si.edu",
    })
    .to_string())
}

impl Guest for Smithsonian {
    fn start() -> Result<(), String> {
        Ok(())
    }

    fn panel(_id: String, _values: String) -> Result<String, String> {
        Ok(json!({ "title": "Smithsonian 3D", "controls": [
            { "kind": "note", "text": "Scans of objects in the Smithsonian's museums, free for any use (Open Access). Open Shape Warehouse from the right-hand column to search them." }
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

shapecraft_plugin::export!(Smithsonian with_types_in shapecraft_plugin::bindings);
