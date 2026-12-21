//! Shape Warehouse (ours): models from anywhere, a click or a drag away, in History's column.
//!
//! Tabs: **Library** (every model downloaded on this computer, whatever project it went into, newest use first),
//! **Folders** (the person's own folders of models), **From Browser** (models just downloaded in the browser, only
//! once turned on), then one tab per store plugin (plugin-host `warehouse`). Store plugins only answer searches and
//! say what to download; this draws everything, downloads on threads of its own and imports through the same
//! threaded import as File ▸ Import, without the full-window card for quick ones. Nothing here runs until the
//! warehouse is opened: stores start on their first search.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Condvar, Mutex};

use egui::{Align2, Color32, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, pos2, vec2};
use glam::DVec3;
use serde_json::json;
use shapecraft_plugin_host::manifest::{Manifest, Permissions};
use shapecraft_plugin_host::warehouse::{self as wh, Entry, Files, Item, Kept, Library, Page};
use shapecraft_plugin_host::{Ticket, images};

use super::Workspace;
use crate::icons::{self, Icon};
use crate::theme::{self, Tokens, radius};

/// Files the warehouse can bring in (what Import File takes, minus projects and drawings).
pub const KINDS: &[&str] = &[
    "step", "stp", "x_t", "x_b", "sldprt", "iges", "igs", "stl", "obj", "3mf", "glb", "gltf", "zip", "prt", "par", "jt", "fbx", "dae",
    "ply", "3ds",
];

/// 3D files the stores' sites offer that ShapeCraft can't open yet: shown, but marked, so nothing is clicked in vain.
const NOT_YET: &[&str] =
    &["blend", "max", "c4d", "ma", "mb", "skp", "usdz", "usd", "usda", "usdc", "lwo", "ipt", "iam", "catpart", "catproduct", "f3d", "3dm"];

const LIBRARY: &str = "library";
const FOLDERS: &str = "folders";
const BROWSER: &str = "browser";

/// A model being dragged from the warehouse onto the view.
#[derive(Clone, Debug)]
pub struct Dragged {
    pub path: PathBuf,
    pub units: Option<String>,
    pub name: String,
    /// The library entry's folder, to note the use.
    pub entry: Option<PathBuf>,
}

/// Whether Shape Warehouse shows in this app (computers for now; tablets once it's been tried there).
pub fn offered() -> bool {
    !crate::tablet::touch_ui()
}

/// The small "New" tag beside the button, right-aligned at `right_mid`.
pub fn new_tag(p: &egui::Painter, right_mid: egui::Pos2) {
    let g = p.layout_no_wrap(crate::i18n::tr("New").to_string(), theme::strong(10.0), Color32::WHITE);
    let r = Rect::from_min_size(pos2(right_mid.x - g.size().x - 12.0, right_mid.y - 8.5), vec2(g.size().x + 12.0, 17.0));
    p.rect_filled(r, radius(9), Tokens::accent());
    p.galley(pos2(r.left() + 6.0, r.center().y - g.size().y / 2.0), g, Color32::WHITE);
}

// ——— State kept for the app's life (the library is the computer's, not a project's) ———

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

#[derive(Default)]
struct State {
    lib: Option<Library>,
    /// The library's models, read again after a download or removal.
    entries: Option<Vec<Entry>>,
    /// What's typed in each tab's search.
    query: HashMap<String, String>,
    /// Each store's results, for the query searched.
    results: HashMap<String, Results>,
    thumbs: Thumbs,
    jobs: Vec<Job>,
    /// Files in the person's folders and in Downloads, read again every few seconds while shown.
    scans: HashMap<String, (f64, Vec<Found>)>,
    /// Downloads already there when From Browser was first shown this run (the rest get "New").
    seen_downloads: Option<std::collections::HashSet<PathBuf>>,
    folder_pick: crate::dialogs::Pick,
    /// A card's menu: its key and where.
    menu: Option<(String, egui::Pos2, f64)>,
    /// The tab last scrolled into sight.
    shown_tab: String,
    /// A model just sent from a browser: marked New in its tab, and scrolled to once.
    spot: Option<PathBuf>,
    spot_scroll: bool,
    /// The tab strip's scroll, and where an arrow asked it to go.
    tab_off: f32,
    tab_to: Option<f32>,
}

#[derive(Default)]
struct Results {
    query: String,
    items: Vec<Item>,
    next: Option<String>,
    note: String,
    error: Option<String>,
    /// A search (or the next page) on its way: whether it's more of the same.
    asking: Option<(Ticket, bool)>,
    /// Where a browser store's last search went.
    opened: Option<String>,
    /// When the query last changed (searches wait for typing to pause).
    typed_at: f64,
}

/// A file found in a folder or in Downloads.
#[derive(Clone)]
struct Found {
    path: PathBuf,
    name: String,
    ext: String,
    size: u64,
    modified: u64,
}

/// A store model being fetched: first its file list from the plugin, then the files on a thread.
struct Job {
    store: String,
    item: Item,
    stage: JobStage,
    /// Bring it in once it's here (and where: a drop on the view).
    insert: Option<Option<DVec3>>,
}

enum JobStage {
    Asking(Ticket),
    Fetching { done: Arc<AtomicU64>, total: Arc<AtomicU64>, cancel: Arc<AtomicBool>, rx: Receiver<Result<Entry, String>> },
    Failed(String, f64),
}

// ——— Thumbnails: fetched and decoded on a few threads, made textures here ———

enum Thumb {
    Loading,
    Ready(TextureHandle),
    Failed,
}

#[derive(Clone)]
enum Source {
    Web(Permissions, String),
    File(PathBuf),
}

/// Pictures waiting to be fetched (newest asked first), and the bell that wakes the workers.
type Queue = Arc<(Mutex<VecDeque<(String, Source)>>, Condvar)>;
/// A fetched picture (none if it couldn't be had), by its key.
type Fetched = (String, Option<images::Picture>);

#[derive(Default)]
struct Thumbs {
    map: HashMap<String, Thumb>,
    queue: Option<Queue>,
    done: Option<Receiver<Fetched>>,
}

impl Thumbs {
    fn get(&mut self, ctx: &egui::Context, key: &str, source: impl FnOnce() -> Option<Source>) -> Option<TextureHandle> {
        self.take(ctx);
        match self.map.get(key) {
            Some(Thumb::Ready(t)) => return Some(t.clone()),
            Some(Thumb::Loading) => {
                // (Nothing else wakes the window when a picture arrives.)
                ctx.request_repaint_after(std::time::Duration::from_millis(150));
                return None;
            }
            Some(_) => return None,
            None => {}
        }
        let Some(src) = source() else {
            self.map.insert(key.to_string(), Thumb::Failed);
            return None;
        };
        self.map.insert(key.to_string(), Thumb::Loading);
        ctx.request_repaint_after(std::time::Duration::from_millis(150));
        let queue = self.start();
        if let Ok(mut q) = queue.0.lock() {
            q.push_back((key.to_string(), src));
            queue.1.notify_one();
        }
        None
    }

    /// The queue, with its four workers started on first use.
    fn start(&mut self) -> Queue {
        if let Some(q) = &self.queue {
            return q.clone();
        }
        let q: Queue = Arc::default();
        let (tx, rx) = channel::<Fetched>();
        for n in 0..4 {
            let (q, tx) = (q.clone(), tx.clone());
            let _ = std::thread::Builder::new().name(format!("warehouse-thumbs-{n}")).spawn(move || {
                loop {
                    // (Asleep until there's a picture to fetch.)
                    let job = q.0.lock().ok().and_then(|mut list| {
                        while list.is_empty() {
                            list = q.1.wait(list).ok()?;
                        }
                        list.pop_back()
                    });
                    let Some((key, src)) = job else { return };
                    let bytes = match src {
                        Source::Web(perms, url) => wh::get_small(&perms, &url).ok(),
                        Source::File(p) => std::fs::read(p).ok(),
                    };
                    // Small enough to draw quickly at card size.
                    let pic = bytes.and_then(|b| images::decode(&b).ok()).and_then(|p| images::fit(&p, 256, 192).ok());
                    if tx.send((key, pic)).is_err() {
                        return;
                    }
                }
            });
        }
        self.queue = Some(q.clone());
        self.done = Some(rx);
        q
    }

