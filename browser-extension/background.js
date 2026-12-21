// ShapeCraft's extension, service worker: finds the app on this computer, pairs with it, and hands it the model
// files the person downloads on model sites (with the page they came from).
//
// The browser stops this worker whenever it's idle, so everything that has to outlive a moment is kept in
// chrome.storage (session: this browser run; local: across runs). Nothing here reads a page: the page script
// (content.js) says what page a tab shows, and the browser's downloads say what arrived.
"use strict";
importScripts("sites.js");

const ARMED_FOR_MS = 90 * 1000;     // ShapeCraft's button on a page: the next download from it goes to the app,
const ARMED_PARTS_MS = 15 * 1000;   // and the others that one click starts (a model in parts) soon after it.
const PAGE_FRESH_MS = 30 * 60 * 1000;
const RECENT_MAX = 20;

// ——— Storage ———

async function settings() {
  const { settings } = await chrome.storage.local.get("settings");
  return { auto: true, place: true, anySite: false, ...(settings || {}) };
}

async function link() {
  const { link } = await chrome.storage.local.get("link");
  return link || null; // { port, token, version }
}

async function session(key, fallback) {
  const got = await chrome.storage.session.get(key);
  return got[key] ?? fallback;
}

async function setSession(key, value) {
  await chrome.storage.session.set({ [key]: value });
}

// Events arrive together (a download's start and end, several tabs): read-modify-write steps go one at a time.
let queue = Promise.resolve();
function serial(fn) {
  const run = queue.then(fn, fn);
  queue = run.catch(() => {});
  return run;
}

// ——— Talking to the app ———

async function call(port, method, path, body, token) {
  const headers = {};
  if (body !== undefined) headers["Content-Type"] = "application/json";
  if (token) headers["Authorization"] = "Bearer " + token;
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), 2500);
  try {
    const r = await fetch(`http://127.0.0.1:${port}${path}`, {
      method, headers, body: body === undefined ? undefined : JSON.stringify(body), signal: ctl.signal,
      cache: "no-store", credentials: "omit",
    });
    let json = {};
    try { json = await r.json(); } catch { /* not JSON */ }
    return { status: r.status, json };
  } finally {
    clearTimeout(timer);
  }
}

// The running app: { port, hello, paired } or null when it isn't running.
async function findApp() {
  const l = await link();
  const order = l ? [l.port, ...SC.ports.filter(p => p !== l.port)] : SC.ports;
  let firstFound = null;
  for (const port of order) {
    try {
      const { status, json } = await call(port, "GET", "/v1/hello", undefined, l?.token);
      if (status !== 200 || json.app !== "ShapeCraft") continue;
      if (json.paired) {
        if (!l || l.port !== port) await chrome.storage.local.set({ link: { ...l, port } });
        return { port, hello: json, paired: true };
      }
      firstFound ??= { port, hello: json, paired: false };
    } catch { /* nothing on that port */ }
  }
  return firstFound;
}

function browserName() {
  const brands = (navigator.userAgentData?.brands || []).map(b => b.brand);
  if (brands.some(b => /Edge/i.test(b))) return "Edge";
  if (brands.some(b => /Opera/i.test(b))) return "Opera";
  if (navigator.brave) return "Brave";
  if (brands.some(b => /Chrom/i.test(b))) return "Chrome";
  return "Your browser";
}

// ——— Which page a download came from ———

// The page script reports each model page shown: { url, title, author, license, thumbnail, site, at }.
function rememberPage(tabId, page) {
  return serial(async () => {
  const pages = await session("pages", {});
  pages[tabId] = { ...page, at: Date.now() };
  await setSession("pages", pages);
  });
}

async function pageFor(item) {
  const pages = await session("pages", {});
  const now = Date.now();
  const list = Object.entries(pages).filter(([, p]) => now - p.at < PAGE_FRESH_MS);
  const ref = item.referrer || "";
  // The page the download was started from, by address…
  let found = list.find(([, p]) => ref && (p.url === ref || ref.startsWith(p.url)));
  // …or the most recent page on the same site.
  if (!found) {
    const site = SC.siteFor(ref) || SC.siteFor(item.url) || SC.siteFor(item.finalUrl);
    if (site) found = list.filter(([, p]) => SC.siteFor(p.url)?.id === site.id).sort((a, b) => b[1].at - a[1].at)[0];
  }
  return found ? { tabId: Number(found[0]), page: found[1] } : null;
}

// ——— Downloads ———

