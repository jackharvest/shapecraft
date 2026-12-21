//! Shape Warehouse: store plugins search a site's models, the host downloads the picked one into the library on
//! this computer, and the app imports it. Nothing here draws anything.
//!
//! The store protocol is two actions a store plugin answers through `run` (docs/plugins.md, "Stores"):
//! - `store.search` with `{"query", "page", "format"}` → a [`Page`] of [`Item`]s, or `{"open": url}` for a site
//!   without an API (the app opens it in the browser).
//! - `store.files` with `{"id", "format"}` → [`Files`]: what to download and which of them to import.
//!
//! The plugin never touches a file: the host downloads, checking every address (and every redirect) against the
//! plugin's network permissions, straight to disk with progress, and keeps each model in a folder of its own with
//! an `item.json` saying where it came from and under what license.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::manifest::Permissions;
use crate::net;

/// The most one downloaded file may be.
pub const MOST_FILE: u64 = 4 << 30;
/// The most a thumbnail may be.
pub const MOST_THUMB: u64 = 8 << 20;
/// The most files one model may have (a glTF with its textures).
pub const MOST_FILES: usize = 64;
/// Redirects followed (each one checked against the permissions).
const MOST_REDIRECTS: usize = 6;

/// One model in a store's search results.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub author: String,
    pub license: String,
    /// A picture of it (https, on one of the plugin's hosts).
    pub thumbnail: String,
    /// The kinds of file it comes as ("glb", "stl").
    pub formats: Vec<String>,
    /// Its page on the site.
    pub page: String,
    /// One more short line ("1.2 MB", "40k triangles").
    pub detail: String,
}

/// A page of search results.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Page {
    pub items: Vec<Item>,
    /// What to send as `page` for more, if there are more.
    pub next: Option<String>,
    /// A browser store: the address to open instead.
    pub open: Option<String>,
    /// A line to show over the results ("Popular this week").
    pub note: String,
}

/// One file to download.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileRef {
    pub url: String,
    /// Where it goes in the model's folder ("textures/wood.jpg"); from the address when empty.
    pub name: String,
    /// Its size when the site says (for the progress bar).
    pub size: Option<u64>,
}

/// What to download for a model, and which file to import.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Files {
    pub files: Vec<FileRef>,
    /// The name (as in `files`) to import; the first file when empty.
    pub main: String,
    /// What the file's numbers are in when the file itself is wrong about it ("mm" for museum glTFs).
    pub units: Option<String>,
    pub title: String,
    pub author: String,
    pub license: String,
    pub page: String,
}

impl Page {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut p: Page = serde_json::from_str(text).map_err(|e| format!("the store's answer couldn't be read ({e})"))?;
        p.items.retain(|i| !i.id.is_empty() && i.id.len() <= 512);
        p.items.truncate(200);
        for i in &mut p.items {
            i.title = short(&i.title, 120);
            i.author = short(&i.author, 80);
            i.license = short(&i.license, 60);
            i.detail = short(&i.detail, 80);
            i.formats.retain(|f| !f.is_empty() && f.len() <= 8);
            i.formats.iter_mut().for_each(|f| *f = f.to_ascii_lowercase());
        }
        p.open = p.open.filter(|u| u.starts_with("https://"));
        p.note = short(&p.note, 120);
        Ok(p)
    }
}

impl Files {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut f: Files = serde_json::from_str(text).map_err(|e| format!("the store's answer couldn't be read ({e})"))?;
        if f.files.is_empty() {
            return Err("the store didn't say what to download".into());
        }
        if f.files.len() > MOST_FILES {
            return Err(format!("the model has too many files ({} at most)", MOST_FILES));
        }
        for file in &mut f.files {
            if file.name.trim().is_empty() {
                let path = file.url.split(['?', '#']).next().unwrap_or("");
                file.name = path.rsplit('/').next().unwrap_or("").to_string();
            }
            file.name = safe_rel(&file.name).ok_or_else(|| format!("the store named a file badly ({})", file.name))?;
        }
        if f.main.is_empty() {
            f.main = f.files[0].name.clone();
        } else {
            f.main = safe_rel(&f.main).ok_or("the store named the file to import badly")?;
            if !f.files.iter().any(|x| x.name == f.main) {
                return Err("the file to import isn't among the downloads".into());
            }
        }
        f.units = f.units.filter(|u| matches!(u.as_str(), "mm" | "cm" | "m" | "in" | "ft"));
        f.title = short(&f.title, 120);
        f.author = short(&f.author, 80);
        f.license = short(&f.license, 60);
        Ok(f)
    }
}