    fn take(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.done else { return };
        while let Ok((key, pic)) = rx.try_recv() {
            let t = pic.map(|p| {
                let img = egui::ColorImage::from_rgba_unmultiplied([p.width as usize, p.height as usize], &p.pixels);
                Thumb::Ready(ctx.load_texture(format!("wh-{key}"), img, egui::TextureOptions::LINEAR))
            });
            self.map.insert(key, t.unwrap_or(Thumb::Failed));
        }
        // (A long browse keeps the newest few hundred.)
        if self.map.len() > 600 {
            self.map.retain(|_, t| matches!(t, Thumb::Loading));
        }
    }
}

// ——— The library, folders and downloads ———

impl State {
    fn lib(&mut self) -> Option<&Library> {
        if self.lib.is_none() {
            self.lib = Library::open();
        }
        self.lib.as_ref()
    }

    fn entries(&mut self) -> Vec<Entry> {
        if self.entries.is_none() {
            let list = self.lib().map(Library::list).unwrap_or_default();
            self.entries = Some(list);
        }
        self.entries.clone().unwrap_or_default()
    }

    fn kept(&mut self, store: &str, id: &str) -> Option<Entry> {
        self.entries().into_iter().find(|e| e.kept.store == store && e.kept.id == id)
    }

    /// The files in `dirs` (and one level of folders inside), read again every 4 s while shown.
    fn scan(&mut self, key: &str, dirs: &[PathBuf], now: f64, since: Option<u64>) -> Vec<Found> {
        if let Some((at, found)) = self.scans.get(key)
            && now - at < 4.0
        {
            return found.clone();
        }
        let mut found = Vec::new();
        let mut stack: Vec<(PathBuf, u8)> = dirs.iter().map(|d| (d.clone(), 0)).collect();
        while let Some((dir, depth)) = stack.pop() {
            for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = e.path();
                let Ok(meta) = e.metadata() else { continue };
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                if meta.is_dir() {
                    if depth < 1 && since.is_none() {
                        stack.push((path, depth + 1));
                    }
                    continue;
                }
                let ext = path.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
                if !KINDS.contains(&ext.as_str()) && !NOT_YET.contains(&ext.as_str()) {
                    continue;
                }
                let modified =
                    meta.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
                if since.is_some_and(|s| modified < s) {
                    continue;
                }
                found.push(Found { path, name, ext, size: meta.len(), modified });
                if found.len() >= 2000 {
                    break;
                }
            }
        }
        found.sort_by_key(|f| std::cmp::Reverse(f.modified));
        self.scans.insert(key.to_string(), (now, found.clone()));
        found
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn size_text(b: u64) -> String {
    match b {
        b if b >= 1 << 30 => format!("{:.1} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b => format!("{} KB", (b >> 10).max(1)),
    }
}

/// Starts fetching a store model (its file list, then the files) unless it's already on its way.
fn fetch(s: &mut State, store: &Manifest, item: &Item, insert: Option<Option<DVec3>>) {
    if let Some(j) = s.jobs.iter_mut().find(|j| j.store == store.id && j.item.id == item.id) {
        if matches!(j.stage, JobStage::Failed(..)) {
            j.stage = JobStage::Failed(String::new(), 0.0);
        } else {
            j.insert = j.insert.or(insert);
            return;
        }
    }
    s.jobs.retain(|j| !(j.store == store.id && j.item.id == item.id));
    let stage = match crate::plugins::store_run(&store.id, "store.files", &json!({ "id": item.id })) {
        Ok(t) => JobStage::Asking(t),
        Err(e) => JobStage::Failed(e, 0.0),
    };
    s.jobs.push(Job { store: store.id.clone(), item: item.clone(), stage, insert });
}

/// Moves the jobs along; gives the models that arrived wanting to be brought in.
fn run_jobs(s: &mut State, stores: &[Manifest], now: f64) -> Vec<(Entry, Option<DVec3>)> {
    let mut arrived = Vec::new();
    let mut changed = false;
    let lib = s.lib().cloned();
    for j in &mut s.jobs {
        let next = match &j.stage {
            JobStage::Asking(t) => match t.poll() {
                None => None,
                Some(Err(e)) => Some(JobStage::Failed(e.to_string(), now)),
                Some(Ok(text)) => Some(match (Files::parse(&text), stores.iter().find(|m| m.id == j.store), &lib) {
                    (Ok(files), Some(m), Some(lib)) => start_download(lib, m, &j.item, files),
                    (Err(e), ..) => JobStage::Failed(e, now),
                    _ => JobStage::Failed("the store or the library isn't there any more".into(), now),
                }),
            },
            JobStage::Fetching { rx, .. } => match rx.try_recv() {
                Ok(Ok(entry)) => {
                    changed = true;
                    if let Some(at) = j.insert {
                        arrived.push((entry, at));
                    }
                    Some(JobStage::Failed(String::new(), -1.0))
                }
                Ok(Err(e)) => Some(JobStage::Failed(e, now)),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(JobStage::Failed("the download stopped".into(), now)),
            },
            JobStage::Failed(..) => None,
        };
        if let Some(n) = next {
            j.stage = n;
        }
    }
    // Done ones go (marked with a negative time); failures stay 6 s to be read.
    s.jobs.retain(|j| match &j.stage {
        JobStage::Failed(_, t) => *t >= 0.0 && now - *t < 6.0,
        _ => true,
    });
    if changed {
        s.entries = None;
    }
    arrived
}

fn start_download(lib: &Library, store: &Manifest, item: &Item, files: Files) -> JobStage {
    let dir = lib.dir_for(&store.id, &item.id);
    let perms = store.permissions.clone();
    let done = Arc::new(AtomicU64::new(0));
    let total = Arc::new(AtomicU64::new(files.files.iter().filter_map(|f| f.size).sum()));
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = channel();
    let (d2, t2, c2) = (done.clone(), total.clone(), cancel.clone());
    let lib = lib.clone();
    let (item, store_name) = (
        item.clone(),
        store.store.as_ref().map_or(store.name.clone(), |s| if s.tab.is_empty() { store.name.clone() } else { s.tab.clone() }),
    );
    let store_id = store.id.clone();
    let spawned = std::thread::Builder::new().name("warehouse-download".into()).spawn(move || {
        let mut got = 0u64;
        let mut fetch_all = || -> Result<Entry, String> {
            for f in &files.files {
                let base = got;
                let n = wh::download(&perms, &f.url, &dir.join(&f.name), &mut |n, of| {
                    d2.store(base + n, Ordering::Relaxed);
                    if let (Some(of), None) = (of, f.size) {
                        t2.fetch_max(base + of, Ordering::Relaxed);
                    }
                    !c2.load(Ordering::Relaxed)
                })?;
                got += n;
            }
            // Its picture comes along, for the Library tab.
            let thumbnail = match wh::get_small(&perms, &item.thumbnail) {
                Ok(b) if !item.thumbnail.is_empty() && std::fs::write(dir.join("thumb.img"), &b).is_ok() => "thumb.img".to_string(),
                _ => String::new(),
            };
            let pick = |a: &str, b: &str| if a.is_empty() { b.to_string() } else { a.to_string() };
            let entry = Entry {
                dir: dir.clone(),
                kept: Kept {
                    store: store_id.clone(),
                    store_name: store_name.clone(),
                    id: item.id.clone(),
                    title: pick(&files.title, &item.title),
                    author: pick(&files.author, &item.author),
                    license: pick(&files.license, &item.license),
                    page: pick(&files.page, &item.page),
                    main: files.main.clone(),
                    units: files.units.clone(),
                    thumbnail,
                    size: got,
                    added: now_ms(),
                    used: 0,
                    projects: Vec::new(),
                },
            };
            lib.save(&entry)?;
            Ok(entry)
        };
        let out = fetch_all();
        if out.is_err() {
            // (Nothing half-downloaded stays in the library.)
            let _ = std::fs::remove_dir_all(&dir);
        }
        let _ = tx.send(out);
    });
    match spawned {
        Ok(_) => JobStage::Fetching { done, total, cancel, rx },
        Err(e) => JobStage::Failed(format!("couldn't start the download: {e}"), 0.0),
    }
}

// ——— Drawing ———

/// One card's model, whichever tab it's from.
struct Card {
    key: String,
    title: String,
    detail: String,
    format: String,
    /// The file to bring in, once it's on this computer.
    file: Option<PathBuf>,
    units: Option<String>,
    entry: Option<PathBuf>,
    /// Its picture: a cache key and where it comes from (fetched once the card is in sight).
    thumb: Option<(String, Source)>,
    /// 0..1 while downloading (negative: size unknown).
    progress: Option<f32>,
    error: Option<String>,
    fresh: bool,
    page: String,
    credit: String,
    /// A store model not yet downloaded: its store and item.
    remote: Option<(Manifest, Item)>,
}

impl Card {
    /// Whether ShapeCraft can bring it in (a kind on the to-do list can't).
    fn opens(&self) -> bool {
        !NOT_YET.contains(&self.format.as_str())
    }

    /// The name its folder gets: the store's title for a store or library model, the file's own name otherwise.
    fn store_title(&self) -> String {
        if self.entry.is_some() || self.remote.is_some() { self.title.clone() } else { String::new() }
    }
}

enum Act {
    Insert(PathBuf, Option<String>, Option<PathBuf>, Option<DVec3>, String),
    Fetch(Box<Manifest>, Item, Option<Option<DVec3>>),
    Cancel(String, String),
    Remove(PathBuf),
    Reveal(PathBuf),
    Open(String),
}

pub(super) fn toggle(ws: &mut Workspace) {
    if ws.warehouse_open && !ws.show_history {
        ws.warehouse_open = false;
        return;
    }
    ws.warehouse_open = true;
    ws.show_history = false;
    ws.settings.warehouse_seen = true;
}

/// Shows a model that just came in from a browser: the column open on its site's tab (From Browser for a site
/// without one), the model marked New there and scrolled to.
pub(super) fn show_sent(ws: &mut Workspace, store: &str, dir: PathBuf) {
    ws.warehouse_open = true;
    ws.show_history = false;
    ws.settings.warehouse_seen = true;
    let has_tab = crate::plugins::stores().iter().any(|m| m.id == store);
    ws.settings.warehouse_tab = if has_tab { store.to_string() } else { BROWSER.to_string() };
    with(|s| {
        s.spot = Some(dir);
        s.spot_scroll = true;
    });
}

impl Workspace {
    pub(super) fn toggle_warehouse(&mut self) {
        toggle(self);
    }
}

pub(super) fn sidebar(ws: &mut Workspace, ui: &mut Ui, r: Rect) {
    let _ = super::panels::panel(ui, r, ws.glass());
    let p = ui.painter().clone();
    let ctx = ui.ctx().clone();
    // Stores that search inside the warehouse first, then the ones that open the browser; each set by name.
    let mut stores = crate::plugins::stores();
    stores.sort_by_key(|m| (m.store.as_ref().is_some_and(|s| s.browser), m.name.to_lowercase()));
    let mut acts: Vec<Act> = Vec::new();

    // Moving downloads along, and bringing in what arrived for it.
    let arrived = with(|s| run_jobs(s, &stores, ws.now));
    for (e, at) in arrived {
        acts.push(Act::Insert(e.main_file(), e.kept.units.clone(), Some(e.dir.clone()), at, e.kept.title.clone()));
    }
    if with(|s| s.jobs.iter().any(|j| !matches!(j.stage, JobStage::Failed(..)))) {
        ctx.request_repaint_after(std::time::Duration::from_millis(120));
    }

    // The title, as History's.
    p.text(
        pos2(r.left() + 10.0, r.top() + 18.5),
        Align2::LEFT_CENTER,
        crate::i18n::tr("Shape Warehouse"),
        theme::strong(13.5),
        theme::c(0xa1a0a0),
    );
    let close = Rect::from_center_size(pos2(r.right() - 18.0, r.top() + 18.5), vec2(20.0, 20.0));
    if super::panels::icon_button(ui, close, Icon::Close, "warehouse-close") {
        ws.warehouse_open = false;
    }

    // The tabs: the warehouse's own three, then each store.
    let mut tabs: Vec<(String, String)> = vec![
        (LIBRARY.into(), crate::i18n::tr("Library").to_string()),
        (FOLDERS.into(), crate::i18n::tr("Folders").to_string()),
        (BROWSER.into(), crate::i18n::tr("From Browser").to_string()),
    ];
    for m in &stores {
        let name = m.store.as_ref().map(|s| s.tab.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| m.name.clone());
        tabs.push((m.id.clone(), name));
    }
    if ws.settings.warehouse_tab.is_empty() || !tabs.iter().any(|(k, _)| *k == ws.settings.warehouse_tab) {
        // A first look starts on a store, if there is one: the library is empty until something's downloaded.
        ws.settings.warehouse_tab = if with(|s| s.entries().is_empty()) {
            stores.first().map_or(LIBRARY.to_string(), |m| m.id.clone())
        } else {
            LIBRARY.to_string()
        };
    }
    let strip = Rect::from_min_max(pos2(r.left() + 8.0, r.top() + 34.0), pos2(r.right() - 8.0, r.top() + 60.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(strip));
    child.set_clip_rect(strip);
    // An ordinary mouse wheel turns the strip too (it only scrolls up and down), and the arrows page it.
    let wheel = if ui.rect_contains_pointer(strip) {
        ui.input_mut(|i| {
            let d = i.smooth_scroll_delta;
            if d.y.abs() > d.x.abs() {
                i.smooth_scroll_delta.y = 0.0;
                d.y
            } else {
                0.0
            }
        })
    } else {
        0.0
    };
    let (off, to) = with(|s| (s.tab_off, s.tab_to.take()));
    let mut area =
        egui::ScrollArea::horizontal().id_salt("wh-tabs").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
    if let Some(x) = to.or((wheel != 0.0).then_some(off - wheel)) {
        area = area.horizontal_scroll_offset(x.max(0.0));
    }
    let out = area.show(&mut child, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            for (key, name) in tabs.iter().map(|(k, n)| (k.clone(), n.clone())).chain(std::iter::once(("+".to_string(), "+".to_string()))) {
                let on = key == ws.settings.warehouse_tab;
                let font = theme::strong(11.5);
                let g = ui.painter().layout_no_wrap(name.clone(), font.clone(), Color32::WHITE);
                let (cell, resp) = ui.allocate_exact_size(vec2(g.size().x + 18.0, 24.0), Sense::click());
                let lit = crate::motion::lit(ui.ctx(), resp.id, resp.hovered());
                let fill = if on { Tokens::button_active() } else { Tokens::button().lerp_to_gamma(Tokens::button_hover(), lit) };
                ui.painter().rect_filled(cell, radius(12), fill);
                ui.painter().text(
                    cell.center(),
                    Align2::CENTER_CENTER,
                    &name,
                    font,
                    if on { Tokens::text_strong() } else { Tokens::text_dim() },
                );
                let resp = if key == "+" { resp.on_hover_text(crate::i18n::tr("Add stores")) } else { resp };
                // The tab picked stays in sight (picked from the menu bar, or the first time).
                if on && with(|s| std::mem::replace(&mut s.shown_tab, key.clone()) != key) {
                    resp.scroll_to_me(Some(egui::Align::Center));
                }
                if resp.clicked() {
                    if key == "+" {
                        crate::plugins::open_browse();
                    } else {
                        ws.settings.warehouse_tab = key;
                    }
                }
            }
        });
    });

