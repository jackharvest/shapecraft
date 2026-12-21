//! The browser bridge: ShapeCraft's browser extension hands the models you download on sites without an API
//! (Printables, Thingiverse, MakerWorld…) to the app, with the page they came from, so they land in the Shape
//! Warehouse (and the open project) without a trip through the Downloads folder.
//!
//! A tiny HTTP server on 127.0.0.1, only while the person has turned it on. The checks, in order:
//! - It listens on the loopback address only, and the `Host` header must name it (no DNS rebinding).
//! - A request that says where it comes from (`Origin`) must come from ShapeCraft's extension. Web pages always
//!   say, so no page can talk to it; nothing answers them with CORS headers either.
//! - Everything but `hello` and pairing needs a token, and a token only comes from pairing: the extension asks, the
//!   app shows a card with a code (the extension shows the same one), and the person clicks Allow. Pairing is only
//!   open for a few minutes after the person asks for it in the app. Tokens are kept as SHA-256 hashes.
//! - Requests are small JSON (64 KB at most), read with time limits, a few at a time.
//!
//! The bridge never opens or imports anything itself: the app takes what was sent ([`Bridge::take_sent`]), checks
//! the file and brings it in, and reports back ([`Bridge::set_status`]) for the extension to show.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The ports tried, in order (the first free one is used; the extension tries them all).
pub const PORTS: [u16; 4] = [47719, 47720, 47721, 47722];
/// ShapeCraft's extension (its id is fixed by the public key in its manifest).
pub const EXTENSION_ORIGIN: &str = "chrome-extension://kcpfgioeghdmhamhpfdlgmmgdiadkbad";
/// The protocol's version: what the extension checks before it sends anything.
pub const PROTOCOL: u32 = 1;
/// How long pairing stays open after the person asks for it.
pub const PAIRING_OPEN: Duration = Duration::from_secs(5 * 60);

const MOST_HEAD: usize = 16 << 10;
const MOST_BODY: usize = 64 << 10;
/// A page's own copy of its picture, as text: well inside a request.
const MOST_PICTURE: usize = 48 << 10;
const MOST_CONNECTIONS: usize = 16;
const MOST_WAITING_PAIRS: usize = 4;
const MOST_TOKENS: usize = 16;
const MOST_SENT_KEPT: usize = 200;

/// The page a model came from, as the extension read it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageInfo {
    pub url: String,
    pub title: String,
    pub author: String,
    pub license: String,
    /// A picture of the model (https).
    pub thumbnail: String,
    /// The site's name ("Printables").
    pub site: String,
    /// The picture as the page has it ("data:image/jpeg;base64,…", small), for sites that don't hand it to others.
    pub picture: String,
}

impl PageInfo {
    fn tidy(mut self) -> Self {
        self.url = https_or_empty(short(&self.url, 2048));
        self.thumbnail = https_or_empty(short(&self.thumbnail, 2048));
        self.title = short(&self.title, 120);
        self.author = short(&self.author, 80);
        self.license = short(&self.license, 60);
        self.site = short(&self.site, 40);
        if self.picture.len() > MOST_PICTURE
            || !(self.picture.starts_with("data:image/jpeg;base64,") || self.picture.starts_with("data:image/png;base64,"))
        {
            self.picture.clear();
        }
        self
    }

    /// The page's own copy of the picture, decoded (None when it gave none).
    pub fn picture_bytes(&self) -> Option<Vec<u8>> {
        use base64::Engine as _;
        let (_, data) = self.picture.split_once(";base64,")?;
        base64::engine::general_purpose::STANDARD.decode(data).ok()
    }

    /// The page's host ("www.printables.com"), lowercase.
    pub fn host(&self) -> String {
        crate::net::parse(&self.url).map(|a| a.host).unwrap_or_default()
    }
}

fn short(s: &str, n: usize) -> String {
    s.trim().chars().filter(|c| !c.is_control()).take(n).collect()
}

