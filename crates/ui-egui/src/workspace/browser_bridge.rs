//! Shape Warehouse's browser bridge in the app: ShapeCraft's browser extension (browser-extension/) hands over
//! what the person downloads on sites without an API, and it lands in the library and the open project.
//!
//! The server itself is `shapecraft_plugin_host::bridge`. Here: it runs while the setting is on, browsers asking
//! to pair get a card with Allow and Deny, files sent are checked, copied into the library (with their page's
//! title, author, license and picture) and brought into the open project, and the From Browser tab walks the
//! person through putting the extension in their browser.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use egui::{Align2, Color32, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use shapecraft_plugin_host::bridge::{Bridge, PairAsk, Sent, Status};
use shapecraft_plugin_host::manifest::Permissions;
use shapecraft_plugin_host::net;
use shapecraft_plugin_host::warehouse::{self as wh, Entry, Kept, Library};

use super::Workspace;
use crate::report::{Style, button};
use crate::theme::{self, Tokens, radius};

/// The extension's files, as this version of the app speaks to it (written out for "Load unpacked").
const EXTENSION: &[(&str, &[u8])] = &[
    ("manifest.json", include_bytes!("../../../../browser-extension/manifest.json")),
    ("background.js", include_bytes!("../../../../browser-extension/background.js")),
    ("content.js", include_bytes!("../../../../browser-extension/content.js")),
    ("content.css", include_bytes!("../../../../browser-extension/content.css")),
    ("sites.js", include_bytes!("../../../../browser-extension/sites.js")),
    ("brand.js", include_bytes!("../../../../browser-extension/brand.js")),
    ("art.js", include_bytes!("../../../../browser-extension/art.js")),
    ("popup.html", include_bytes!("../../../../browser-extension/popup.html")),
    ("popup.js", include_bytes!("../../../../browser-extension/popup.js")),
    ("popup.css", include_bytes!("../../../../browser-extension/popup.css")),
    ("icons/16.png", include_bytes!("../../../../browser-extension/icons/16.png")),
    ("icons/32.png", include_bytes!("../../../../browser-extension/icons/32.png")),
    ("icons/48.png", include_bytes!("../../../../browser-extension/icons/48.png")),
    ("icons/128.png", include_bytes!("../../../../browser-extension/icons/128.png")),
    ("README.txt", include_bytes!("../../../../browser-extension/README.txt")),
];

static BRIDGE: Mutex<Option<Bridge>> = Mutex::new(None);

fn bridge<R>(f: impl FnOnce(&Bridge) -> R) -> Option<R> {
    BRIDGE.lock().ok()?.as_ref().map(f)
}

thread_local! {
    static LOCAL: RefCell<Local> = RefCell::new(Local::default());
}

fn local<R>(f: impl FnOnce(&mut Local) -> R) -> R {
    LOCAL.with(|l| f(&mut l.borrow_mut()))
}

#[derive(Default)]
struct Local {
    /// When starting last failed (tried again after a while), and why.
    failed: Option<(f64, String)>,
    /// Files being copied into the library.
    copying: Vec<(Sent, Receiver<Result<Entry, String>>)>,
    /// Copied, waiting for the project to be free to take them.
    ready: Vec<(Sent, Entry)>,
    /// The person asked for the setup steps (they stay until a browser pairs or they're closed).
    setting_up: bool,
    /// Where the extension was written for "Load unpacked".
    written: Option<PathBuf>,
    /// The project name last told to the bridge.
    told: Option<Option<String>>,
    /// The pairing request last brought to the person's attention.
    noticed: Option<u64>,
}