    let (off, seen, all) = (out.state.clamped_offset().x, out.inner_rect.width(), out.content_size.x);
    with(|s| s.tab_off = off);
    let more_left = off > 1.0;
    let more_right = off + seen < all - 1.0;

    // More tabs past the edges fade out there, under an arrow that pages to them.
    for (x0, x1) in [(strip.right() - 40.0, strip.right()), (strip.left(), strip.left() + 36.0)] {
        let right = x0 > strip.center().x;
        if !(if right { more_right } else { more_left }) {
            continue;
        }
        let fade = Rect::from_min_max(pos2(x0, strip.top()), pos2(x1, strip.bottom()));
        let mut mesh = egui::Mesh::default();
        let (a, b) = if x0 > strip.center().x { (Color32::TRANSPARENT, Tokens::panel()) } else { (Tokens::panel(), Color32::TRANSPARENT) };
        mesh.colored_vertex(fade.left_top(), a);
        mesh.colored_vertex(fade.right_top(), b);
        mesh.colored_vertex(fade.right_bottom(), b);
        mesh.colored_vertex(fade.left_bottom(), a);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        p.add(mesh);
        let c = pos2(if right { strip.right() - 11.0 } else { strip.left() + 11.0 }, strip.top() + 12.0);
        let hit = ui.interact(Rect::from_center_size(c, vec2(22.0, 24.0)), ui.scope_id().with(("wh-tab-arrow", right)), Sense::click());
        let lit = crate::motion::lit(ui.ctx(), hit.id, hit.hovered());
        p.circle_filled(c, 10.0, Tokens::button().lerp_to_gamma(Tokens::button_hover(), lit));
        let (dx, col) = (if right { 1.5 } else { -1.5 }, Tokens::text_strong());
        p.line_segment([c + vec2(-dx, -4.0), c + vec2(dx, 0.0)], Stroke::new(1.6, col));
        p.line_segment([c + vec2(dx, 0.0), c + vec2(-dx, 4.0)], Stroke::new(1.6, col));
        if hit.clicked() {
            let page = (seen - 60.0).max(60.0);
            with(|s| s.tab_to = Some(if right { (off + page).min(all - seen) } else { (off - page).max(0.0) }));
        }
    }
    let tab = ws.settings.warehouse_tab.clone();
    let store = stores.iter().find(|m| m.id == tab).cloned();
    let browser_store = store.as_ref().and_then(|m| m.store.as_ref()).is_some_and(|s| s.browser);