fn https_or_empty(s: String) -> String {
    if s.starts_with("https://") { s } else { String::new() }
}

/// A file the extension handed over.
#[derive(Clone, Debug, PartialEq)]
pub struct Sent {
    pub id: u64,
    /// Where the browser saved it (the app checks it before reading it).
    pub path: PathBuf,
    pub page: PageInfo,
    /// Into the open project (true), or only into the library.
    pub place: bool,
    /// The browser that sent it ("Chrome"), as it said when it paired.
    pub browser: String,
    /// The file's name before the browser numbered it ("part.stl" for "part (1).stl"), when it said: a plain name of
    /// the same kind as `path`, or "".
    pub name: String,
}

/// What became of a sent file, for the extension to show.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum Status {
    /// Not taken by the app yet.
    Waiting,
    /// Being copied into the library or brought in.
    Working,
    /// In the library, and in `project` when it was placed there.
    Done {
        project: Option<String>,
        title: String,
    },
    Failed {
        message: String,
    },
}

/// A browser asking to pair, shown in the app until the person answers.
#[derive(Clone, Debug, PartialEq)]
pub struct PairAsk {
    pub id: u64,
    pub browser: String,
    /// The same digits the extension shows, so the person knows which browser it is.
    pub code: String,
}

#[derive(Clone, Debug)]
enum PairState {
    Waiting,
    Allowed(String),
    Denied,
}

#[derive(Clone, Debug)]
struct Pairing {
    ask: PairAsk,
    state: PairState,
    at: Instant,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Paired {
    /// SHA-256 of the token, hex.
    hash: String,
    browser: String,
    added: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct TokenFile {
    tokens: Vec<Paired>,
}

struct Shared {
    port: u16,
    version: String,
    file: PathBuf,
    tokens: Mutex<Vec<Paired>>,
    pairing_until: Mutex<Option<Instant>>,
    pairings: Mutex<Vec<Pairing>>,
    sent: Mutex<Vec<Sent>>,
    status: Mutex<HashMap<u64, Status>>,
    project: Mutex<Option<String>>,
    next: AtomicU64,
    connections: AtomicUsize,
    stop: AtomicBool,
    /// Last time a paired browser asked anything (ms since 1970).
    seen: AtomicU64,
    wake: Box<dyn Fn() + Send + Sync>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_hex(s: &str) -> String {
    use sha2::Digest;
    hex(&sha2::Sha256::digest(s.as_bytes()))
}

fn random_bytes<const N: usize>() -> Result<[u8; N], String> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| format!("no randomness for the bridge ({e})"))?;
    Ok(b)
}

/// The running bridge. Dropping it stops the server.
pub struct Bridge {
    shared: Arc<Shared>,
}

impl Bridge {
    /// Starts listening on the first free port of [`PORTS`] (`SHAPECRAFT_BRIDGE_PORT` names another), keeping
    /// paired browsers in `dir/bridge.json`. `wake` is called when something arrives for the app to look at.
    pub fn start(dir: &Path, version: &str, wake: Box<dyn Fn() + Send + Sync>) -> Result<Self, String> {
        let ports: Vec<u16> = match std::env::var("SHAPECRAFT_BRIDGE_PORT").ok().and_then(|p| p.parse().ok()) {
            Some(p) => vec![p],
            None => PORTS.to_vec(),
        };
        Self::start_on(&ports, dir, version, wake)
    }