chrome.downloads.onCreated.addListener(item => serial(async () => {
  // The browser also reports its old downloads as created when it loads its download history: only a download that
  // has just started is new.
  const started = Date.parse(item.startTime || "");
  if (item.state !== "in_progress" || !(Date.now() - started < 60_000)) return;
  const s = await settings();
  const armed = await session("armed", null);
  const now = Date.now();
  let reason = null, from = null;
  if (armed && now - armed.at < ARMED_FOR_MS && !(armed.first && now - armed.first > ARMED_PARTS_MS)) {
    reason = "button";
    from = { tabId: armed.tabId, page: armed.page };
    if (!armed.first) await setSession("armed", { ...armed, first: now });
  } else {
    const forced = await session("forced", {});
    if (forced[item.url]) {
      reason = "menu";
      from = forced[item.url];
      delete forced[item.url];
      await setSession("forced", forced);
    } else if (s.auto) {
      const site = SC.siteFor(item.referrer) || SC.siteFor(item.url) || SC.siteFor(item.finalUrl);
      if (site || s.anySite) {
        reason = "auto";
        from = await pageFor(item);
      }
    }
  }
  if (!reason) return;
  const watching = await session("watching", {});
  watching[item.id] = { reason, tabId: from?.tabId ?? null, page: from?.page ?? null, at: now };
  await setSession("watching", watching);
}));

// The name the site gave a file, before the browser numbers a second copy ("part (1).stl"): ShapeCraft keeps that one.
chrome.downloads.onDeterminingFilename.addListener((item, suggest) => {
  suggest();
  const name = fileName(item.filename);
  if (name) serial(async () => {
    const names = await session("names", {});
    names[item.id] = name;
    // (Only the last few: a name is wanted for moments.)
    const keep = Object.keys(names).map(Number).sort((a, b) => b - a).slice(0, 20);
    await setSession("names", Object.fromEntries(keep.map(k => [k, names[k]])));
  });
});

chrome.downloads.onChanged.addListener(delta => {
  if (!delta.state) return;
  serial(() => finished(delta));
});

async function finished(delta) {
  const watching = await session("watching", {});
  const w = watching[delta.id];
  if (!w) return;
  if (delta.state.current === "interrupted") {
    delete watching[delta.id];
    await setSession("watching", watching);
    return;
  }
  if (delta.state.current !== "complete") return;
  delete watching[delta.id];
  await setSession("watching", watching);
  const [item] = await chrome.downloads.search({ id: delta.id });
  if (!item || !item.filename) return;
  if (!SC.opens(item.filename)) {
    // Automatic sends skip what isn't a model (G-code, pictures); a deliberate one says why.
    if (w.reason !== "auto") tellTab(w.tabId, { kind: "failed", title: fileName(item.filename), message: `ShapeCraft can't open .${SC.kindOf(item.filename) || "?"} files` });
    return;
  }
  const names = await session("names", {});
  // (Sending waits on the app: it runs beside the queue, not in it.)
  send(item.filename, w.page, w.tabId, names[item.id] || "");
}

function fileName(path) {
  return String(path).split(/[\\/]/).pop();
}

async function send(path, page, tabId, name = "") {
  const s = await settings();
  const l = await link();
  const title = page?.title || fileName(path);
  const entry = { key: `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`, title, site: page?.site || "", file: fileName(path), state: "sending", at: Date.now() };
  await addRecent(entry);
  tellTab(tabId, { kind: "sending", title });
  const app = l ? await findApp() : null;
  if (!app || !app.paired) {
    const message = !app ? "ShapeCraft isn't open. Open it and download again." : "Connect this browser to ShapeCraft first (click ShapeCraft's button in the toolbar).";
    await updateRecent(entry.key, { state: "failed", message });
    tellTab(tabId, { kind: "failed", title, message });
    return;
  }
  const token = (await link()).token;
  try {
    const { status, json } = await call(app.port, "POST", "/v1/send", { path, name, page: page || {}, place: s.place }, token);
    if (status !== 200) throw new Error(json.error || `ShapeCraft answered ${status}`);
    await updateRecent(entry.key, { id: json.id });
    await follow(app.port, token, json.id, entry.key, tabId, title);
  } catch (e) {
    await updateRecent(entry.key, { state: "failed", message: String(e.message || e) });
    tellTab(tabId, { kind: "failed", title, message: String(e.message || e) });
  }
}

// Asks the app what became of a sent file until it's settled (a minute at most).
async function follow(port, token, id, key, tabId, title) {
  for (let i = 0; i < 120; i++) {
    await new Promise(r => setTimeout(r, i < 10 ? 300 : 800));
    // (An extension call keeps the browser from stopping this worker while it waits.)
    await chrome.runtime.getPlatformInfo();
    let st;
    try { st = (await call(port, "GET", `/v1/sent/${id}`, undefined, token)).json; } catch { continue; }
    if (st.state === "done") {
      await updateRecent(key, { state: "done", project: st.project || null, title: st.title || title });
      tellTab(tabId, { kind: "done", title: st.title || title, project: st.project || null });
      flashBadge("✓", "#34c759");
      return;
    }
    if (st.state === "failed") {
      await updateRecent(key, { state: "failed", message: st.message });
      tellTab(tabId, { kind: "failed", title, message: st.message });
      flashBadge("!", "#ff453a");
      return;
    }
    if (st.state === "gone") break;
  }
}