    // The search field (each tab keeps its own).
    let field = Rect::from_min_max(pos2(r.left() + 11.0, r.top() + 67.5), pos2(r.right() - 11.0, r.top() + 87.5));
    let mut q = with(|s| s.query.get(&tab).cloned().unwrap_or_default());
    let before = q.clone();
    let hint = match &store {
        Some(m) => format!("Search {}", m.store.as_ref().map(|s| s.tab.as_str()).filter(|t| !t.is_empty()).unwrap_or(&m.name)),
        None if tab == LIBRARY => "Search Library".to_string(),
        None => "Search Files".to_string(),
    };
    let resp = super::panels::sidebar_search_with(ui, field, &mut q, &hint, &format!("wh-{tab}"));
    let submitted = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    with(|s| {
        s.query.insert(tab.clone(), q.clone());
    });
    p.line_segment([pos2(r.left() + 1.0, r.top() + 96.0), pos2(r.right() - 1.0, r.top() + 96.0)], Stroke::new(1.0, Tokens::divider()));

    // The footer, as History's: what's under way, the library's size, and Add Stores.
    let foot = r.bottom() - 41.5;
    p.line_segment([pos2(r.left(), foot), pos2(r.right(), foot)], Stroke::new(1.0, Tokens::divider()));
    let add = Rect::from_center_size(pos2(r.left() + 20.0, r.bottom() - 20.5), vec2(20.0, 20.0));
    if super::panels::icon_button(ui, add, Icon::Plus, "warehouse-add-store") {
        crate::plugins::open_browse();
    }
    let busy = with(|s| s.jobs.iter().filter(|j| !matches!(j.stage, JobStage::Failed(..))).count());
    let foot_text = if busy > 0 {
        format!("Downloading {busy}…")
    } else {
        with(|s| {
            let n = s.entries().len();
            if n == 0 { "Add Stores".to_string() } else { format!("{n} in your library") }
        })
    };
    p.text(
        pos2(add.right() + 8.0, add.center().y),
        Align2::LEFT_CENTER,
        crate::i18n::tr_s(&foot_text),
        theme::body(11.5),
        Tokens::text_dim(),
    );

    let body = Rect::from_min_max(pos2(r.left() + 1.0, r.top() + 97.0), pos2(r.right() - 1.0, foot - 1.0));
    let cards: Vec<Card> = match tab.as_str() {
        LIBRARY => library_cards(&q),
        FOLDERS => folder_cards(ws, ui, &ctx, &q),
        BROWSER => browser_cards(ws, &ctx, &q),
        _ => match &store {
            Some(m) if browser_store => {
                if submitted {
                    search_store(m, &q, false, ws.now);
                }
                with(|s| {
                    if let Some(res) = s.results.get_mut(&m.id) {
                        poll_search(res, &ctx);
                    }
                });
                let opened = with(|s| s.results.get(&m.id).and_then(|r| r.opened.clone()));
                if let Some(url) = opened {
                    crate::app::open_page(&url);
                    with(|s| {
                        if let Some(res) = s.results.get_mut(&m.id) {
                            res.opened = None;
                            res.note = "Opened in your browser".into();
                        }
                    });
                }
                // What came from this site through the browser extension, then (if watched) the Downloads folder.
                let mut cards = library_cards_of(Some(&m.id), &q);
                cards.extend(browser_cards(ws, &ctx, &q));
                cards
            }
            Some(m) => {
                // Searches go out once typing pauses (0.6 s), or at once on Return; the first look shows what's popular.
                let due = with(|s| {
                    let res = s.results.entry(m.id.clone()).or_insert_with(|| Results { query: "\u{1}".into(), ..Default::default() });
                    if q != before {
                        res.typed_at = ws.now;
                    }
                    res.asking.is_none() && res.query != q && (submitted || ws.now - res.typed_at > 0.6)
                });
                if due {
                    search_store(m, &q, false, ws.now);
                }
                if with(|s| s.results.get(&m.id).is_some_and(|r| r.query != q)) {
                    ctx.request_repaint_after(std::time::Duration::from_millis(200));
                }
                store_cards(m, &ctx)
            }
            None => Vec::new(),
        },
    };

    // A line about where these come from (their license and site), over the cards.
    let mut top = body.top() + 6.0;
    let about = match (&store, tab.as_str()) {
        (Some(m), _) => {
            let st = m.store.clone().unwrap_or_default();
            let note = with(|s| s.results.get(&m.id).map(|r| r.note.clone()).unwrap_or_default());
            let lead = if browser_store { "Searches open in your browser".to_string() } else { st.license.clone() };
            Some((if note.is_empty() { lead } else { format!("{note} · {lead}") }, st.site))
        }
        (None, LIBRARY) => Some(("Every model you've downloaded, newest first".to_string(), String::new())),
        (None, FOLDERS) => None,
        _ => None,
    };
    if let Some((text, site)) = about {
        let g = p.layout(
            crate::i18n::tr_s(&text),
            theme::body(11.0),
            Tokens::text_faint(),
            body.width() - 22.0 - if site.is_empty() { 0.0 } else { 40.0 },
        );
        let h = g.size().y;
        p.galley(pos2(body.left() + 11.0, top), g, Tokens::text_faint());
        if !site.is_empty() {
            let lr = Rect::from_min_size(pos2(body.right() - 44.0, top - 1.0), vec2(36.0, 15.0));
            let resp = ui.interact(lr, ui.scope_id().with(("wh-site", &tab)), Sense::click());
            p.text(
                lr.right_center(),
                Align2::RIGHT_CENTER,
                crate::i18n::tr("Site"),
                theme::strong(11.0),
                if resp.hovered() { Tokens::text() } else { Tokens::accent() },
            );
            if resp.clicked() {
                acts.push(Act::Open(site));
            }
        }
        top += h + 8.0;
    }