    /// [`Bridge::start`] on the given ports (0: any free port, for tests).
    pub fn start_on(ports: &[u16], dir: &Path, version: &str, wake: Box<dyn Fn() + Send + Sync>) -> Result<Self, String> {
        let mut last = String::from("no port to listen on");
        let listener = ports.iter().find_map(|&p| match TcpListener::bind(("127.0.0.1", p)) {
            Ok(l) => Some(l),
            Err(e) => {
                last = format!("port {p}: {e}");
                None
            }
        });
        let listener = listener.ok_or_else(|| format!("the browser bridge couldn't listen ({last})"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let file = dir.join("bridge.json");
        let tokens = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str::<TokenFile>(&t).ok())
            .map(|f| f.tokens)
            .unwrap_or_default();
        let shared = Arc::new(Shared {
            port,
            version: version.to_string(),
            file,
            tokens: Mutex::new(tokens),
            pairing_until: Mutex::new(None),
            pairings: Mutex::new(Vec::new()),
            sent: Mutex::new(Vec::new()),
            status: Mutex::new(HashMap::new()),
            project: Mutex::new(None),
            next: AtomicU64::new(1),
            connections: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
            seen: AtomicU64::new(0),
            wake,
        });
        let s2 = shared.clone();
        std::thread::Builder::new()
            .name("browser-bridge".into())
            .spawn(move || serve(listener, s2))
            .map_err(|e| format!("the browser bridge couldn't start ({e})"))?;
        log::info!("browser bridge listening on 127.0.0.1:{port}");
        Ok(Self { shared })
    }

    pub fn port(&self) -> u16 {
        self.shared.port
    }

    /// Lets browsers ask to pair for the next [`PAIRING_OPEN`].
    pub fn open_pairing(&self) {
        *lock(&self.shared.pairing_until) = Some(Instant::now() + PAIRING_OPEN);
    }

    pub fn close_pairing(&self) {
        *lock(&self.shared.pairing_until) = None;
        lock(&self.shared.pairings).retain(|p| !matches!(p.state, PairState::Waiting));
    }

    pub fn pairing_open(&self) -> bool {
        self.shared.pairing_open()
    }

    /// Browsers waiting for the person's answer.
    pub fn pair_asks(&self) -> Vec<PairAsk> {
        lock(&self.shared.pairings).iter().filter(|p| matches!(p.state, PairState::Waiting)).map(|p| p.ask.clone()).collect()
    }

    /// The person's answer to a browser asking to pair. Allowing makes its token (handed over when it next asks).
    pub fn answer(&self, id: u64, allow: bool) -> Result<(), String> {
        let mut pairings = lock(&self.shared.pairings);
        let p = pairings.iter_mut().find(|p| p.ask.id == id).ok_or("that browser stopped asking")?;
        if !allow {
            p.state = PairState::Denied;
            return Ok(());
        }
        let token = hex(&random_bytes::<32>()?);
        let mut tokens = lock(&self.shared.tokens);
        tokens.push(Paired { hash: sha256_hex(&token), browser: p.ask.browser.clone(), added: now_ms() });
        // The oldest go first once there are many (each browser profile pairs once).
        let extra = tokens.len().saturating_sub(MOST_TOKENS);
        tokens.drain(..extra);
        self.shared.save(&tokens)?;
        p.state = PairState::Allowed(token);
        drop(tokens);
        drop(pairings);
        // Paired: no more asking until the person opens it again.
        *lock(&self.shared.pairing_until) = None;
        Ok(())
    }

    /// How many browsers are paired.
    pub fn paired(&self) -> usize {
        lock(&self.shared.tokens).len()
    }

    /// The paired browsers' names ("Chrome", "Edge"), oldest first.
    pub fn browsers(&self) -> Vec<String> {
        lock(&self.shared.tokens).iter().map(|t| t.browser.clone()).collect()
    }

    /// When a paired browser last asked anything (ms since 1970; 0 never).
    pub fn last_seen(&self) -> u64 {
        self.shared.seen.load(Ordering::Relaxed)
    }

    /// Forgets every paired browser.
    pub fn forget_all(&self) -> Result<(), String> {
        let mut tokens = lock(&self.shared.tokens);
        tokens.clear();
        self.shared.save(&tokens)
    }

    /// The open project's name, for the extension to say where things will go (None: none open).
    pub fn set_project(&self, name: Option<String>) {
        *lock(&self.shared.project) = name;
    }

    /// Files sent since last asked.
    pub fn take_sent(&self) -> Vec<Sent> {
        std::mem::take(&mut *lock(&self.shared.sent))
    }

    pub fn set_status(&self, id: u64, status: Status) {
        let mut all = lock(&self.shared.status);
        all.insert(id, status);
        if all.len() > MOST_SENT_KEPT {
            let oldest = all.keys().copied().min().unwrap_or(0);
            all.remove(&oldest);
        }
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        // (A connection of our own wakes the accept loop so it sees the stop.)
        let _ = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], self.shared.port)), Duration::from_millis(200));
    }
}