/// Every frame, at the app's level (a project open or not): runs the bridge while `on`, asks about pairing,
/// and brings in what arrived. Gives messages to show.
pub(crate) fn frame(ui: &mut Ui, on: bool, now: f64, mut ws: Option<&mut Workspace>) -> Vec<String> {
    let mut toasts = Vec::new();
    let running = bridge(|_| ()).is_some();
    if on && !running {
        let due = local(|l| l.failed.as_ref().is_none_or(|(at, _)| now - at > 15.0));
        if due {
            start(ui.ctx(), now);
        }
    } else if !on && running {
        if let Ok(mut b) = BRIDGE.lock() {
            *b = None;
        }
        local(|l| l.setting_up = false);
    }
    if !on {
        return toasts;
    }

    // The extension says where things will go.
    let project = ws.as_deref().map(|w| w.session.doc.name.clone());
    if local(|l| l.told.as_ref() != Some(&project)) {
        bridge(|b| b.set_project(project.clone()));
        local(|l| l.told = Some(project));
    }

    // A browser asking to pair.
    if let Some(ask) = bridge(Bridge::pair_asks).and_then(|v| v.into_iter().next()) {
        if local(|l| l.noticed.replace(ask.id) != Some(ask.id)) {
            // The code is to be checked here: come forward (where the system won't allow it, the taskbar button asks).
            attention(ui.ctx());
        }
        match pair_card(ui, &ask) {
            Some(true) => {
                if let Some(Err(e)) = bridge(|b| b.answer(ask.id, true)) {
                    toasts.push(e);
                } else {
                    local(|l| l.setting_up = false);
                    toasts.push(crate::i18n::tr("{} is connected to ShapeCraft").replacen("{}", &ask.browser, 1));
                }
            }
            Some(false) => {
                let _ = bridge(|b| b.answer(ask.id, false));
            }
            None => {}
        }
    }

    // Files sent: copied into the library on a thread each.
    for sent in bridge(Bridge::take_sent).unwrap_or_default() {
        bridge(|b| b.set_status(sent.id, Status::Working));
        let (tx, rx) = channel();
        let Some(lib) = super::warehouse::library() else {
            bridge(|b| b.set_status(sent.id, Status::Failed { message: "ShapeCraft has no library folder".into() }));
            continue;
        };
        let store = store_for(&sent.page.host()).unwrap_or_else(|| {
            let host = sent.page.host();
            (
                "browser".to_string(),
                if sent.page.site.is_empty() { host.trim_start_matches("www.").to_string() } else { sent.page.site.clone() },
            )
        });
        let s2 = sent.clone();
        let spawned = std::thread::Builder::new().name("warehouse-from-browser".into()).spawn(move || {
            let _ = tx.send(keep(&lib, &s2, store));
        });
        match spawned {
            Ok(_) => local(|l| l.copying.push((sent, rx))),
            Err(e) => {
                bridge(|b| b.set_status(sent.id, Status::Failed { message: format!("couldn't start: {e}") }));
            }
        }
    }
    let done: Vec<(Sent, Result<Entry, String>)> = local(|l| {
        let mut out = Vec::new();
        l.copying.retain(|(sent, rx)| match rx.try_recv() {
            Ok(r) => {
                out.push((sent.clone(), r));
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => {
                out.push((sent.clone(), Err("the copy stopped".into())));
                false
            }
        });
        out
    });
    for (sent, r) in done {
        super::warehouse::library_changed();
        match r {
            Ok(entry) if sent.place && ws.is_some() => local(|l| l.ready.push((sent, entry))),
            Ok(entry) => {
                let title = entry.kept.title.clone();
                if let Some(w) = ws.as_deref_mut() {
                    super::warehouse::show_sent(w, &entry.kept.store, entry.dir.clone());
                }
                bridge(|b| b.set_status(sent.id, Status::Done { project: None, title: title.clone() }));
                toasts.push(crate::i18n::tr("{} is in your Shape Warehouse library").replacen("{}", &title, 1));
            }
            Err(message) => {
                toasts.push(crate::i18n::tr_s(&message));
                bridge(|b| b.set_status(sent.id, Status::Failed { message }));
            }
        }
    }
    if local(|l| !l.copying.is_empty() || !l.ready.is_empty()) {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }

    // Into the project, one at a time (an import that's running is waited for).
    if let Some(w) = ws.as_deref_mut()
        && w.importing.is_none()
        && let Some((sent, entry)) = local(|l| (!l.ready.is_empty()).then(|| l.ready.remove(0)))
    {
        let name = import_name(&entry);
        super::warehouse::insert_entry(w, &entry, name);
        // Where it came from, beside it: its site's tab in Shape Warehouse.
        super::warehouse::show_sent(w, &entry.kept.store, entry.dir.clone());
        let project = w.session.doc.name.clone();
        bridge(|b| b.set_status(sent.id, Status::Done { project: Some(project), title: entry.kept.title.clone() }));
        // The person sent it from the browser to see it here.
        attention(ui.ctx());
    } else if ws.is_none() {
        // The project closed while it was copying: it stays in the library.
        for (sent, entry) in local(|l| std::mem::take(&mut l.ready)) {
            bridge(|b| b.set_status(sent.id, Status::Done { project: None, title: entry.kept.title.clone() }));
        }
    }
    toasts
}

/// Brings the window forward; where the system doesn't let a background app do that (Windows), its taskbar button
/// flashes instead.
fn attention(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
}

fn start(ctx: &egui::Context, now: f64) {
    let Some(lib) = Library::open() else {
        local(|l| l.failed = Some((now, "ShapeCraft has no library folder".into())));
        return;
    };
    let wake_ctx = ctx.clone();
    match Bridge::start(&lib.root, env!("CARGO_PKG_VERSION"), Box::new(move || wake_ctx.request_repaint())) {
        Ok(b) => {
            if local(|l| l.setting_up) {
                b.open_pairing();
            }
            // Refresh the extension's folder, so a browser that loaded it gets this version's files when it restarts
            // (a few small files: quick enough here).
            match write_extension() {
                Ok(dir) => local(|l| l.written = Some(dir)),
                Err(e) => log::warn!("{e}"),
            }
            if let Ok(mut slot) = BRIDGE.lock() {
                *slot = Some(b);
            }
            local(|l| l.failed = None);
        }
        Err(e) => {
            log::warn!("{e}");
            local(|l| l.failed = Some((now, e)));
        }
    }
}

/// The store plugin whose site this is (its id and tab name), if it's installed.
fn store_for(host: &str) -> Option<(String, String)> {
    let bare = |h: &str| h.trim_start_matches("www.").to_ascii_lowercase();
    let host = bare(host);
    if host.is_empty() {
        return None;
    }
    crate::plugins::stores().into_iter().find_map(|m| {
        let st = m.store.as_ref()?;
        let site = bare(&net::parse(&st.site).ok()?.host);
        (site == host || host.ends_with(&format!(".{site}")))
            .then(|| (m.id.clone(), if st.tab.is_empty() { m.name.clone() } else { st.tab.clone() }))
    })
}

/// Checks a sent file and copies it into the library with what its page said. (On a thread.)
fn keep(lib: &Library, sent: &Sent, (store, store_name): (String, String)) -> Result<Entry, String> {
    let path = sent.path.canonicalize().map_err(|_| "The browser's download isn't there any more".to_string())?;
    let meta = std::fs::metadata(&path).map_err(|e| format!("couldn't read the download: {e}"))?;
    if !meta.is_file() {
        return Err("That isn't a file".into());
    }
    let ext = path.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
    if !super::warehouse::KINDS.contains(&ext.as_str()) {
        return Err(if ext.is_empty() {
            "ShapeCraft can't open that kind of file".to_string()
        } else {
            crate::i18n::tr("ShapeCraft can't open .{} files yet").replacen("{}", &ext, 1)
        });
    }
    if meta.len() > wh::MOST_FILE {
        return Err("The file is bigger than 4 GB".into());
    }
    // A site's "download all" can be only pictures: say so before it's kept.
    if ext == "zip" && !shapecraft_engine::zip_has_model(&path)? {
        return Err("That download holds no model files, only pictures or documents. Pick one of the model's own files instead.".into());
    }
    // The name the site gave it, not the browser's numbered copy ("part (1).stl").
    let file = if sent.name.is_empty() {
        path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
    } else {
        sent.name.clone()
    };
    let mut name = wh::safe_rel(&file).unwrap_or_else(|| format!("model.{ext}"));
    let mut id = if sent.page.url.is_empty() { path.to_string_lossy().into_owned() } else { format!("{}|{name}", sent.page.url) };
    // The same file from the same page again (the browser names a second copy "part (1).stl"): it keeps its first
    // name and place, so the library holds it once.
    if !sent.page.url.is_empty()
        && let Some(old) = lib.list().into_iter().find(|e| {
            e.kept.store == store
                && e.kept.page == sent.page.url
                && e.kept.size == meta.len()
                && same_bytes(&e.dir.join(&e.kept.main), &path)
        })
    {
        if sent.name.is_empty() {
            name = old.kept.main;
        }
        id = old.kept.id;
    }
    let dir = lib.dir_for(&store, &id);
    // Sent again: the new copy takes the old one's place.
    if dir.starts_with(&lib.root) && dir.exists() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("couldn't make {}: {e}", dir.display()))?;
    let part = dir.join(format!("{name}.part"));
    let copied = std::fs::copy(&path, &part).and_then(|_| std::fs::rename(&part, dir.join(&name)));
    if let Err(e) = copied {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(format!("couldn't copy the download: {e}"));
    }
    let mut thumbnail = picture(&sent.page.thumbnail, &dir);
    // A site that keeps its pictures from other programs: the copy the page sent.
    if thumbnail.is_empty()
        && let Some(bytes) = sent.page.picture_bytes()
        && image_like(&bytes)
        && std::fs::write(dir.join("thumb.img"), &bytes).is_ok()
    {
        thumbnail = "thumb.img".into();
    }
    let stem = Path::new(&name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let entry = Entry {
        dir: dir.clone(),
        kept: Kept {
            store,
            store_name,
            id,
            title: if sent.page.title.is_empty() { stem } else { sent.page.title.clone() },
            author: sent.page.author.clone(),
            license: sent.page.license.clone(),
            page: sent.page.url.clone(),
            main: name,
            units: None,
            thumbnail,
            size: meta.len(),
            added: super::warehouse::now_millis(),
            used: 0,
            projects: Vec::new(),
        },
    };
    if let Err(e) = lib.save(&entry) {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(e);
    }
    Ok(entry)
}

/// Whether two files hold the same bytes (read side by side, a little at a time).
fn same_bytes(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let (Ok(fa), Ok(fb)) = (std::fs::File::open(a), std::fs::File::open(b)) else { return false };
    let (mut ra, mut rb) = (std::io::BufReader::new(fa), std::io::BufReader::new(fb));
    let (mut ba, mut bb) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
    loop {
        let Ok(n) = ra.read(&mut ba) else { return false };
        if n == 0 {
            return rb.read(&mut bb).is_ok_and(|m| m == 0);
        }
        if rb.read_exact(&mut bb[..n]).is_err() || ba[..n] != bb[..n] {
            return false;
        }
    }
}

/// The page's picture of the model, kept beside it ("" when there's none or it couldn't be had).
fn picture(url: &str, dir: &Path) -> String {
    let Ok(a) = net::parse(url) else { return String::new() };
    if !a.https || net::is_local(&a.host) {
        return String::new();
    }
    let perms = Permissions { network: vec![a.host], ..Default::default() };
    match wh::get_small(&perms, url) {
        Ok(bytes) if image_like(&bytes) && std::fs::write(dir.join("thumb.img"), &bytes).is_ok() => "thumb.img".into(),
        _ => String::new(),
    }
}

fn image_like(b: &[u8]) -> bool {
    b.starts_with(&[0x89, b'P', b'N', b'G'])
        || b.starts_with(&[0xff, 0xd8])
        || (b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP")
}

/// What the model is called in the project: the page's title for a whole model (an archive, a 3MF project) or a
/// file named like a code; the file's own name when a page offers several named parts.
fn import_name(e: &Entry) -> String {
    let path = Path::new(&e.kept.main);
    let ext = path.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let letters = stem.chars().filter(|c| c.is_alphabetic()).count();
    let code_like = letters < 3 || (stem.len() >= 16 && stem.chars().all(|c| c.is_ascii_hexdigit() || c == '-' || c == '_'));
    if matches!(ext.as_str(), "zip" | "3mf") || code_like || e.kept.title.is_empty() { e.kept.title.clone() } else { stem }
}

/// The card for a browser asking to pair; Some(allow) once answered.
fn pair_card(ui: &mut Ui, ask: &PairAsk) -> Option<bool> {
    let ctx = ui.ctx().clone();
    let full = ctx.content_rect();
    let w = (full.width() - 24.0).min(440.0);
    let card = Rect::from_center_size(pos2(full.center().x, full.top() + 120.0), vec2(w, 118.0));
    let mut answer = None;
    egui::Area::new(egui::Id::unique("bridge-pair")).order(egui::Order::Foreground).fixed_pos(card.min).show(&ctx, |ui| {
        let (rect, _) = ui.allocate_exact_size(card.size(), Sense::click());
        let p = ui.painter();
        p.rect_filled(rect.translate(vec2(0.0, 5.0)), radius(12), Color32::from_black_alpha(80));
        p.rect_filled(rect, radius(12), Tokens::panel());
        p.rect_stroke(rect, radius(12), Stroke::new(1.0, Tokens::panel_border()), StrokeKind::Inside);
        let title = crate::i18n::tr("{} wants to send models to ShapeCraft").replacen("{}", &ask.browser, 1);
        p.text(pos2(rect.left() + 18.0, rect.top() + 24.0), Align2::LEFT_CENTER, title, theme::strong(14.0), Tokens::text_strong());
        p.text(
            pos2(rect.left() + 18.0, rect.top() + 46.0),
            Align2::LEFT_CENTER,
            crate::i18n::tr("Allow it if your browser shows the same code:"),
            theme::body(12.5),
            Tokens::text_dim(),
        );
        // The code, big and spaced, like a phone's pairing code.
        let spaced: String = ask.code.chars().flat_map(|c| [c, ' ']).collect::<String>().trim_end().to_string();
        p.text(pos2(rect.left() + 18.0, rect.bottom() - 28.0), Align2::LEFT_CENTER, spaced, theme::strong(24.0), Tokens::text_strong());
        let (go, r) = button(ui, rect.right() - 16.0, rect.bottom() - 28.0, "Allow", Style::Primary, true);
        let (no, _) = button(ui, r.left() - 8.0, rect.bottom() - 28.0, "Deny", Style::Plain, true);
        if go {
            answer = Some(true);
        } else if no {
            answer = Some(false);
        }
    });
    answer
}

/// Writes the extension out for the browser's "Load unpacked" (the folder beside the library); gives the folder.
fn write_extension() -> Result<PathBuf, String> {
    let lib = Library::open().ok_or("ShapeCraft has no library folder")?;
    let dir = lib.root.parent().map_or_else(|| lib.root.join("browser-extension"), |p| p.join("browser-extension"));
    for (name, bytes) in EXTENSION {
        let path = dir.join(name);
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("couldn't make {}: {e}", d.display()))?;
        }
        std::fs::write(&path, bytes).map_err(|e| format!("couldn't write {}: {e}", path.display()))?;
    }
    Ok(dir)
}

