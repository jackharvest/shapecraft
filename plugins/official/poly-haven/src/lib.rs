//! Shape Warehouse store for Poly Haven's models (CC0). Their API asks that people can see the models came from
//! Poly Haven: the tab is named after it and every model keeps "Poly Haven" as its source.

use shapecraft_plugin::{Guest, Value, Values, http, json, oauth::encode};

struct PolyHaven;

const PER_PAGE: usize = 40;
const API: &str = "https://api.polyhaven.com";

fn get(url: &str) -> Result<Value, String> {
    let r = http::get(url, &[("Accept", "application/json")])?;
    if r.status != 200 {
        return Err(format!("Poly Haven answered {} (try again in a moment)", r.status));
    }
    http::json(&r)
}

fn words(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_lowercase).collect()
}

fn search(v: &Values) -> Result<String, String> {
    let all = get(&format!("{API}/assets?t=models"))?;
    let query = v.str("query").to_lowercase();
    let terms: Vec<&str> = query.split_whitespace().collect();
    let mut found: Vec<(&String, &Value, i64)> = all
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(id, a)| {
            let name = a["name"].as_str().unwrap_or(id).to_lowercase();
            let tags = words(&a["tags"]);
            let cats = words(&a["categories"]);
            let mut score = 0;
            for t in &terms {
                if name.contains(t) {
                    score += 3;
                } else if tags.iter().chain(&cats).any(|w| w.contains(t)) {
                    score += 1;
                } else {
                    return None;
                }
            }
            Some((id, a, score))
        })
        .collect();
    // Best match first, then the most downloaded.
    found.sort_by_key(|(_, a, score)| (-score, -a["download_count"].as_i64().unwrap_or(0)));
    let start: usize = v.str("page").parse().unwrap_or(0);
    let items: Vec<Value> = found
        .iter()
        .skip(start)
        .take(PER_PAGE)
        .map(|(id, a, _)| {
            let author = a["authors"].as_object().map(|m| m.keys().cloned().collect::<Vec<_>>().join(", ")).unwrap_or_default();
            let size = a["dimensions"].as_array().map(|d| {
                let mm: Vec<String> = d.iter().filter_map(Value::as_f64).map(|x| format!("{:.0}", x)).collect();
                format!("{} mm", mm.join(" × "))
            });
            json!({
                "id": id,
                "title": a["name"].as_str().unwrap_or(id),
                "author": author,
                "license": "CC0",
                "thumbnail": a["thumbnail_url"].as_str().map_or_else(
                    || format!("https://cdn.polyhaven.com/asset_img/thumbs/{}.png?width=256&height=256", encode(id)),
                    |u| format!("{u}?width=256&height=256"),
                ),
                "formats": ["gltf"],
                "page": format!("https://polyhaven.com/a/{}", encode(id)),
                "detail": size.unwrap_or_default(),
            })
        })
        .collect();
    let next = (start + PER_PAGE < found.len()).then(|| (start + PER_PAGE).to_string());
    let note = if terms.is_empty() { "Most downloaded".to_string() } else { format!("{} models", found.len()) };
    Ok(json!({ "items": items, "next": next, "note": note }).to_string())
}

fn files(v: &Values) -> Result<String, String> {
    let id = v.str("id");
    let info = get(&format!("{API}/info/{}", encode(&id)))?;
    let all = get(&format!("{API}/files/{}", encode(&id)))?;
    // The 1k textures: the shape is the same at every size, and it keeps the download small.
    let gltf = ["1k", "2k", "4k"].iter().find_map(|r| all["gltf"][*r]["gltf"].as_object()).ok_or("this model has no glTF download")?;
    let main_url = gltf.get("url").and_then(Value::as_str).ok_or("this model has no glTF download")?;
    let main = main_url.rsplit('/').next().unwrap_or("model.gltf").to_string();
    let mut files = vec![json!({ "url": main_url, "name": main, "size": gltf.get("size") })];
    for (name, f) in gltf.get("include").and_then(Value::as_object).into_iter().flatten() {
        files.push(json!({ "url": f["url"], "name": name, "size": f["size"] }));
    }
    let author = info["authors"].as_object().map(|m| m.keys().cloned().collect::<Vec<_>>().join(", ")).unwrap_or_default();
    Ok(json!({
        "files": files,
        "main": main,
        "title": info["name"].as_str().unwrap_or(&id),
        "author": author,
        "license": "CC0 (from Poly Haven)",
        "page": format!("https://polyhaven.com/a/{}", encode(&id)),
    })
    .to_string())
}

impl Guest for PolyHaven {
    fn start() -> Result<(), String> {
        Ok(())
    }

    fn panel(_id: String, _values: String) -> Result<String, String> {
        Ok(json!({ "title": "Poly Haven", "controls": [
            { "kind": "note", "text": "Free models for any use (CC0), straight from Poly Haven. Open Shape Warehouse from the right-hand column to search them." },
            { "kind": "link", "label": "Support Poly Haven", "url": "https://www.patreon.com/polyhaven" }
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

shapecraft_plugin::export!(PolyHaven with_types_in shapecraft_plugin::bindings);