    // Tab-specific notes above the grid (an error, From Browser off, no folders yet, nothing found).
    top = notices(ws, ui, &p, body, top, &tab, &store, cards.is_empty(), &mut acts);

    let grid = Rect::from_min_max(pos2(body.left(), top), body.max);
    let more = grid_of(ws, ui, grid, &cards, &mut acts);
    if more && let Some(m) = &store {
        search_store(m, &q, true, ws.now);
    }
    card_menu(ws, ui, &cards, &mut acts);

    for a in acts {
        match a {
            Act::Insert(path, units, entry, at, name) => insert(ws, path, units, entry, at, name),
            Act::Fetch(m, item, ins) => with(|s| fetch(s, &m, &item, ins)),
            Act::Cancel(store, id) => with(|s| {
                for j in s.jobs.iter_mut().filter(|j| j.store == store && j.item.id == id) {
                    if let JobStage::Fetching { cancel, .. } = &j.stage {
                        cancel.store(true, Ordering::Relaxed);
                    }
                    j.insert = None;
                }
            }),
            Act::Remove(dir) => with(|s| {
                if let (Some(lib), Some(e)) = (s.lib().cloned(), s.entries().into_iter().find(|e| e.dir == dir)) {
                    match lib.remove(&e) {
                        Ok(()) => s.entries = None,
                        Err(err) => log::warn!("warehouse: {err}"),
                    }
                }
            }),
            Act::Reveal(path) => reveal(&path),
            Act::Open(url) => crate::app::open_page(&url),
        }
    }
}

fn search_store(m: &Manifest, q: &str, more: bool, now: f64) {
    with(|s| {
        let res = s.results.entry(m.id.clone()).or_default();
        if res.asking.is_some() || more && res.next.is_none() {
            return;
        }
        let page = if more { res.next.clone().unwrap_or_default() } else { String::new() };
        match crate::plugins::store_run(&m.id, "store.search", &json!({ "query": q.trim(), "page": page })) {
            Ok(t) => {
                res.asking = Some((t, more));
                res.query = q.to_string();
                res.error = None;
            }
            Err(e) => {
                res.query = q.to_string();
                res.error = Some(e);
            }
        }
        res.typed_at = now;
    });
}

fn poll_search(res: &mut Results, ctx: &egui::Context) {
    let Some((t, more)) = &res.asking else { return };
    let more = *more;
    match t.poll() {
        None => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
        Some(Ok(text)) => {
            res.asking = None;
            match Page::parse(&text) {
                Ok(page) => {
                    if let Some(url) = page.open {
                        res.opened = Some(url);
                        return;
                    }
                    if more {
                        res.items.extend(page.items);
                    } else {
                        res.items = page.items;
                    }
                    res.next = page.next;
                    res.note = page.note;
                    res.error = None;
                }
                Err(e) => res.error = Some(e),
            }
        }
        Some(Err(e)) => {
            res.asking = None;
            res.error = Some(e.to_string());
        }
    }
}

fn store_cards(m: &Manifest, ctx: &egui::Context) -> Vec<Card> {
    // (Pictures come later, only for the cards in sight.)
    with(|s| {
        if let Some(res) = s.results.get_mut(&m.id) {
            poll_search(res, ctx);
        }
        let items = s.results.get(&m.id).map(|r| r.items.clone()).unwrap_or_default();
        let mut out = Vec::new();
        for item in items {
            let kept = s.kept(&m.id, &item.id);
            let job = s.jobs.iter().find(|j| j.store == m.id && j.item.id == item.id);
            let progress = job.and_then(|j| match &j.stage {
                JobStage::Asking(_) => Some(-1.0),
                JobStage::Fetching { done, total, .. } => {
                    let (d, t) = (done.load(Ordering::Relaxed), total.load(Ordering::Relaxed));
                    Some(if t > 0 { (d as f32 / t as f32).min(1.0) } else { -1.0 })
                }
                JobStage::Failed(..) => None,
            });
            let error = job.and_then(|j| match &j.stage {
                JobStage::Failed(e, _) if !e.is_empty() => Some(e.clone()),
                _ => None,
            });
            let url = item.thumbnail.clone();
            let thumb = (!url.is_empty()).then(|| (format!("{}|{}", m.id, url), Source::Web(m.permissions.clone(), url)));
            out.push(Card {
                key: format!("{}|{}", m.id, item.id),
                title: item.title.clone(),
                detail: if item.detail.is_empty() { item.author.clone() } else { item.detail.clone() },
                format: item.formats.first().cloned().unwrap_or_default(),
                file: kept.as_ref().map(Entry::main_file),
                units: kept.as_ref().and_then(|e| e.kept.units.clone()),
                entry: kept.as_ref().map(|e| e.dir.clone()),
                thumb,
                progress,
                error,
                fresh: false,
                page: item.page.clone(),
                credit: [item.author.as_str(), item.license.as_str()]
                    .iter()
                    .filter(|x| !x.is_empty())
                    .copied()
                    .collect::<Vec<_>>()
                    .join(" · "),
                remote: Some((m.clone(), item)),
            });
        }
        out
    })
}

fn library_cards(q: &str) -> Vec<Card> {
    library_cards_of(None, q)
}