fn short(s: &str, n: usize) -> String {
    s.trim().chars().filter(|c| !c.is_control()).take(n).collect()
}

/// A file name inside a model's folder: plain parts only (no "..", no absolute paths, no odd characters).
pub fn safe_rel(name: &str) -> Option<String> {
    let decoded = percent_decode(name);
    let parts: Vec<String> = decoded
        .split(['/', '\\'])
        .filter(|p| !p.is_empty() && *p != ".")
        .map(|p| p.chars().map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c }).collect::<String>())
        .collect();
    let ok = !parts.is_empty() && parts.len() <= 6 && parts.iter().all(|p| p != ".." && p.len() <= 120 && !p.trim().is_empty());
    ok.then(|| parts.join("/"))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(v)) => {
                out.push(v);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Opens `url`, following redirects while each stays allowed. Gives the answer with its body still to read.
fn open(perms: &Permissions, url: &str, timeout: Duration) -> Result<ureq::http::Response<ureq::Body>, String> {
    let mut url = url.to_string();
    for _ in 0..=MOST_REDIRECTS {
        let a = net::allowed(perms, &url)?;
        let agent = net::agent(timeout);
        let resp = agent.get(&url).call().map_err(|e| net::describe(&e, &a.host))?;
        let status = resp.status().as_u16();
        if (300..400).contains(&status) {
            let to =
                resp.headers().get("location").and_then(|v| v.to_str().ok()).ok_or_else(|| format!("{}: a redirect to nowhere", a.host))?;
            url = absolute(&url, to);
            continue;
        }
        if status != 200 {
            return Err(format!("{} answered {status}", a.host));
        }
        return Ok(resp);
    }
    Err("too many redirects".into())
}

/// A redirect's address made whole.
fn absolute(from: &str, to: &str) -> String {
    if to.contains("://") {
        return to.to_string();
    }
    let (scheme, rest) = from.split_once("://").unwrap_or(("https", from));
    let host = rest.split('/').next().unwrap_or("");
    if let Some(path) = to.strip_prefix("//") {
        return format!("{scheme}://{path}");
    }
    if to.starts_with('/') {
        return format!("{scheme}://{host}{to}");
    }
    let base = from.split(['?', '#']).next().unwrap_or(from);
    let dir = base.rsplit_once('/').map_or(base, |(d, _)| d);
    format!("{dir}/{to}")
}

/// A small download kept in memory (a thumbnail).
pub fn get_small(perms: &Permissions, url: &str) -> Result<Vec<u8>, String> {
    let mut resp = open(perms, url, Duration::from_secs(30))?;
    let mut body = Vec::new();
    resp.body_mut()
        .with_config()
        .limit(MOST_THUMB)
        .reader()
        .read_to_end(&mut body)
        .map_err(|e| format!("the picture couldn't be read ({e})"))?;
    Ok(body)
}

/// Downloads `url` to `dest` (through `dest.part`, renamed when whole). `progress(done, total)` is called as it
/// goes; returning false stops it. Gives the size.
pub fn download(perms: &Permissions, url: &str, dest: &Path, progress: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<u64, String> {
    let mut resp = open(perms, url, Duration::from_secs(60 * 60))?;
    let total = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
    if total.is_some_and(|t| t > MOST_FILE) {
        return Err("the file is bigger than 4 GB".into());
    }
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("couldn't make {}: {e}", dir.display()))?;
    }
    let part = dest.with_extension(format!("{}.part", dest.extension().and_then(|e| e.to_str()).unwrap_or("")));
    let mut out = std::fs::File::create(&part).map_err(|e| format!("couldn't write {}: {e}", part.display()))?;
    let mut reader = resp.body_mut().with_config().limit(MOST_FILE).reader();
    let mut buf = vec![0u8; 256 << 10];
    let mut done = 0u64;
    let result = loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break Ok(done),
            Ok(n) => n,
            Err(e) => break Err(format!("the download stopped ({e})")),
        };
        if let Err(e) = out.write_all(&buf[..n]) {
            break Err(format!("couldn't write {}: {e}", part.display()));
        }
        done += n as u64;
        if !progress(done, total) {
            break Err("cancelled".into());
        }
    };
    drop(out);
    match result {
        Ok(n) => {
            std::fs::rename(&part, dest).map_err(|e| format!("couldn't keep {}: {e}", dest.display()))?;
            Ok(n)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

/// What the library keeps about a model (`item.json` in its folder).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// The store plugin's id ("" for a file picked up from the browser's downloads or a folder).
    pub store: String,
    /// The store's name for it, as shown when it was downloaded.
    pub store_name: String,
    pub id: String,
    pub title: String,
    pub author: String,
    pub license: String,
    pub page: String,
    /// The file to import, inside the folder.
    pub main: String,
    pub units: Option<String>,
    /// `thumb.*` in the folder, when there is one.
    pub thumbnail: String,
    pub size: u64,
    /// When it was downloaded and last brought into a project (ms since 1970).
    pub added: u64,
    pub used: u64,
    /// Project names it was brought into (newest first, at most 20).
    pub projects: Vec<String>,
}

/// The models downloaded on this computer, whatever project they went into.
#[derive(Clone, Debug)]
pub struct Library {
    pub root: PathBuf,
}

/// A model in the library: its folder and what's kept about it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub dir: PathBuf,
    pub kept: Kept,
}