function tellTab(tabId, msg) {
  if (tabId == null) return;
  chrome.tabs.sendMessage(tabId, { sc: "status", ...msg }).catch(() => { /* the tab went away */ });
}

async function flashBadge(text, color) {
  await chrome.action.setBadgeBackgroundColor({ color });
  await chrome.action.setBadgeText({ text });
  setTimeout(() => chrome.action.setBadgeText({ text: "" }), 4000);
}

function addRecent(e) {
  return serial(async () => {
  const { recent = [] } = await chrome.storage.local.get("recent");
  recent.unshift(e);
  await chrome.storage.local.set({ recent: recent.slice(0, RECENT_MAX) });
  });
}

function updateRecent(key, patch) {
  return serial(async () => {
  const { recent = [] } = await chrome.storage.local.get("recent");
  const e = recent.find(r => r.key === key);
  if (e) Object.assign(e, patch);
  await chrome.storage.local.set({ recent });
  });
}

// ——— Pairing (asked for by the popup) ———

async function pair() {
  const app = await findApp();
  if (!app) return { error: "not-running" };
  if (app.paired) return { paired: true };
  const { status, json } = await call(app.port, "POST", "/v1/pair", { browser: browserName() });
  if (status === 409) return { error: "pairing-closed" };
  if (status !== 200) return { error: json.error || `ShapeCraft answered ${status}` };
  await setSession("pairing", { port: app.port, request: json.request, code: json.code, at: Date.now() });
  return { code: json.code };
}

async function pairWait() {
  const p = await session("pairing", null);
  if (!p) return { state: "gone" };
  const { json } = await call(p.port, "POST", "/v1/pair/wait", { request: p.request });
  if (json.state === "allowed" && json.token) {
    await chrome.storage.local.set({ link: { port: p.port, token: json.token } });
    await setSession("pairing", null);
  } else if (json.state !== "waiting") {
    await setSession("pairing", null);
  }
  return { state: json.state };
}

async function unpair() {
  const l = await link();
  if (l) {
    try { await call(l.port, "POST", "/v1/unpair", {}, l.token); } catch { /* the app isn't running: forget it here anyway */ }
  }
  await chrome.storage.local.remove("link");
}

// ——— Messages from the popup and the page script ———

chrome.runtime.onMessage.addListener((msg, sender, reply) => {
  // Only this extension's own pages and scripts.
  if (sender.id !== chrome.runtime.id || typeof msg !== "object" || !msg) return false;
  const tabId = sender.tab?.id;
  const work = (async () => {
    switch (msg.sc) {
      case "page":
        if (tabId != null && msg.page && SC.siteFor(msg.page.url)) await rememberPage(tabId, msg.page);
        return {};
      case "arm":
        // ShapeCraft's button beside a site's Download: the download that follows goes to the app.
        if (tabId == null) return {};
        await setSession("armed", { tabId, page: msg.page || null, at: Date.now() });
        return { ok: true };
      case "status": {
        const app = await findApp();
        const l = await link();
        const pairing = await session("pairing", null);
        return { app: app ? { version: app.hello.version, paired: app.paired, pairing: app.hello.pairing, project: app.hello.project ?? null } : null, linked: !!l, pairing: pairing ? { code: pairing.code } : null, browser: browserName() };
      }
      case "pair": return pair();
      case "pair-wait": return pairWait();
      case "unpair": await unpair(); return {};
      case "settings": return settings();
      case "set-settings": {
        const s = { ...(await settings()), ...pick(msg.settings, ["auto", "place", "anySite"]) };
        await chrome.storage.local.set({ settings: s });
        return s;
      }
      case "recent": return (await chrome.storage.local.get("recent")).recent || [];
      case "page-of-tab": {
        const pages = await session("pages", {});
        return pages[msg.tabId] || null;
      }
      default: return {};
    }
  })();
  work.then(reply, e => reply({ error: String(e.message || e) }));
  return true;
});

function pick(o, keys) {
  const out = {};
  for (const k of keys) if (o && typeof o[k] === "boolean") out[k] = o[k];
  return out;
}

chrome.tabs.onRemoved.addListener(async tabId => {
  const pages = await session("pages", {});
  if (pages[tabId]) {
    delete pages[tabId];
    await setSession("pages", pages);
  }
});

// ——— "Send to ShapeCraft" on a link ———

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.create({ id: "sc-send-link", title: "Send to ShapeCraft", contexts: ["link"] });
});

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  if (info.menuItemId !== "sc-send-link" || !info.linkUrl) return;
  let url;
  try { url = new URL(info.linkUrl); } catch { return; }
  if (url.protocol !== "https:" && url.protocol !== "http:") return;
  const pages = await session("pages", {});
  const page = (tab && pages[tab.id]) || { url: info.pageUrl || "", title: "", site: "" };
  const forced = await session("forced", {});
  forced[info.linkUrl] = { tabId: tab?.id ?? null, page };
  await setSession("forced", forced);
  chrome.downloads.download({ url: info.linkUrl });
});