/// The library's models, or only one store's.
fn library_cards_of(store: Option<&str>, q: &str) -> Vec<Card> {
    with(|s| {
        let q = q.trim().to_lowercase();
        let entries = s.entries();
        entries
            .into_iter()
            .filter(|e| store.is_none_or(|id| e.kept.store == id))
            .filter(|e| q.is_empty() || e.kept.title.to_lowercase().contains(&q) || e.kept.store_name.to_lowercase().contains(&q))
            .map(|e| {
                let spot = s.spot.as_ref() == Some(&e.dir);
                let thumb = (!e.kept.thumbnail.is_empty()).then(|| {
                    let path = e.dir.join(&e.kept.thumbnail);
                    (path.to_string_lossy().into_owned(), Source::File(path))
                });
                let used = match e.kept.projects.first() {
                    Some(p) => format!("Used in {p}"),
                    None => size_text(e.kept.size),
                };
                let ext = Path::new(&e.kept.main).extension().map(|x| x.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                Card {
                    key: format!("lib|{}", e.dir.to_string_lossy()),
                    title: if e.kept.title.is_empty() { e.kept.main.clone() } else { e.kept.title.clone() },
                    detail: if e.kept.store_name.is_empty() { used } else { format!("{} · {used}", e.kept.store_name) },
                    format: ext,
                    file: Some(e.main_file()),
                    units: e.kept.units.clone(),
                    entry: Some(e.dir.clone()),
                    thumb,
                    progress: None,
                    error: None,
                    fresh: spot,
                    page: e.kept.page.clone(),
                    credit: [e.kept.author.as_str(), e.kept.license.as_str()]
                        .iter()
                        .filter(|x| !x.is_empty())
                        .copied()
                        .collect::<Vec<_>>()
                        .join(" · "),
                    remote: None,
                }
            })
            .collect()
    })
}

fn file_card(f: &Found, fresh: bool) -> Card {
    Card {
        key: format!("file|{}", f.path.to_string_lossy()),
        title: f.name.clone(),
        detail: size_text(f.size),
        format: f.ext.clone(),
        file: Some(f.path.clone()),
        units: None,
        entry: None,
        thumb: None,
        progress: None,
        error: NOT_YET.contains(&f.ext.as_str()).then(|| crate::i18n::tr("ShapeCraft can't open .{} files yet").replacen("{}", &f.ext, 1)),
        fresh,
        page: String::new(),
        credit: f.path.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(),
        remote: None,
    }
}

fn folder_cards(ws: &mut Workspace, _ui: &mut Ui, _ctx: &egui::Context, q: &str) -> Vec<Card> {
    // A folder picked comes in here.
    if let Some(Some(dir)) = with(|s| s.folder_pick.taken()) {
        let d = dir.to_string_lossy().into_owned();
        if !ws.settings.warehouse_folders.contains(&d) {
            ws.settings.warehouse_folders.push(d);
        }
        with(|s| s.scans.remove(FOLDERS));
    }
    let dirs: Vec<PathBuf> = ws.settings.warehouse_folders.iter().map(PathBuf::from).collect();
    let q = q.trim().to_lowercase();
    let found = with(|s| s.scan(FOLDERS, &dirs, ws.now, None));
    found.iter().filter(|f| q.is_empty() || f.name.to_lowercase().contains(&q)).take(400).map(|f| file_card(f, false)).collect()
}

fn browser_cards(ws: &mut Workspace, _ctx: &egui::Context, q: &str) -> Vec<Card> {
    if !ws.settings.warehouse_downloads {
        return Vec::new();
    }
    let Some(dir) = dirs::download_dir() else { return Vec::new() };
    // The last 30 days of downloads.
    let since = now_ms().saturating_sub(30 * 24 * 3600 * 1000);
    let found = with(|s| s.scan(BROWSER, std::slice::from_ref(&dir), ws.now, Some(since)));
    let seen = with(|s| s.seen_downloads.get_or_insert_with(|| found.iter().map(|f| f.path.clone()).collect()).clone());
    let q = q.trim().to_lowercase();
    found
        .iter()
        .filter(|f| q.is_empty() || f.name.to_lowercase().contains(&q))
        .take(200)
        .map(|f| file_card(f, !seen.contains(&f.path)))
        .collect()
}

/// Lines and buttons over the grid for the tab's state; gives where the grid starts.
#[allow(clippy::too_many_arguments)]
fn notices(
    ws: &mut Workspace,
    ui: &mut Ui,
    p: &egui::Painter,
    body: Rect,
    mut top: f32,
    tab: &str,
    store: &Option<Manifest>,
    empty: bool,
    acts: &mut Vec<Act>,
) -> f32 {
    let x = body.left() + 11.0;
    let w = body.width() - 22.0;
    let line = |p: &egui::Painter, text: &str, color: Color32, top: &mut f32| {
        let g = p.layout(crate::i18n::tr_s(text), theme::body(12.0), color, w);
        let h = g.size().y;
        p.galley(pos2(x, *top), g, color);
        *top += h + 8.0;
    };
    let button = |ui: &mut Ui, top: &mut f32, label: &str, id: &str| -> bool {
        let g = ui.painter().layout_no_wrap(crate::i18n::tr(label).to_string(), theme::strong(12.0), Color32::WHITE);
        let r = Rect::from_min_size(pos2(x, *top), vec2(g.size().x + 24.0, 26.0));
        let resp = ui.interact(r, ui.scope_id().with(("wh-btn", id)), Sense::click());
        let lit = crate::motion::lit(ui.ctx(), resp.id, resp.hovered());
        ui.painter().rect_filled(r, radius(7), Tokens::accent().gamma_multiply(1.0 - 0.15 * lit));
        ui.painter().galley(r.center() - g.size() / 2.0, g, Color32::WHITE);
        *top += 34.0;
        resp.clicked()
    };
    let browser_like = tab == BROWSER || store.as_ref().and_then(|m| m.store.as_ref()).is_some_and(|s| s.browser);
    match (tab, store) {
        (LIBRARY, _) if empty => {
            line(
                p,
                "Models you download from a store land here, ready for any project. Pick a store tab above, or add one with +.",
                Tokens::text_dim(),
                &mut top,
            );
        }
        (FOLDERS, _) => {
            if ws.settings.warehouse_folders.is_empty() {
                line(
                    p,
                    "Show the models in your own folders here: STEP, Parasolid, IGES, STL, OBJ, 3MF, glTF and ZIPs of them.",
                    Tokens::text_dim(),
                    &mut top,
                );
            } else {
                for (i, d) in ws.settings.warehouse_folders.clone().iter().enumerate() {
                    let name = Path::new(d).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| d.clone());
                    let row = Rect::from_min_size(pos2(x, top), vec2(w, 20.0));
                    icons::paint(
                        p,
                        Rect::from_center_size(pos2(x + 8.0, row.center().y), vec2(14.0, 14.0)),
                        Icon::Folder,
                        Tokens::text_dim(),
                    );
                    p.text(pos2(x + 20.0, row.center().y), Align2::LEFT_CENTER, &name, theme::body(12.0), Tokens::text());
                    let rm = Rect::from_center_size(pos2(row.right() - 8.0, row.center().y), vec2(16.0, 16.0));
                    let resp = ui
                        .interact(rm, ui.scope_id().with(("wh-rm-folder", i)), Sense::click())
                        .on_hover_text(crate::i18n::tr("Stop showing this folder"));
                    p.text(
                        rm.center(),
                        Align2::CENTER_CENTER,
                        "×",
                        theme::body(14.0),
                        if resp.hovered() { Tokens::text() } else { Tokens::text_faint() },
                    );
                    if resp.clicked() {
                        ws.settings.warehouse_folders.retain(|f| f != d);
                        with(|s| s.scans.remove(FOLDERS));
                    }
                    top += 22.0;
                }
                top += 4.0;
            }
            if button(ui, &mut top, "Add Folder…", "add-folder") {
                with(|s| s.folder_pick.start(|| crate::dialogs::FileDialog::new().pick_folder()));
            }
            if empty && !ws.settings.warehouse_folders.is_empty() {
                line(p, "No models in these folders yet.", Tokens::text_faint(), &mut top);
            }
        }
        _ if browser_like => {
            // A store whose site has no search of its own here: the button opens it (Return in the field does too).
            if let Some(m) = store {
                let name = m.store.as_ref().map(|s| s.tab.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| m.name.clone());
                let q = with(|s| s.query.get(tab).cloned().unwrap_or_default());
                let label = if q.trim().is_empty() {
                    crate::i18n::tr("Open {}").replacen("{}", &name, 1)
                } else {
                    crate::i18n::tr("Search {}").replacen("{}", &name, 1)
                };
                if button(ui, &mut top, &label, "open-store") {
                    search_store(m, &q, false, ws.now);
                }
            }
            top = super::browser_bridge::section(ws, ui, x, w, top);
            if ws.settings.warehouse_downloads {
                if empty {
                    line(
                        p,
                        "Models you download in your browser in the next while show up here, ready to insert.",
                        Tokens::text_dim(),
                        &mut top,
                    );
                }
            } else if !ws.settings.warehouse_bridge {
                // (With the extension, things come in by themselves; watching Downloads is for other browsers.)
                line(
                    p,
                    "Or, without the extension: turn this on and what you download in any browser shows up here, ready to insert.",
                    Tokens::text_dim(),
                    &mut top,
                );
                line(p, "Only your Downloads folder is looked at, and only while this tab shows.", Tokens::text_faint(), &mut top);
                if button(ui, &mut top, "Show My Downloads", "watch-downloads") {
                    ws.settings.warehouse_downloads = true;
                }
            }
        }
        (_, Some(m)) => {
            let (error, asking, nothing) = with(|s| {
                s.results.get(&m.id).map_or((None, true, false), |r| {
                    (r.error.clone(), r.asking.is_some(), r.items.is_empty() && r.asking.is_none() && r.query != "\u{1}")
                })
            });
            if let Some(e) = error {
                line(p, &e, Tokens::danger(), &mut top);
            } else if asking && empty {
                crate::report::spinner(p, pos2(x + 8.0, top + 8.0), ws.now);
                p.text(
                    pos2(x + 22.0, top + 8.0),
                    Align2::LEFT_CENTER,
                    crate::i18n::tr("Searching…"),
                    theme::body(12.0),
                    Tokens::text_dim(),
                );
                top += 24.0;
                ui.ctx().request_repaint();
            } else if nothing {
                line(p, "Nothing found. Try other words.", Tokens::text_faint(), &mut top);
            }
        }
        _ => {}
    }
    let _ = acts;
    top
}