/// The control channel's `ui.bridge` (see app.rs): what the From Browser tab's buttons and the pairing card do.
pub(crate) fn control(params: &serde_json::Value) -> Result<serde_json::Value, String> {
    use serde_json::Value;
    if params.get("setup").and_then(Value::as_bool) == Some(true) {
        local(|l| l.setting_up = true);
        bridge(Bridge::open_pairing);
        let dir = write_extension()?;
        local(|l| l.written = Some(dir));
    }
    if params.get("off").and_then(Value::as_bool) == Some(true) {
        if let Some(Err(e)) = bridge(Bridge::forget_all) {
            return Err(e);
        }
        local(|l| l.setting_up = false);
    }
    if let Some(allow) = params.get("answer").and_then(Value::as_bool) {
        let ask = bridge(Bridge::pair_asks).and_then(|v| v.into_iter().next()).ok_or("no browser is asking to pair")?;
        bridge(|b| b.answer(ask.id, allow)).ok_or("the bridge isn't running")??;
        if allow {
            local(|l| l.setting_up = false);
        }
    }
    let asks: Vec<Value> = bridge(Bridge::pair_asks)
        .unwrap_or_default()
        .into_iter()
        .map(|a| serde_json::json!({ "browser": a.browser, "code": a.code }))
        .collect();
    Ok(serde_json::json!({
        "running": bridge(|_| ()).is_some(),
        "port": bridge(Bridge::port),
        "pairing": bridge(Bridge::pairing_open).unwrap_or(false),
        "paired": bridge(Bridge::paired).unwrap_or(0),
        "asks": asks,
        "setting_up": local(|l| l.setting_up),
        "copying": local(|l| l.copying.len()),
        "waiting": local(|l| l.ready.len()),
        "error": local(|l| l.failed.as_ref().map(|(_, e)| e.clone())),
        "folder": local(|l| l.written.as_ref().map(|d| d.display().to_string())),
    }))
}