impl Entry {
    pub fn main_file(&self) -> PathBuf {
        self.dir.join(&self.kept.main)
    }
}

impl Library {
    /// `SHAPECRAFT_WAREHOUSE`, else beside the plugins folder (`<config>/ShapeCraft/warehouse`).
    pub fn open() -> Option<Self> {
        if let Some(p) = std::env::var_os("SHAPECRAFT_WAREHOUSE") {
            return Some(Self { root: PathBuf::from(p) });
        }
        let plugins = crate::store::root()?;
        Some(Self { root: plugins.parent()?.join("warehouse") })
    }

    /// The folder a store's model goes in (`<store>/<id made safe>`).
    pub fn dir_for(&self, store: &str, id: &str) -> PathBuf {
        let safe: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).take(80).collect();
        // (Two ids that read alike once made safe stay apart.)
        let tag: String = sha256(id.as_bytes())[..4].iter().map(|b| format!("{b:02x}")).collect();
        self.root.join(if store.is_empty() { "files" } else { store }).join(format!("{safe}-{tag}"))
    }

    /// Every model kept, most recently used (or added) first.
    pub fn list(&self) -> Vec<Entry> {
        let mut out = Vec::new();
        for store in std::fs::read_dir(&self.root).into_iter().flatten().flatten() {
            for item in std::fs::read_dir(store.path()).into_iter().flatten().flatten() {
                let dir = item.path();
                let Ok(text) = std::fs::read_to_string(dir.join("item.json")) else { continue };
                let Ok(kept) = serde_json::from_str::<Kept>(&text) else { continue };
                if safe_rel(&kept.main).is_some() && dir.join(&kept.main).is_file() {
                    out.push(Entry { dir, kept });
                }
            }
        }
        out.sort_by_key(|e| std::cmp::Reverse(e.kept.used.max(e.kept.added)));
        out
    }

    /// The kept model of a store's item, if it's been downloaded.
    pub fn find(&self, store: &str, id: &str) -> Option<Entry> {
        let dir = self.dir_for(store, id);
        let kept: Kept = serde_json::from_str(&std::fs::read_to_string(dir.join("item.json")).ok()?).ok()?;
        dir.join(&kept.main).is_file().then_some(Entry { dir, kept })
    }

    pub fn save(&self, e: &Entry) -> Result<(), String> {
        std::fs::create_dir_all(&e.dir).map_err(|x| format!("couldn't make {}: {x}", e.dir.display()))?;
        let text = serde_json::to_string_pretty(&e.kept).map_err(|x| x.to_string())?;
        std::fs::write(e.dir.join("item.json"), text).map_err(|x| format!("couldn't write {}: {x}", e.dir.display()))
    }

    /// Notes that a model went into a project.
    pub fn used(&self, e: &mut Entry, project: &str, now_ms: u64) -> Result<(), String> {
        e.kept.used = now_ms;
        e.kept.projects.retain(|p| p != project);
        if !project.is_empty() {
            e.kept.projects.insert(0, project.to_string());
            e.kept.projects.truncate(20);
        }
        self.save(e)
    }

    /// Forgets a model (its folder and files).
    pub fn remove(&self, e: &Entry) -> Result<(), String> {
        if !e.dir.starts_with(&self.root) {
            return Err("that model isn't in the library".into());
        }
        std::fs::remove_dir_all(&e.dir).map_err(|x| format!("couldn't remove {}: {x}", e.dir.display()))
    }

    /// Everything the library holds on disk.
    pub fn size(&self) -> u64 {
        fn walk(p: &Path) -> u64 {
            std::fs::read_dir(p)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| match e.file_type() {
                    Ok(t) if t.is_dir() => walk(&e.path()),
                    _ => e.metadata().map(|m| m.len()).unwrap_or(0),
                })
                .sum()
        }
        walk(&self.root)
    }
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_answers_are_read_and_tidied() -> Result<(), String> {
        let p = Page::parse(
            r#"{"items":[{"id":"a","title":"Chair\n","formats":["GLB"]},{"id":"","title":"no id"}],"next":"2","open":"http://x"}"#,
        )?;
        assert_eq!(p.items.len(), 1);
        assert_eq!(p.items[0].title, "Chair");
        assert_eq!(p.items[0].formats, vec!["glb"]);
        assert_eq!(p.next.as_deref(), Some("2"));
        assert_eq!(p.open, None, "only https addresses open");
        let f = Files::parse(
            r#"{"files":[{"url":"https://dl.x.org/a/table.gltf?x=1"},{"url":"https://dl.x.org/t.jpg","name":"textures/t.jpg"}]}"#,
        )?;
        assert_eq!(f.main, "table.gltf");
        assert_eq!(f.files[1].name, "textures/t.jpg");
        assert!(Files::parse(r#"{"files":[{"url":"https://x.org/a","name":"../../evil"}]}"#).is_err());
        assert!(Files::parse(r#"{"files":[{"url":"https://x.org/a.stl"}],"main":"b.stl"}"#).is_err());
        assert!(Files::parse(r#"{"files":[]}"#).is_err());
        Ok(())
    }

    #[test]
    fn names_stay_inside_the_folder() {
        assert_eq!(safe_rel("a/b.glb").as_deref(), Some("a/b.glb"));
        assert_eq!(safe_rel("chair%20(1).glb").as_deref(), Some("chair (1).glb"));
        assert_eq!(safe_rel("/etc/passwd").as_deref(), Some("etc/passwd"));
        assert_eq!(safe_rel("a\\..\\b"), None);
        assert_eq!(safe_rel("%2e%2e/x"), None);
        assert_eq!(safe_rel(""), None);
    }

    #[test]
    fn redirects_are_made_whole() {
        assert_eq!(absolute("https://a.org/x/y?q", "/z"), "https://a.org/z");
        assert_eq!(absolute("https://a.org/x/y", "z"), "https://a.org/x/z");
        assert_eq!(absolute("https://a.org/x", "https://b.org/w"), "https://b.org/w");
        assert_eq!(absolute("https://a.org/x", "//c.org/w"), "https://c.org/w");
    }

    #[test]
    fn downloads_only_go_where_the_plugin_may() {
        let perms = Permissions { network: vec!["api.polyhaven.com".into()], ..Default::default() };
        let dir = std::env::temp_dir().join(format!("sc-wh-{}", std::process::id()));
        let r = download(&perms, "https://evil.example.com/x.glb", &dir.join("x.glb"), &mut |_, _| true);
        assert!(r.is_err_and(|e| e.contains("may not reach")));
        assert!(!dir.join("x.glb").exists());
    }

    #[test]
    fn the_library_keeps_and_lists_models() -> Result<(), String> {
        let root = std::env::temp_dir().join(format!("sc-wh-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let lib = Library { root: root.clone() };
        let dir = lib.dir_for("poly-haven", "wooden table/02");
        assert!(dir.starts_with(&root) && !dir.to_string_lossy().contains("table/02"));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("t.glb"), b"x").map_err(|e| e.to_string())?;
        let mut e = Entry {
            dir,
            kept: Kept { store: "poly-haven".into(), id: "wooden table/02".into(), main: "t.glb".into(), added: 5, ..Default::default() },
        };
        lib.save(&e)?;
        lib.used(&mut e, "Desk", 9)?;
        let found = lib.find("poly-haven", "wooden table/02").ok_or("not found")?;
        assert_eq!(found.kept.projects, vec!["Desk"]);
        assert_eq!(lib.list().len(), 1);
        lib.remove(&found)?;
        assert!(lib.list().is_empty());
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }
}