/// The cards in two columns, scrolling. Gives true when the end is in sight (time for the next page).
fn grid_of(ws: &mut Workspace, ui: &mut Ui, area: Rect, cards: &[Card], acts: &mut Vec<Act>) -> bool {
    if cards.is_empty() || area.height() < 40.0 {
        return false;
    }
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
    child.set_clip_rect(area);
    let gap = 8.0;
    let pad = 10.0;
    let cw = ((area.width() - pad * 2.0 - gap) / 2.0).floor();
    let img_h = (cw * 0.78).round();
    let card_h = img_h + 44.0;
    let mut near_end = false;
    egui::ScrollArea::vertical().id_salt("wh-grid").auto_shrink([false, false]).show(&mut child, |ui| {
        let rows = cards.len().div_ceil(2);
        let (block, _) = ui.allocate_exact_size(vec2(area.width() - 2.0, rows as f32 * (card_h + gap) + 6.0), Sense::hover());
        let p = ui.painter().clone();
        for (i, c) in cards.iter().enumerate() {
            let (row, col) = (i / 2, i % 2);
            let cell = Rect::from_min_size(
                pos2(block.left() + pad + col as f32 * (cw + gap), block.top() + 4.0 + row as f32 * (card_h + gap)),
                vec2(cw, card_h),
            );
            // The model just sent from a browser, brought into sight once.
            if c.fresh && c.entry.is_some() && with(|s| std::mem::take(&mut s.spot_scroll) && s.spot == c.entry) {
                ui.scroll_to_rect(cell, Some(egui::Align::Center));
            }
            if !ui.is_rect_visible(cell) {
                continue;
            }
            if i + 6 >= cards.len() {
                near_end = true;
            }
            let img = Rect::from_min_size(cell.min, vec2(cw, img_h));
            let resp = ui.interact(cell, ui.scope_id().with(("wh-card", &c.key)), Sense::click_and_drag());
            let lit = crate::motion::lit(ui.ctx(), resp.id, resp.hovered());
            p.rect_filled(img, radius(8), theme::c(0x1e1e1f).lerp_to_gamma(theme::c(0x262627), lit));
            let tex = c.thumb.as_ref().and_then(|(key, src)| with(|s| s.thumbs.get(ui.ctx(), key, || Some(src.clone()))));
            match &tex {
                Some(t) => {
                    let size = t.size_vec2();
                    let k = (img.width() / size.x).max(img.height() / size.y);
                    let uv = Rect::from_center_size(
                        pos2(0.5, 0.5),
                        vec2((img.width() / (size.x * k)).min(1.0), (img.height() / (size.y * k)).min(1.0)),
                    );
                    p.add(egui::epaint::RectShape::filled(img, radius(8), Color32::WHITE).with_texture(t.id(), uv));
                }
                None => {
                    // No picture: the kind of file, large and quiet, over a faint box.
                    icons::paint(
                        &p,
                        Rect::from_center_size(img.center() - vec2(0.0, 8.0), vec2(30.0, 30.0)),
                        Icon::Warehouse,
                        Tokens::text_faint(),
                    );
                    p.text(
                        img.center() + vec2(0.0, 22.0),
                        Align2::CENTER_CENTER,
                        c.format.to_ascii_uppercase(),
                        theme::strong(11.0),
                        Tokens::text_faint(),
                    );
                }
            }
            if lit > 0.0 {
                p.rect_stroke(img, radius(8), Stroke::new(1.5, Tokens::accent().gamma_multiply(lit)), StrokeKind::Inside);
            }
            // Its kind in the corner (when there's a picture), "New" for a fresh download, ✓ once it's here.
            if tex.is_some() && !c.format.is_empty() {
                let g = p.layout_no_wrap(c.format.to_ascii_uppercase(), theme::strong(9.0), Color32::WHITE);
                let tag = Rect::from_min_size(img.left_bottom() + vec2(6.0, -g.size().y - 10.0), g.size() + vec2(10.0, 4.0));
                p.rect_filled(tag, radius(4), Color32::from_black_alpha(150));
                p.galley(tag.min + vec2(5.0, 2.0), g, Color32::WHITE);
            }
            if c.fresh {
                super::warehouse::new_tag(&p, img.right_top() + vec2(-6.0, 14.0));
            }
            let badge = img.right_top() + vec2(-14.0, 14.0);
            if let Some(f) = c.progress {
                p.circle_filled(badge, 10.0, Color32::from_black_alpha(170));
                if f >= 0.0 {
                    p.add(arc(badge, 7.0, f, Tokens::accent()));
                } else {
                    crate::report::spinner(&p, badge, ws.now);
                }
                ui.ctx().request_repaint();
            } else if c.file.is_some() && c.remote.is_some() {
                p.circle_filled(badge, 9.0, Tokens::good());
                p.line_segment([badge + vec2(-4.0, 0.2), badge + vec2(-1.2, 3.0)], Stroke::new(1.8, Color32::WHITE));
                p.line_segment([badge + vec2(-1.2, 3.0), badge + vec2(4.2, -2.8)], Stroke::new(1.8, Color32::WHITE));
            }
            // Under the picture: the name (two lines at most) and one quiet line.
            let tg = ui.ctx().fonts_mut(|f| f.layout_job(clipped(&c.title, theme::body(11.5), Tokens::text_strong(), cw, 2)));
            p.galley(pos2(cell.left(), img.bottom() + 4.0), tg, Tokens::text_strong());
            let (line, color) = match &c.error {
                Some(e) => (e.clone(), Tokens::danger()),
                None => (c.detail.clone(), Tokens::text_faint()),
            };
            let dg = ui.ctx().fonts_mut(|f| f.layout_job(clipped(&line, theme::body(10.5), color, cw, 1)));
            p.galley(pos2(cell.left(), cell.bottom() - 13.0), dg, color);

            // A longer look on hover: who made it and its license.
            let resp = if c.credit.is_empty() { resp } else { resp.on_hover_text(format!("{}\n{}", c.title, c.credit)) };
            // Click: bring it in (downloading first). Drag: drop it on the view where it goes.
            if resp.clicked() && c.opens() {
                match (&c.file, &c.remote, c.progress) {
                    (Some(f), ..) => acts.push(Act::Insert(f.clone(), c.units.clone(), c.entry.clone(), None, c.store_title())),
                    (None, Some((m, item)), None) => acts.push(Act::Fetch(Box::new(m.clone()), item.clone(), Some(None))),
                    (None, Some((m, item)), Some(_)) => acts.push(Act::Cancel(m.id.clone(), item.id.clone())),
                    _ => {}
                }
            }
            if resp.secondary_clicked() {
                with(|s| s.menu = resp.interact_pointer_pos().map(|at| (c.key.clone(), at, ws.now)));
            }
            if resp.drag_started() && c.opens() {
                match (&c.file, &c.remote) {
                    (Some(f), _) => {
                        ws.warehouse_drag =
                            Some(Dragged { path: f.clone(), units: c.units.clone(), name: c.store_title(), entry: c.entry.clone() })
                    }
                    // Not here yet: it downloads, and lands where it's dropped once it's here.
                    (None, Some((m, item))) => {
                        ws.warehouse_drag = Some(Dragged { path: PathBuf::new(), units: None, name: c.title.clone(), entry: None });
                        acts.push(Act::Fetch(Box::new(m.clone()), item.clone(), None));
                    }
                    _ => {}
                }
            }
            if resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            if resp.drag_stopped() {
                let drop = ui.input(|i| i.pointer.hover_pos()).filter(|p| ws.viewport_rect.contains(*p) && !area.contains(*p));
                let dragged = ws.warehouse_drag.take();
                if let (Some(at), Some(d)) = (drop, dragged) {
                    let spot = drop_point(ws, at);
                    if d.path.as_os_str().is_empty() {
                        if let Some((m, item)) = &c.remote {
                            acts.push(Act::Fetch(Box::new(m.clone()), item.clone(), Some(Some(spot))));
                        }
                    } else {
                        acts.push(Act::Insert(d.path, d.units, d.entry, Some(spot), d.name));
                    }
                }
            }
        }
    });
    // The dragged card's ghost under the pointer.
    if let (Some(d), Some(at)) = (&ws.warehouse_drag, ui.input(|i| i.pointer.hover_pos())) {
        let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.scope_id().with("wh-ghost")));
        let g = p.layout_no_wrap(d.name.clone(), theme::strong(11.5), Tokens::text_strong());
        let r = Rect::from_min_size(at + vec2(14.0, 10.0), g.size() + vec2(36.0, 12.0));
        p.rect_filled(r, radius(8), Tokens::panel());
        p.rect_stroke(r, radius(8), Stroke::new(1.0, Tokens::accent()), StrokeKind::Inside);
        icons::paint(&p, Rect::from_center_size(pos2(r.left() + 14.0, r.center().y), vec2(16.0, 16.0)), Icon::Warehouse, Tokens::icon());
        p.galley(pos2(r.left() + 28.0, r.center().y - g.size().y / 2.0), g, Tokens::text_strong());
        if ws.viewport_rect.contains(at) && !area.contains(at) {
            p.circle_stroke(at, 9.0, Stroke::new(2.0, Tokens::accent()));
        }
    }
    near_end
}