impl Shared {
    fn pairing_open(&self) -> bool {
        lock(&self.pairing_until).is_some_and(|t| Instant::now() < t)
    }

    fn save(&self, tokens: &[Paired]) -> Result<(), String> {
        if let Some(d) = self.file.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("couldn't make {}: {e}", d.display()))?;
        }
        let text = serde_json::to_string_pretty(&TokenFile { tokens: tokens.to_vec() }).map_err(|e| e.to_string())?;
        std::fs::write(&self.file, text).map_err(|e| format!("couldn't write {}: {e}", self.file.display()))
    }

    /// The paired browser a request's token belongs to.
    fn who(&self, req: &Request) -> Option<String> {
        let token = req.header("authorization")?.strip_prefix("Bearer ")?.trim();
        if token.len() != 64 {
            return None;
        }
        let hash = sha256_hex(token);
        let found = lock(&self.tokens).iter().find(|p| p.hash == hash).map(|p| p.browser.clone());
        if found.is_some() {
            self.seen.store(now_ms(), Ordering::Relaxed);
        }
        found
    }
}

fn serve(listener: TcpListener, shared: Arc<Shared>) {
    for stream in listener.incoming() {
        if shared.stop.load(Ordering::Relaxed) {
            break;
        }
        let Ok(stream) = stream else { continue };
        if shared.connections.load(Ordering::Relaxed) >= MOST_CONNECTIONS {
            continue;
        }
        shared.connections.fetch_add(1, Ordering::Relaxed);
        let s2 = shared.clone();
        let spawned = std::thread::Builder::new().name("browser-bridge-request".into()).spawn(move || {
            handle(stream, &s2);
            s2.connections.fetch_sub(1, Ordering::Relaxed);
        });
        if spawned.is_err() {
            shared.connections.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// A request as read.
#[derive(Debug, Default)]
struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

fn read_request(stream: &mut TcpStream) -> Result<Request, (u16, &'static str)> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > MOST_HEAD {
            return Err((431, "headers too large"));
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return Err((400, "incomplete request")),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let head = std::str::from_utf8(&buf[..head_end]).map_err(|_| (400, "bad request"))?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or("").split(' ');
    let method = first.next().unwrap_or("").to_string();
    let path = first.next().unwrap_or("").to_string();
    let mut req = Request { method, path, ..Default::default() };
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            req.headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let len: usize = req.header("content-length").map_or(Ok(0), str::parse).map_err(|_| (400, "bad length"))?;
    if len > MOST_BODY {
        return Err((413, "too large"));
    }
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < len {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return Err((400, "incomplete body")),
            Ok(n) => body.extend_from_slice(&chunk[..n]),
        }
    }
    body.truncate(len);
    req.body = body;
    Ok(req)
}

fn respond(stream: &mut TcpStream, status: u16, body: &Value, ours: bool) {
    let text = body.to_string();
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        _ => "Error",
    };
    let cors = if ours { format!("Access-Control-Allow-Origin: {EXTENSION_ORIGIN}\r\nVary: Origin\r\n") } else { String::new() };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\n{cors}Connection: close\r\n\r\n",
        text.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(text.as_bytes());
    let _ = stream.flush();
}

fn handle(mut stream: TcpStream, shared: &Shared) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let req = match read_request(&mut stream) {
        Ok(r) => r,
        Err((code, msg)) => return respond(&mut stream, code, &json!({ "error": msg }), false),
    };
    // Only this computer's own name for itself (a page whose name points here can't get in).
    let host_ok =
        req.header("host").is_some_and(|h| h == format!("127.0.0.1:{}", shared.port) || h == format!("localhost:{}", shared.port));
    if !host_ok {
        return respond(&mut stream, 403, &json!({ "error": "wrong host" }), false);
    }
    let ours = match req.header("origin") {
        None => true,
        Some(o) => o == EXTENSION_ORIGIN,
    };
    if !ours {
        return respond(&mut stream, 403, &json!({ "error": "only ShapeCraft's browser extension may connect" }), false);
    }
    if req.method == "POST" && !req.header("content-type").is_some_and(|c| c.starts_with("application/json")) {
        return respond(&mut stream, 415, &json!({ "error": "JSON only" }), true);
    }
    let (code, body) = route(&req, shared);
    respond(&mut stream, code, &body, true);
}

