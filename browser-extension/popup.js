// ShapeCraft's extension, toolbar popup: is the app there, is this browser connected, what this tab's model is,
// the few choices, and what was sent lately. All of it is asked of the service worker.
"use strict";

document.getElementById("wordmark").replaceChildren(SC_ART.wordmarkSvg(17));

const $ = id => document.getElementById(id);
const ask = msg => chrome.runtime.sendMessage(msg);

function only(id) {
  for (const s of ["looking", "closed", "connect", "code", "linked"]) $(s).hidden = s !== id;
}

let waiting = null;

async function refresh() {
  const st = await ask({ sc: "status" });
  const app = st.app;
  $("unpair").hidden = !st.linked;
  if (!app) {
    only("closed");
    showExtras(false);
    return;
  }
  if (st.pairing && !app.paired) {
    showCode(st.pairing.code);
    return;
  }
  if (!app.paired) {
    only("connect");
    $("closed-pairing").hidden = app.pairing;
    $("pair").disabled = !app.pairing;
    $("pair").textContent = app.pairing ? `Connect ${st.browser}` : "Connect";
    showExtras(false);
    // ShapeCraft opens pairing when the person asks there: the button wakes up when it does.
    setTimeout(refresh, 1500);
    return;
  }
  only("linked");
  $("version").textContent = "ShapeCraft " + app.version;
  // The app rewrites this extension's folder when it updates; reloading reads the new files from there.
  $("stale").hidden = !app.version || app.version === chrome.runtime.getManifest().version;
  $("where").textContent = app.project
    ? `Models go into “${app.project}”, and your Shape Warehouse library.`
    : "No project is open: models wait in your Shape Warehouse library.";
  showExtras(true);
}

$("update").addEventListener("click", () => chrome.runtime.reload());

function showCode(code) {
  only("code");
  $("digits").textContent = code;
  if (waiting) return;
  waiting = setInterval(async () => {
    const r = await ask({ sc: "pair-wait" });
    if (r.state === "waiting") return;
    clearInterval(waiting);
    waiting = null;
    if (r.state === "denied") $("connect-hint").textContent = "ShapeCraft said no. Click Connect to ask again.";
    refresh();
  }, 800);
}

async function showExtras(on) {
  $("options").hidden = !on;
  if (!on) {
    $("page").hidden = true;
    $("recent-box").hidden = true;
    return;
  }
  const s = await ask({ sc: "settings" });
  $("opt-auto").checked = s.auto;
  $("opt-place").checked = s.place;
  $("opt-any").checked = s.anySite;
  $("opt-any").closest("label").hidden = !s.auto;

  // This tab's model, if it's on a model page.
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  const page = tab ? await ask({ sc: "page-of-tab", tabId: tab.id }) : null;
  if (page && tab.url && tab.url.startsWith(page.url)) {
    $("page").hidden = false;
    $("page-title").textContent = page.title || "This model";
    $("page-line").textContent = [page.site, page.author, page.license].filter(Boolean).join(" · ") +
      "\nClick ShapeCraft beside a Download button, or just download.";
    if (page.thumbnail) $("page-img").src = page.thumbnail;
    else $("page-img").removeAttribute("src");
  } else {
    $("page").hidden = true;
  }
  showRecent(await ask({ sc: "recent" }));
}

function showRecent(list) {
  $("recent-box").hidden = !list.length;
  const ul = $("recent");
  ul.replaceChildren();
  for (const r of list.slice(0, 6)) {
    const li = document.createElement("li");
    const t = document.createElement("span");
    t.className = "t";
    t.textContent = r.title;
    t.title = [r.title, r.site, r.file].filter(Boolean).join(" · ");
    const s = document.createElement("span");
    s.className = "s";
    if (r.state === "done") {
      s.classList.add("ok");
      s.textContent = r.project ? "✓ In project" : "✓ In library";
    } else if (r.state === "failed") {
      s.classList.add("bad");
      s.textContent = "Didn't arrive";
      s.title = r.message || "";
    } else {
      s.textContent = "Sending…";
    }
    li.append(t, s);
    ul.append(li);
  }
}

$("retry").addEventListener("click", () => { only("looking"); refresh(); });
$("pair").addEventListener("click", async () => {
  $("pair").disabled = true;
  const r = await ask({ sc: "pair" });
  if (r.code) showCode(r.code);
  else refresh();
});
$("unpair").addEventListener("click", async () => {
  await ask({ sc: "unpair" });
  refresh();
});
for (const [id, key] of [["opt-auto", "auto"], ["opt-place", "place"], ["opt-any", "anySite"]]) {
  $(id).addEventListener("change", async e => {
    await ask({ sc: "set-settings", settings: { [key]: e.target.checked } });
    if (key === "auto") $("opt-any").closest("label").hidden = !e.target.checked;
  });
}
chrome.storage.onChanged.addListener((changes, area) => {
  if (area === "local" && changes.recent) showRecent(changes.recent.newValue || []);
});

refresh();