/// The From Browser tab's part about the extension; gives where the rest starts.
pub(super) fn section(ws: &mut Workspace, ui: &mut Ui, x: f32, w: f32, mut top: f32) -> f32 {
    let p = ui.painter().clone();
    let on = ws.settings.warehouse_bridge;
    let paired = if on { bridge(Bridge::paired).unwrap_or(0) } else { 0 };
    let setting_up = local(|l| l.setting_up) && on;
    let card_top = top;
    // The card's height isn't known until it's drawn: drawn on a layer below, its background added after.
    let bg = p.add(egui::Shape::Noop);
    let mut y = top + 12.0;
    let ix = x + 12.0;
    let iw = w - 24.0;
    let text = |y: &mut f32, s: &str, size: f32, strong: bool, color: Color32| {
        let font = if strong { theme::strong(size) } else { theme::body(size) };
        let g = p.layout(crate::i18n::tr_s(s), font, color, iw);
        let h = g.size().y;
        p.galley(pos2(ix, *y), g, color);
        *y += h + 6.0;
    };
    let action = |ui: &mut Ui, y: &mut f32, label: &str, primary: bool| -> bool {
        let g = ui.painter().layout_no_wrap(crate::i18n::tr_s(label), theme::body(12.5), Color32::WHITE);
        let right = ix + g.size().x + 26.0;
        let (hit, _) = button(ui, right, *y + 13.0, label, if primary { Style::Primary } else { Style::Plain }, true);
        *y += 34.0;
        hit
    };
    if paired > 0 && !setting_up {
        let seen = bridge(Bridge::last_seen).unwrap_or(0);
        let fresh = seen > 0 && super::warehouse::now_millis().saturating_sub(seen) < 10 * 60 * 1000;
        p.circle_filled(pos2(ix + 5.0, y + 8.0), 4.5, if fresh { theme::fixed(0x34c759) } else { Tokens::text_faint() });
        let mut names = bridge(Bridge::browsers).unwrap_or_default();
        names.dedup();
        let who = names.join(", ");
        let head = if fresh { crate::i18n::tr("Connected to {}") } else { crate::i18n::tr("Paired with {}") }.replacen("{}", &who, 1);
        let g = p.layout_no_wrap(head, theme::strong(12.5), Tokens::text_strong());
        p.galley(pos2(ix + 16.0, y), g, Tokens::text_strong());
        y += 22.0;
        text(
            &mut y,
            "Click ShapeCraft's button beside a site's Download button, or just download: models from Printables, Thingiverse, MakerWorld, GrabCAD and Free3D come straight into your project.",
            12.0,
            false,
            Tokens::text_dim(),
        );
        let row = y;
        if action(ui, &mut y, "Connect Another Browser", false) {
            local(|l| l.setting_up = true);
            bridge(Bridge::open_pairing);
        }
        let g = p.layout_no_wrap(crate::i18n::tr_s("Connect Another Browser"), theme::body(12.5), Color32::WHITE);
        let off = crate::report::link(ui, pos2(ix + g.size().x + 40.0, row + 13.0), "Turn Off", "bridge-off");
        if ui.interact(off, ui.scope_id().with("bridge-off"), Sense::click()).clicked() {
            let _ = bridge(Bridge::forget_all);
            ws.settings.warehouse_bridge = false;
        }
    } else if setting_up {
        if !bridge(Bridge::pairing_open).unwrap_or(false) {
            bridge(Bridge::open_pairing);
        }
        text(&mut y, "Add ShapeCraft to your browser", 13.0, true, Tokens::text_strong());
        text(&mut y, "1. Get the extension's folder:", 12.0, false, Tokens::text());
        if action(ui, &mut y, "Show Extension Folder", true) {
            match write_extension() {
                Ok(dir) => {
                    super::warehouse::reveal_path(&dir);
                    local(|l| l.written = Some(dir));
                }
                Err(e) => ws.toast(crate::i18n::tr_s(&e)),
            }
        }
        text(&mut y, "2. In Chrome or Edge, open this page (copy it into the address bar):", 12.0, false, Tokens::text());
        for (addr, id) in [("chrome://extensions", "copy-chrome"), ("edge://extensions", "copy-edge")] {
            let r = Rect::from_min_size(pos2(ix, y), vec2(iw, 24.0));
            p.rect_filled(r, radius(6), Tokens::button());
            p.text(pos2(r.left() + 9.0, r.center().y), Align2::LEFT_CENTER, addr, theme::mono(12.0), Tokens::text_strong());
            let c = crate::report::link(ui, pos2(r.right() - 44.0, r.center().y), "Copy", id);
            if ui.interact(c.expand(4.0), ui.scope_id().with(id), Sense::click()).clicked() {
                ui.ctx().copy_text(addr.to_string());
                ws.toast(crate::i18n::tr("Copied"));
            }
            y += 30.0;
        }
        text(
            &mut y,
            "3. Turn on Developer mode (top right), click Load unpacked, and pick the browser-extension folder.",
            12.0,
            false,
            Tokens::text(),
        );
        text(
            &mut y,
            "4. Click ShapeCraft's button in the browser's toolbar (under the puzzle piece), then Connect.",
            12.0,
            false,
            Tokens::text(),
        );
        crate::report::spinner(&p, pos2(ix + 7.0, y + 8.0), ws.now);
        p.text(
            pos2(ix + 20.0, y + 8.0),
            Align2::LEFT_CENTER,
            crate::i18n::tr("Waiting for your browser…"),
            theme::body(12.0),
            Tokens::text_dim(),
        );
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        y += 24.0;
        let cancel = crate::report::link(ui, pos2(ix, y + 6.0), "Cancel", "bridge-cancel");
        if ui.interact(cancel, ui.scope_id().with("bridge-cancel"), Sense::click()).clicked() {
            local(|l| l.setting_up = false);
            bridge(Bridge::close_pairing);
            if paired == 0 {
                ws.settings.warehouse_bridge = false;
            }
        }
        y += 18.0;
    } else {
        text(&mut y, "Send models straight from your browser", 13.0, true, Tokens::text_strong());
        text(
            &mut y,
            "With ShapeCraft's extension in Chrome or Edge, a click on Printables, Thingiverse, MakerWorld, GrabCAD or Free3D puts the model right into your project, with its picture, maker and license.",
            12.0,
            false,
            Tokens::text_dim(),
        );
        if let Some((_, e)) = local(|l| l.failed.clone()).filter(|_| on) {
            text(&mut y, &e, 12.0, false, Tokens::danger());
        }
        if action(ui, &mut y, "Set Up Browser", true) {
            ws.settings.warehouse_bridge = true;
            local(|l| l.setting_up = true);
            bridge(Bridge::open_pairing);
        }
    }
    let card = Rect::from_min_max(pos2(x, card_top), pos2(x + w, y + 4.0));
    p.set(bg, egui::Shape::rect_filled(card, radius(10), Tokens::button().gamma_multiply(0.55)));
    top = card.bottom() + 12.0;
    top
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn entry(main: &str, title: &str) -> Entry {
        Entry { dir: PathBuf::new(), kept: Kept { main: main.into(), title: title.into(), ..Default::default() } }
    }

    /// The extension says it's out of date when its version isn't the app's: they move together.
    #[test]
    fn the_extension_is_this_version() {
        let manifest = EXTENSION.iter().find(|(name, _)| *name == "manifest.json").map(|(_, b)| *b).unwrap_or_default();
        let v: serde_json::Value = serde_json::from_slice(manifest).unwrap_or_default();
        assert_eq!(v["version"].as_str(), Some(env!("CARGO_PKG_VERSION")), "set browser-extension/manifest.json's version");
    }

    #[test]
    fn names_follow_what_the_file_is() {
        assert_eq!(import_name(&entry("Benchy.zip", "3D Benchy")), "3D Benchy");
        assert_eq!(import_name(&entry("plate.3mf", "Cable Clip")), "Cable Clip");
        assert_eq!(import_name(&entry("BonkersBenchy_PLA.stl", "3D Benchy")), "BonkersBenchy_PLA");
        assert_eq!(import_name(&entry("7f3a9b20c1d4e5f6a7b8.stl", "Hook")), "Hook");
        assert_eq!(import_name(&entry("12.stl", "Hook")), "Hook");
    }

    #[test]
    fn keeps_a_sent_file_with_its_page() {
        let root = std::env::temp_dir().join(format!("sc-bb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("benchy.stl");
        std::fs::write(&file, b"solid x\nendsolid x\n").unwrap();
        let lib = Library { root: root.join("lib") };
        let sent = Sent {
            id: 1,
            path: file.clone(),
            page: shapecraft_plugin_host::bridge::PageInfo {
                url: "https://www.printables.com/model/3161".into(),
                title: "3D Benchy".into(),
                author: "Prusa Research".into(),
                license: "CC0".into(),
                ..Default::default()
            },
            place: true,
            browser: "Chrome".into(),
            name: String::new(),
        };
        let e = keep(&lib, &sent, ("printables".into(), "Printables".into())).unwrap();
        assert_eq!((e.kept.title.as_str(), e.kept.author.as_str(), e.kept.store.as_str()), ("3D Benchy", "Prusa Research", "printables"));
        assert!(e.main_file().is_file() && file.is_file());
        assert_eq!(lib.list().len(), 1);
        // Sent again: one copy.
        keep(&lib, &sent, ("printables".into(), "Printables".into())).unwrap();
        assert_eq!(lib.list().len(), 1);
        // The browser's second copy ("benchy (1).stl") is the same file: still one, under its first name.
        let again = root.join("benchy (1).stl");
        std::fs::copy(&file, &again).unwrap();
        let e = keep(&lib, &Sent { path: again.clone(), ..sent.clone() }, ("printables".into(), "Printables".into())).unwrap();
        assert_eq!((lib.list().len(), e.kept.main.as_str()), (1, "benchy.stl"));
        // A first send already numbered by the browser keeps the name the site gave it.
        let other = root.join("gear (2).stl");
        std::fs::write(&other, b"solid gear\nendsolid gear\n").unwrap();
        let e =
            keep(&lib, &Sent { path: other, name: "gear.stl".into(), ..sent.clone() }, ("printables".into(), "Printables".into())).unwrap();
        assert_eq!(e.kept.main, "gear.stl");
        std::fs::remove_dir_all(&e.dir).unwrap();
        // A different file of the same size from that page is its own.
        std::fs::write(&again, b"solid y\nendsolid y\n").unwrap();
        keep(&lib, &Sent { path: again, ..sent.clone() }, ("printables".into(), "Printables".into())).unwrap();
        assert_eq!(lib.list().len(), 2);
        // What can't be opened is refused.
        let blend = root.join("x.blend");
        std::fs::write(&blend, b"BLENDER").unwrap();
        let err = keep(&lib, &Sent { path: blend, ..sent.clone() }, ("".into(), "".into())).unwrap_err();
        assert!(err.contains(".blend"), "{err}");
        let gone = keep(&lib, &Sent { path: root.join("none.stl"), ..sent }, ("".into(), "".into()));
        assert!(gone.is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