fn route(req: &Request, shared: &Shared) -> (u16, Value) {
    let path = req.path.split('?').next().unwrap_or("");
    let body: Value = if req.body.is_empty() { json!({}) } else { serde_json::from_slice(&req.body).unwrap_or(Value::Null) };
    if body.is_null() {
        return (400, json!({ "error": "that isn't JSON" }));
    }
    match (req.method.as_str(), path) {
        ("GET", "/v1/hello") => {
            let paired = shared.who(req).is_some();
            let project = if paired { lock(&shared.project).clone() } else { None };
            (
                200,
                json!({
                    "app": "ShapeCraft",
                    "version": shared.version,
                    "protocol": PROTOCOL,
                    "paired": paired,
                    "pairing": shared.pairing_open(),
                    "project": project,
                }),
            )
        }
        ("POST", "/v1/pair") => {
            if !shared.pairing_open() {
                return (409, json!({ "error": "pairing-closed" }));
            }
            let browser = short(body["browser"].as_str().unwrap_or("Browser"), 30);
            let mut pairings = lock(&shared.pairings);
            pairings.retain(|p| p.at.elapsed() < PAIRING_OPEN);
            if pairings.iter().filter(|p| matches!(p.state, PairState::Waiting)).count() >= MOST_WAITING_PAIRS {
                return (429, json!({ "error": "too many browsers asking" }));
            }
            let Ok(r) = random_bytes::<2>() else { return (500, json!({ "error": "no randomness" })) };
            let code = format!("{:04}", u16::from_le_bytes(r) % 10_000);
            let id = shared.next.fetch_add(1, Ordering::Relaxed);
            pairings.push(Pairing { ask: PairAsk { id, browser, code: code.clone() }, state: PairState::Waiting, at: Instant::now() });
            drop(pairings);
            (shared.wake)();
            (200, json!({ "request": id, "code": code }))
        }
        ("POST", "/v1/pair/wait") => {
            let id = body["request"].as_u64().unwrap_or(0);
            let mut pairings = lock(&shared.pairings);
            let Some(i) = pairings.iter().position(|p| p.ask.id == id) else { return (404, json!({ "state": "gone" })) };
            match pairings[i].state.clone() {
                PairState::Waiting if pairings[i].at.elapsed() > PAIRING_OPEN => {
                    pairings.remove(i);
                    (200, json!({ "state": "gone" }))
                }
                PairState::Waiting => (200, json!({ "state": "waiting" })),
                // The token goes out once.
                PairState::Allowed(token) => {
                    pairings.remove(i);
                    (200, json!({ "state": "allowed", "token": token }))
                }
                PairState::Denied => {
                    pairings.remove(i);
                    (200, json!({ "state": "denied" }))
                }
            }
        }
        _ => {
            let Some(browser) = shared.who(req) else { return (401, json!({ "error": "not paired" })) };
            authed(req, &body, path, browser, shared)
        }
    }
}