/// Text in at most `rows` lines of `width`, ending in "…" when there's more.
fn clipped(text: &str, font: egui::FontId, color: Color32, width: f32, rows: usize) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::simple(text.to_string(), font, color, width);
    job.wrap = egui::text::TextWrapping { max_width: width, max_rows: rows, break_anywhere: rows == 1, overflow_character: Some('…') };
    job
}

/// A progress ring from twelve o'clock.
fn arc(c: egui::Pos2, r: f32, f: f32, color: Color32) -> egui::Shape {
    let n = (f * 40.0).ceil().max(2.0) as usize;
    let pts: Vec<egui::Pos2> = (0..=n)
        .map(|k| {
            let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * f * k as f32 / n as f32;
            c + vec2(a.cos(), a.sin()) * r
        })
        .collect();
    egui::Shape::line(pts, Stroke::new(2.2, color))
}

/// Where a drop on the view lands: the surface under the pointer, else the ground (Z = 0) under it.
fn drop_point(ws: &Workspace, at: egui::Pos2) -> DVec3 {
    if let Some((_, hit)) = ws.pick_at(at) {
        return hit;
    }
    let (o, d) = ws.camera.ray(ws.local(at), ws.size());
    if d.z.abs() > 1e-9 {
        let t = -o.z / d.z;
        if t > 0.0 {
            return o + d * t;
        }
    }
    DVec3::ZERO
}

/// A card's right-click menu.
fn card_menu(ws: &mut Workspace, ui: &mut Ui, cards: &[Card], acts: &mut Vec<Act>) {
    let Some((key, at, opened)) = with(|s| s.menu.clone()) else { return };
    let Some(c) = cards.iter().find(|c| c.key == key) else {
        with(|s| s.menu = None);
        return;
    };
    let mut rows: Vec<(&str, Option<Icon>, bool)> = Vec::new();
    let mut what: Vec<u8> = Vec::new();
    let mut add = |label: &'static str, on: bool, w: u8| {
        rows.push((label, None, on));
        what.push(w);
    };
    add(if c.file.is_some() { "Insert" } else { "Download and Insert" }, c.progress.is_none() && c.opens(), 0);
    if c.remote.is_some() && c.file.is_none() {
        add("Download", c.progress.is_none(), 1);
    }
    if !c.page.is_empty() {
        add("Open Its Page", true, 2);
    }
    if c.file.is_some() {
        add(if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in Folder" }, true, 3);
    }
    if c.entry.is_some() {
        add("Remove from Library", true, 4);
    }
    let (picked, rect) = super::popover::native_menu_with(ui, "wh-card-menu", at, 200.0, ui.ctx().content_rect(), &rows);
    let outside =
        ws.now - opened > 0.2 && ui.input(|i| i.pointer.any_click() && i.pointer.interact_pos().is_some_and(|q| !rect.contains(q)));
    if let Some(i) = picked {
        match what.get(i) {
            Some(0) => match (&c.file, &c.remote) {
                (Some(f), _) => acts.push(Act::Insert(f.clone(), c.units.clone(), c.entry.clone(), None, c.store_title())),
                (None, Some((m, item))) => acts.push(Act::Fetch(Box::new(m.clone()), item.clone(), Some(None))),
                _ => {}
            },
            Some(1) => {
                if let Some((m, item)) = &c.remote {
                    acts.push(Act::Fetch(Box::new(m.clone()), item.clone(), None));
                }
            }
            Some(2) => acts.push(Act::Open(c.page.clone())),
            Some(3) => {
                if let Some(f) = &c.file {
                    acts.push(Act::Reveal(f.clone()));
                }
            }
            Some(4) => {
                if let Some(d) = &c.entry {
                    acts.push(Act::Remove(d.clone()));
                }
            }
            _ => {}
        }
    }
    if picked.is_some() || outside || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        with(|s| s.menu = None);
    }
}

// ——— For the browser bridge (browser_bridge.rs) ———

/// The library on this computer.
pub(super) fn library() -> Option<Library> {
    with(|s| s.lib().cloned())
}

/// Something was added to the library behind the panel's back: read it again.
pub(super) fn library_changed() {
    with(|s| s.entries = None);
}

pub(super) fn now_millis() -> u64 {
    now_ms()
}

pub(super) fn reveal_path(path: &Path) {
    reveal(path);
}

/// Brings a library model into the project, as a click on its card does.
pub(super) fn insert_entry(ws: &mut Workspace, e: &Entry, name: String) {
    insert(ws, e.main_file(), e.kept.units.clone(), Some(e.dir.clone()), None, name);
}

fn reveal(path: &Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg("-R").arg(path).spawn();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(format!("/select,{}", path.display())).spawn();
    #[cfg(target_os = "linux")]
    if let Some(dir) = path.parent() {
        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    let _ = path;
}

/// Brings a model in: quietly (no full-window card unless it takes a while), placed at `at` if dropped there,
/// picked with Move ready, and noted in the library as used in this project.
fn insert(ws: &mut Workspace, path: PathBuf, units: Option<String>, entry: Option<PathBuf>, at: Option<DVec3>, name: String) {
    if !path.is_file() {
        ws.toast(crate::i18n::tr("That file isn't there any more"));
        return;
    }
    let mut params = json!({ "path": path });
    // A store's model is named as the store names it (its files' names are often codes).
    if !name.is_empty() {
        params["name"] = json!(name);
    }
    if let Some(u) = units {
        params["units"] = json!(u);
    }
    if super::import_prefs::wants_sheet(&path) {
        let mode = super::import_prefs::mode_index(&ws.settings.import_mode);
        params["heal"] = super::import_prefs::heal_param(mode, ws.settings.import_custom, ws.settings.import_curves);
    }
    let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    ws.start_quiet_import(params, file, at);
    if let Some(dir) = entry {
        let project = ws.session.doc.name.clone();
        with(|s| {
            if let (Some(lib), Some(mut e)) = (s.lib().cloned(), s.entries().into_iter().find(|e| e.dir == dir)) {
                let _ = lib.used(&mut e, &project, now_ms());
                s.entries = None;
            }
        });
    }
}
