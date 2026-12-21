// ShapeCraft's extension, on model sites' pages: says which model the tab shows (title, maker, license, picture),
// puts ShapeCraft's button beside the site's own Download buttons, and shows how a sent model is getting on.
//
// Everything drawn here lives in shadow roots, so the site's styles can't change it and ours can't change the
// site. Text from the page is only ever set as text (never as HTML).
"use strict";

(() => {
  const site = SC.siteFor(location.href);
  if (!site || window.__shapecraftBridge) return;
  window.__shapecraftBridge = true;

  const isModelPage = () => site.model.test(location.pathname);

  // ——— What the page is ———

  const str = v => (typeof v === "string" ? v : "").replace(/\s+/g, " ").trim();

  function meta(name) {
    const el = document.querySelector(`meta[property="${name}"], meta[name="${name}"]`);
    return str(el?.content);
  }

  function fromLd() {
    const out = { name: "", author: "", license: "", image: "" };
    for (const s of document.querySelectorAll('script[type="application/ld+json"]')) {
      let j;
      try { j = JSON.parse(s.textContent); } catch { continue; }
      for (const o of [].concat(j?.["@graph"] || j)) {
        if (!o || typeof o !== "object") continue;
        out.name ||= str(o.name);
        const a = Array.isArray(o.author) ? o.author[0] : o.author;
        out.author ||= str(typeof a === "string" ? a : a?.name);
        out.license ||= SC.licenseFromUrl(typeof o.license === "string" ? o.license : o.license?.url);
        const img = Array.isArray(o.image) ? o.image[0] : o.image;
        out.image ||= str(typeof img === "string" ? img : img?.url);
      }
    }
    return out;
  }

  function absolute(u) {
    try { const a = new URL(u, location.href); return a.protocol === "https:" ? a.href : ""; } catch { return ""; }
  }

  function pageInfo() {
    const ld = fromLd();
    const tidy = SC.tidyTitle(meta("og:title") || document.title, site.name);
    let author = tidy.author || ld.author;
    if (!author && site.author) {
      // A maker link's own words, without counters and @handles.
      const a = document.querySelector(site.author);
      author = str(a?.getAttribute("title") || a?.textContent).replace(/^\d+\s+/, "").replace(/\s+@\S+$/, "");
    }
    let license = ld.license;
    if (!license) {
      const cc = document.querySelector('a[href*="creativecommons.org/"]');
      license = SC.licenseFromUrl(cc?.href);
    }
    // The model's own address, the same from any of its tabs (Printables' "Files" tab names its model page).
    let url = location.origin + location.pathname;
    try {
      const og = new URL(meta("og:url") || "", location.href);
      if (og.protocol === "https:" && og.hostname === location.hostname && site.model.test(og.pathname)) url = og.origin + og.pathname;
    } catch { /* not given: this page's address */ }
    return {
      url,
      title: (ld.name && ld.name.length <= 120 ? ld.name : tidy.title) || str(document.title),
      author: author.slice(0, 80),
      license,
      thumbnail: absolute(meta("og:image") || ld.image || (site.picture && document.querySelector(site.picture)?.src)),
      site: site.name,
    };
  }

  // A small copy of the page's picture, for sites that refuse it to other programs (GrabCAD): only one of this
  // site's own images, already shown, so nothing is fetched.
  function withPicture(info) {
    try {
      const img = [...document.images].find(i => i.src === info.thumbnail && i.complete && i.naturalWidth > 0);
      if (!img || new URL(img.src).origin !== location.origin) return info;
      const k = Math.min(1, 360 / Math.max(img.naturalWidth, img.naturalHeight));
      const c = document.createElement("canvas");
      c.width = Math.round(img.naturalWidth * k);
      c.height = Math.round(img.naturalHeight * k);
      c.getContext("2d").drawImage(img, 0, 0, c.width, c.height);
      const picture = c.toDataURL("image/jpeg", 0.82);
      return picture.length <= 48 * 1024 ? { ...info, picture } : info;
    } catch {
      return info; // (a picture the page may show but not read)
    }
  }

  function say(msg) {
    try { return chrome.runtime.sendMessage(msg); } catch { return Promise.resolve(); /* the extension was reloaded */ }
  }

  let lastUrl = "";
  function reportPage() {
    if (!isModelPage()) return;
    const info = pageInfo();
    const key = info.url + "|" + info.title;
    if (key === lastUrl) return;
    lastUrl = key;
    say({ sc: "page", page: info });
  }

  // ——— ShapeCraft's button beside the site's Download buttons ———

  const done = new WeakSet();

  const { logoSvg, wordmarkSvg } = SC_ART;

  // The app's icon cell colours (theme/mod.rs: button, button_hover, button_active).
  const BUTTON_CSS = `
    :host { all: initial; display: inline-flex; vertical-align: middle; margin: 0 0 0 8px; }
    button { all: unset; box-sizing: border-box; display: inline-flex; align-items: center; justify-content: center;
      gap: 7px; height: 32px; padding: 0 12px 0 9px; border-radius: 8px; background: #323232; cursor: pointer;
      color: #f2f2f2; white-space: nowrap; transition: background .12s; }
    button.icon { padding: 0; gap: 0; }
    button:hover { background: #464646; }
    button:active { background: #575757; }
    button:focus-visible { outline: 2px solid #4f8cff; outline-offset: 2px; }
    svg { flex: none; display: block; }`;

  // A file's name from its button ("Download 3DBenchy.stl"), when it gives one.
  const fileOf = label => /^download\s+(.+)$/i.exec(String(label || "").trim())?.[1] || "";

  // opts.row: target is that file row's menu, and ours sits in the row; opts.file: the file it sends.
  function addButton(target, pick, opts = {}) {
    const host = document.createElement("span");
    host.className = "shapecraft-bridge-host";
    const root = host.attachShadow({ mode: "closed" });
    const style = document.createElement("style");
    style.textContent = BUTTON_CSS;
    const b = document.createElement("button");
    b.type = "button";
    const file = opts.file || fileOf(target.getAttribute("aria-label"));
    b.title = file ? `Send ${file} to ShapeCraft` : "Send this to ShapeCraft";
    b.setAttribute("aria-label", b.title);
    const box = target.getBoundingClientRect();
    const cs = getComputedStyle(target);
    // The same corners as the site's button, and the same space its row already puts between buttons.
    b.style.borderRadius = cs.borderRadius;
    const prev = target.previousElementSibling?.getBoundingClientRect();
    const gap = prev && prev.width ? Math.round(box.left - prev.right) : NaN;
    if (opts.row) {
      // At the row's right end, centred in it, just left of the site's menu.
      const rb = opts.row.getBoundingClientRect();
      if (getComputedStyle(opts.row).position === "static") opts.row.style.position = "relative";
      for (const [k, v] of [["position", "absolute"], ["top", "50%"], ["transform", "translateY(-50%)"], ["margin", "0"],
        ["right", Math.round(rb.right - box.left + 8) + "px"]]) host.style.setProperty(k, v, "important");
    } else if (gap >= 2 && gap <= 16) host.style.setProperty("margin-left", gap + "px", "important");
    const h = Math.round(box.height);
    if (opts.row) {
      // A file's row: a small icon button, as the site's own row controls are.
      b.classList.add("icon");
      b.style.width = b.style.height = "28px";
      b.style.borderRadius = "6px";
      b.append(logoSvg(22));
    } else if (box.width <= 56 && h <= 48) {
      // An icon button (one file's download): ours is the same size, the icon alone.
      b.classList.add("icon");
      b.style.width = Math.round(box.width) + "px";
      b.style.height = h + "px";
      b.append(logoSvg(Math.round(Math.min(box.width, h) * 0.78)));
    } else {
      if (h >= 26 && h <= 56) b.style.height = h + "px";
      const size = Math.round(Math.min(Math.max(h * 0.5, 16), 22));
      b.append(logoSvg(size), wordmarkSvg(Math.min(Math.max(h * 0.36, 13), 17)));
      // A button that is a block of its own (not in a row): ours goes under it, as wide, instead of breaking the row
      // below.
      const parentDisplay = target.parentElement ? getComputedStyle(target.parentElement).display : "";
      if (!/flex|grid/.test(parentDisplay) && !/^inline|^contents/.test(cs.display)) {
        host.style.setProperty("display", "flex", "important");
        host.style.setProperty("width", Math.round(box.width) + "px", "important");
        // The space the site leaves under its button, above and below ours.
        const below = target.nextElementSibling ? Math.round(target.nextElementSibling.getBoundingClientRect().top - box.bottom) : 0;
        const space = below >= 6 && below <= 24 ? below : 10;
        host.style.setProperty("margin", `${space}px 0 ${space}px`, "important");
        b.style.width = "100%";
      }
    }
    b.addEventListener("click", async e => {
      e.preventDefault();
      e.stopPropagation();
      await say({ sc: "arm", page: withPicture(pageInfo()) });
      // The site's own button does the downloading (with the person's sign-in); the worker takes it from there.
      if (pick) return pick(opts.row ? target : host.previousElementSibling || target);
      // Sites redraw their buttons, so the one beside ours now is the one clicked.
      const now = host.previousElementSibling;
      const live = now && SC.isDownloadLabel(labelOf(now)) ? now : target;
      live.click();
    });
    root.append(style, b);
    if (opts.row) opts.row.append(host);
    else target.insertAdjacentElement("afterend", host);
  }

  // A site whose files are rows, each with a small menu holding its Download: ours in each row of a file ShapeCraft
  // opens, picking that Download.
  function scanRows(rw) {
    for (const row of document.querySelectorAll(rw.row)) {
      const name = row.querySelector(rw.name)?.textContent.trim() || "";
      const menu = row.querySelector(rw.menu);
      if (!name || !menu || done.has(menu)) continue;
      done.add(menu);
      if (!SC.opens(name) || row.querySelector(".shapecraft-bridge-host")) continue;
      addButton(menu, async m => {
        m.querySelector(rw.toggle)?.click();
        for (let i = 0; i < 20; i++) {
          await new Promise(r => setTimeout(r, 50));
          const item = [...document.querySelectorAll(rw.item)].find(a => rw.label.test(a.textContent.trim()) && a.getBoundingClientRect().height > 0);
          if (item) return item.click();
        }
      }, { row, file: name });
    }
  }

  // What a control says: its visible text when that names a download, else its spoken label ("Open download modal"
  // on a button reading "Download all files").
  function labelOf(el) {
    const text = el.textContent.replace(/\s+/g, " ").trim();
    return SC.isDownloadLabel(text) ? text : el.getAttribute("aria-label") || text;
  }

  // A site whose downloads are in a button's menu: ours goes beside that button and opens the menu, then picks the
  // download (if the menu isn't there as expected, it stays open for the person to choose).
  function scanMenu(m) {
    for (const leaf of document.querySelectorAll("span, div, button")) {
      if (leaf.children.length > 0 || !m.anchor.test(leaf.textContent.trim())) continue;
      let group = leaf;
      while (group && !group.querySelector(m.toggle)) group = group.parentElement;
      if (!group || done.has(group) || group === document.body) continue;
      const r = group.getBoundingClientRect();
      if (r.width === 0 || r.height === 0 || r.height > 80) continue;
      done.add(group);
      if (group.parentElement?.querySelector(":scope > .shapecraft-bridge-host")) continue;
      addButton(group, async g => {
        // The button already reads as the download (the last one chosen): it's the one to press.
        const main = [...g.querySelectorAll("span, div, button")].find(e => e.children.length === 0 && m.item.test(e.textContent.trim()));
        if (main) return main.click();
        g.querySelector(m.toggle)?.click();
        for (let i = 0; i < 20; i++) {
          await new Promise(r => setTimeout(r, 50));
          // In the menu that opened, not the button itself.
          const item = [...document.querySelectorAll("div, li, span, button, a")]
            .find(e => !g.contains(e) && e.children.length <= 1 && m.item.test(e.textContent.trim()) && e.getBoundingClientRect().height > 0);
          if (item) return item.click();
        }
      });
    }
  }

  function scan() {
    if (!isModelPage()) return;
    if (site.menu) scanMenu(site.menu);
    if (site.rows) scanRows(site.rows);
    for (const sel of site.buttons) {
      for (const el of document.querySelectorAll(sel)) {
        if (done.has(el) || el.closest(".shapecraft-bridge-host, header, nav, footer")) continue;
        const label = labelOf(el);
        const file = fileOf(el.getAttribute("aria-label"));
        if (!SC.isDownloadLabel(label) || el.querySelector("button, a") || SC.isPrintOnly(label, el) ||
            site.skip?.test(label) || (SC.kindOf(file) && !SC.opens(file))) {
          done.add(el);
          continue;
        }
        // Greyed out (nothing to download): looked at again when it changes.
        if (el.disabled || el.getAttribute("aria-disabled") === "true" || el.matches("[class*=disabled i]")) continue;
        // Not drawn yet (a closed menu): looked at again later.
        const r = el.getBoundingClientRect();
        if (r.width === 0 || r.height === 0 || r.height > 80) continue;
        done.add(el);
        if (!el.nextElementSibling?.classList?.contains("shapecraft-bridge-host")) addButton(el);
      }
    }
  }

  // ——— How a sent model is getting on (from the worker) ———

  const TOAST_CSS = `
    :host { all: initial; position: fixed; right: 20px; bottom: 20px; z-index: 2147483647; }
    .card { display: flex; align-items: center; gap: 12px; min-width: 260px; max-width: 360px; padding: 12px 16px 12px 12px;
      border-radius: 12px; background: #1c1c1e; color: #fff; box-shadow: 0 10px 30px rgba(0,0,0,.35);
      font: 13px/1.35 -apple-system, "Segoe UI", system-ui, sans-serif; opacity: 0; transform: translateY(8px);
      transition: opacity .18s, transform .18s; }
    .card.on { opacity: 1; transform: none; }
    .icon { flex: none; width: 34px; height: 34px; border-radius: 9px; background: #2c2c2e; display: grid; place-items: center; }
    .title { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; max-width: 290px; }
    .line { color: #b8b8bd; font-size: 12px; margin-top: 2px; }
    .ok { color: #34c759; } .bad { color: #ff6961; }
    .spin { width: 16px; height: 16px; border: 2px solid #3d7bff; border-right-color: transparent; border-radius: 50%;
      animation: s .8s linear infinite; } @keyframes s { to { transform: rotate(360deg); } }
    @media (prefers-reduced-motion: reduce) { .card { transition: none; } .spin { animation: none; } }`;

  let toastHost, toastRoot, toastTimer;

  function toast(kind, title, line) {
    if (!toastHost) {
      toastHost = document.createElement("div");
      toastHost.className = "shapecraft-bridge-toast";
      toastRoot = toastHost.attachShadow({ mode: "closed" });
      document.documentElement.append(toastHost);
    }
    const style = document.createElement("style");
    style.textContent = TOAST_CSS;
    const card = document.createElement("div");
    card.className = "card";
    card.setAttribute("role", "status");
    const icon = document.createElement("div");
    icon.className = "icon";
    if (kind === "sending") {
      const s = document.createElement("div");
      s.className = "spin";
      icon.append(s);
    } else {
      icon.append(logoSvg(22, "#2c2c2e"));
    }
    const text = document.createElement("div");
    const t = document.createElement("div");
    t.className = "title";
    t.textContent = title;
    const l = document.createElement("div");
    l.className = "line" + (kind === "done" ? " ok" : kind === "failed" ? " bad" : "");
    l.textContent = line;
    text.append(t, l);
    card.append(icon, text);
    toastRoot.replaceChildren(style, card);
    requestAnimationFrame(() => card.classList.add("on"));
    clearTimeout(toastTimer);
    if (kind !== "sending") toastTimer = setTimeout(() => card.classList.remove("on"), kind === "failed" ? 8000 : 5000);
  }

  chrome.runtime.onMessage.addListener((msg, sender) => {
    if (sender.id !== chrome.runtime.id || msg?.sc !== "status") return;
    const title = String(msg.title || "Model");
    if (msg.kind === "sending") toast("sending", title, "Sending to ShapeCraft…");
    else if (msg.kind === "done") toast("done", title, msg.project ? `✓ In “${msg.project}”` : "✓ In your Shape Warehouse library");
    else if (msg.kind === "failed") toast("failed", title, String(msg.message || "Couldn't send it"));
  });

  // ——— Keeping up with the page (these sites change pages without loading new ones) ———

  let queued = false;
  const later = () => {
    if (queued) return;
    queued = true;
    setTimeout(() => { queued = false; reportPage(); scan(); }, 400);
  };
  new MutationObserver(later).observe(document.documentElement, { childList: true, subtree: true });
  setInterval(() => { if (location.origin + location.pathname !== lastUrl.split("|")[0]) later(); }, 1000);
  later();
})();