/// A file name as the browser first meant it: kept only when it's one plain name (no folders) of the same kind as the
/// saved file.
fn plain_name(name: &str, saved: &std::path::Path) -> String {
    let kind = |n: &std::path::Path| n.extension().map(|e| e.to_string_lossy().to_ascii_lowercase());
    let n = std::path::Path::new(name);
    let plain = !name.is_empty()
        && name.len() <= 255
        && !name.contains(['/', '\\', '\0'])
        && name != "."
        && name != ".."
        && n.file_name().is_some_and(|f| f == name);
    if plain && kind(n).is_some() && kind(n) == kind(saved) { name.to_string() } else { String::new() }
}

fn authed(req: &Request, body: &Value, path: &str, browser: String, shared: &Shared) -> (u16, Value) {
    match (req.method.as_str(), path) {
        ("POST", "/v1/send") => {
            let raw = body["path"].as_str().unwrap_or("");
            let p = PathBuf::from(raw);
            if raw.is_empty() || raw.len() > 4096 || !p.is_absolute() {
                return (400, json!({ "error": "the file's place on disk is needed" }));
            }
            let page: PageInfo = serde_json::from_value(body["page"].clone()).unwrap_or_default();
            let id = shared.next.fetch_add(1, Ordering::Relaxed);
            let place = body["place"].as_bool().unwrap_or(true);
            let name = plain_name(body["name"].as_str().unwrap_or(""), &p);
            {
                let mut sent = lock(&shared.sent);
                if sent.len() >= 64 {
                    return (429, json!({ "error": "ShapeCraft is busy; try again in a moment" }));
                }
                sent.push(Sent { id, path: p, page: page.tidy(), place, browser, name });
            }
            lock(&shared.status).insert(id, Status::Waiting);
            (shared.wake)();
            (200, json!({ "id": id }))
        }
        ("GET", p) if p.starts_with("/v1/sent/") => {
            let id: u64 = p["/v1/sent/".len()..].parse().unwrap_or(0);
            match lock(&shared.status).get(&id) {
                Some(s) => (200, serde_json::to_value(s).unwrap_or(Value::Null)),
                None => (404, json!({ "state": "gone" })),
            }
        }
        ("POST", "/v1/unpair") => {
            let hash = req.header("authorization").and_then(|a| a.strip_prefix("Bearer ")).map(|t| sha256_hex(t.trim()));
            let mut tokens = lock(&shared.tokens);
            tokens.retain(|t| Some(&t.hash) != hash.as_ref());
            match shared.save(&tokens) {
                Ok(()) => (200, json!({ "ok": true })),
                Err(e) => (500, json!({ "error": e })),
            }
        }
        _ => (404, json!({ "error": "no such thing" })),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn a_page_picture_is_kept_only_small_and_an_image() {
        let page = |p: &str| PageInfo { picture: p.into(), ..Default::default() }.tidy();
        assert_eq!(page("data:image/jpeg;base64,/9j/").picture_bytes(), Some(vec![0xff, 0xd8, 0xff]));
        assert_eq!(page("data:text/html;base64,PGI+").picture, "");
        assert_eq!(page("https://x.com/a.jpg").picture, "");
        assert_eq!(page(&format!("data:image/png;base64,{}", "A".repeat(MOST_PICTURE))).picture, "");
        assert_eq!(page("").picture_bytes(), None);
    }

    #[test]
    fn a_first_name_is_kept_only_when_plain_and_alike() {
        let saved = std::path::Path::new("/dl/part (1).stl");
        assert_eq!(plain_name("part.stl", saved), "part.stl");
        assert_eq!(plain_name("#3DBenchy.STL", saved), "#3DBenchy.STL");
        for bad in ["", "../part.stl", "a/part.stl", "a\\part.stl", "part.obj", "part", "..", "x.stl\0"] {
            assert_eq!(plain_name(bad, saved), "", "{bad:?}");
        }
    }

    struct Answer {
        status: u16,
        body: Value,
    }

    fn ask(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Answer {
        let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        let mut text = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n");
        for (k, v) in headers {
            text.push_str(&format!("{k}: {v}\r\n"));
        }
        if method == "POST" {
            text.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", body.len()));
        }
        text.push_str("\r\n");
        text.push_str(body);
        s.write_all(text.as_bytes()).expect("write");
        let mut out = String::new();
        s.read_to_string(&mut out).expect("read");
        let status = out.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
        let body = out.split("\r\n\r\n").nth(1).and_then(|b| serde_json::from_str(b).ok()).unwrap_or(Value::Null);
        Answer { status, body }
    }

    fn bridge(dir: &Path) -> Bridge {
        Bridge::start_on(&[0], dir, "9.9.9", Box::new(|| {})).expect("start")
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sc-bridge-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn pair(b: &Bridge) -> String {
        let port = b.port();
        b.open_pairing();
        let a = ask(port, "POST", "/v1/pair", &[("Origin", EXTENSION_ORIGIN)], r#"{"browser":"Chrome"}"#);
        assert_eq!(a.status, 200);
        let id = a.body["request"].as_u64().expect("request");
        let asks = b.pair_asks();
        assert_eq!(asks.len(), 1);
        assert_eq!(asks[0].code, a.body["code"].as_str().expect("code"));
        assert_eq!(ask(port, "POST", "/v1/pair/wait", &[], &format!(r#"{{"request":{id}}}"#)).body["state"], "waiting");
        b.answer(id, true).expect("allow");
        let w = ask(port, "POST", "/v1/pair/wait", &[], &format!(r#"{{"request":{id}}}"#));
        assert_eq!(w.body["state"], "allowed");
        // Only once.
        assert_eq!(ask(port, "POST", "/v1/pair/wait", &[], &format!(r#"{{"request":{id}}}"#)).status, 404);
        w.body["token"].as_str().expect("token").to_string()
    }

    #[test]
    fn pairs_then_takes_files() {
        let dir = tmp("pair");
        let b = bridge(&dir);
        let port = b.port();
        let hello = ask(port, "GET", "/v1/hello", &[], "");
        assert_eq!((hello.status, hello.body["paired"].as_bool(), hello.body["protocol"].as_u64()), (200, Some(false), Some(1)));
        // Nothing gets in without a token.
        let file = dir.join("benchy.stl");
        let send = format!(r#"{{"path":{},"page":{{"title":"Benchy","url":"https://www.printables.com/model/1"}}}}"#, json!(file));
        assert_eq!(ask(port, "POST", "/v1/send", &[], &send).status, 401);
        let token = pair(&b);
        let auth = format!("Bearer {token}");
        assert_eq!(ask(port, "GET", "/v1/hello", &[("Authorization", &auth)], "").body["paired"], true);
        let a = ask(port, "POST", "/v1/send", &[("Authorization", &auth), ("Origin", EXTENSION_ORIGIN)], &send);
        assert_eq!(a.status, 200);
        let id = a.body["id"].as_u64().expect("id");
        let sent = b.take_sent();
        assert_eq!(sent.len(), 1);
        assert_eq!((sent[0].path.clone(), sent[0].page.title.as_str(), sent[0].browser.as_str()), (file, "Benchy", "Chrome"));
        assert_eq!(ask(port, "GET", &format!("/v1/sent/{id}"), &[("Authorization", &auth)], "").body["state"], "waiting");
        b.set_status(id, Status::Done { project: Some("Desk".into()), title: "Benchy".into() });
        let st = ask(port, "GET", &format!("/v1/sent/{id}"), &[("Authorization", &auth)], "").body;
        assert_eq!((st["state"].as_str(), st["project"].as_str()), (Some("done"), Some("Desk")));
        // The token is kept (hashed) for the next run.
        let kept = std::fs::read_to_string(dir.join("bridge.json")).expect("kept");
        assert!(!kept.contains(&token) && kept.contains(&sha256_hex(&token)));
        drop(b);
        let b = bridge(&dir);
        assert_eq!(ask(b.port(), "GET", "/v1/hello", &[("Authorization", &auth)], "").body["paired"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pages_and_strangers_are_turned_away() {
        let dir = tmp("strangers");
        let b = bridge(&dir);
        let port = b.port();
        // Pairing is shut until the person opens it.
        assert_eq!(ask(port, "POST", "/v1/pair", &[], "{}").status, 409);
        b.open_pairing();
        // A web page (any other origin) can't, even while it's open.
        assert_eq!(ask(port, "POST", "/v1/pair", &[("Origin", "https://evil.example")], "{}").status, 403);
        assert_eq!(ask(port, "POST", "/v1/pair", &[("Origin", "chrome-extension://abcdefghijklmnopabcdefghijklmnop")], "{}").status, 403);
        // Another name for this computer (DNS rebinding).
        let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        s.write_all(b"GET /v1/hello HTTP/1.1\r\nHost: evil.example:47719\r\n\r\n").expect("write");
        let mut out = String::new();
        s.read_to_string(&mut out).expect("read");
        assert!(out.starts_with("HTTP/1.1 403"), "{out}");
        // Form posts (no JSON) are refused before anything else is read.
        let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        s.write_all(
            format!("POST /v1/pair HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: text/plain\r\nContent-Length: 2\r\n\r\n{{}}")
                .as_bytes(),
        )
        .expect("write");
        let mut out = String::new();
        s.read_to_string(&mut out).expect("read");
        assert!(out.starts_with("HTTP/1.1 415"), "{out}");
        // A wrong token.
        let bad = format!("Bearer {}", "0".repeat(64));
        assert_eq!(ask(port, "GET", "/v1/sent/1", &[("Authorization", &bad)], "").status, 401);
        // Denied stays denied.
        let a = ask(port, "POST", "/v1/pair", &[], r#"{"browser":"Edge"}"#);
        let id = a.body["request"].as_u64().expect("request");
        b.answer(id, false).expect("deny");
        assert_eq!(ask(port, "POST", "/v1/pair/wait", &[], &format!(r#"{{"request":{id}}}"#)).body["state"], "denied");
        // Relative paths and oversized bodies.
        let token = pair(&b);
        let auth = format!("Bearer {token}");
        assert_eq!(ask(port, "POST", "/v1/send", &[("Authorization", &auth)], r#"{"path":"benchy.stl"}"#).status, 400);
        let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        let head = format!(
            "POST /v1/send HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: {auth}\r\nContent-Type: application/json\r\nContent-Length: 999999\r\n\r\n"
        );
        s.write_all(head.as_bytes()).expect("write");
        let mut out = String::new();
        s.read_to_string(&mut out).expect("read");
        assert!(out.starts_with("HTTP/1.1 413"), "{out}");
        // Forgetting.
        b.forget_all().expect("forget");
        assert_eq!(ask(port, "GET", "/v1/sent/1", &[("Authorization", &auth)], "").status, 401);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn page_info_is_tidied() {
        let p = PageInfo {
            url: "javascript:alert(1)".into(),
            thumbnail: "http://plain.example/a.png".into(),
            title: format!("  A\u{7}{}", "b".repeat(300)),
            ..Default::default()
        }
        .tidy();
        assert_eq!((p.url.as_str(), p.thumbnail.as_str()), ("", ""));
        assert_eq!(p.title.chars().count(), 120);
        assert!(p.title.starts_with("Ab"));
    }
}
