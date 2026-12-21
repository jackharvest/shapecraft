// The model sites ShapeCraft's extension knows, shared by the page script (content.js) and the service worker
// (background.js). Only data and small pure functions: nothing here touches the page or the network.
//
// Each site: where its model pages are, and where its own Download buttons are (ShapeCraft's button goes beside
// them). Anything a site changes only costs the button there: downloads from the site still go to ShapeCraft,
// because the service worker watches the browser's downloads, not the page.
"use strict";

globalThis.SC = {
  // Files ShapeCraft opens (the app checks again).
  kinds: ["step", "stp", "x_t", "x_b", "sldprt", "iges", "igs", "stl", "obj", "3mf", "glb", "gltf", "zip", "prt",
    "par", "jt", "fbx", "dae", "ply", "3ds"],

  // The app's ports, tried in order (crates/plugin-host/src/bridge.rs PORTS).
  ports: [47719, 47720, 47721, 47722],
  protocol: 1,

  sites: [
    {
      id: "printables", name: "Printables", hosts: ["printables.com"],
      model: /^\/model\/\d+/,
      buttons: ['[data-testid="show-download-files"]', 'a[href*="/files"] button', "button", "a"],
      // The first "@maker" link on the page.
      author: 'a[href^="/@"]',
    },
    {
      id: "thingiverse", name: "Thingiverse", hosts: ["thingiverse.com"],
      model: /^\/thing:\d+/,
      buttons: ["button", "a"],
      // One button per file below, not "all files": a model in many parts would come in as a pile.
      skip: /^download all files$/i,
      author: 'a[href^="/"][class*="ThingCreator"], a[class*="creator"]',
    },
    {
      id: "makerworld", name: "MakerWorld", hosts: ["makerworld.com"],
      model: /^\/(\w\w\/)?models\/\d+/,
      buttons: ["button", "a"],
      // Its downloads are in the menu of its "Open in Bambu Studio" button (which then reads as the last one chosen):
      // ours opens that and picks the model files.
      skip: /^download all$/i,
      menu: { anchor: /^(open in bambu studio|download 3mf|download stl\/cad files)$/i, toggle: ".icon-box", item: /^download stl\/cad files$/i },
      author: 'a[href*="/@"]',
    },
    {
      id: "grabcad", name: "GrabCAD", hosts: ["grabcad.com"],
      model: /^\/library\/[^/]+/,
      buttons: ["button", "a"],
      // One button per file in its Files list (each row's menu has that file's Download), not the zip of everything.
      skip: /^download files$/i,
      // It names no picture for sharing: the first of its gallery.
      picture: "img.image-content",
      rows: { row: "div.row.ng-scope", name: ".label", menu: ".btn-group", toggle: ".dropdown-toggle",
        item: "ul.dropdown-menu li a", label: /^download$/i },
      author: 'a[href^="/"][class*="author"], .author a',
    },
    {
      id: "free3d", name: "Free3D", hosts: ["free3d.com"],
      model: /^\/3d-model\//,
      buttons: ["button", "a"],
      author: 'a[href*="/user/"]',
    },
  ],

  siteFor(url) {
    let host;
    // A file the page made itself ("blob:https://www.thingiverse.com/…") belongs to the page's site.
    try { host = new URL(String(url || "").replace(/^blob:/, "")).hostname.toLowerCase(); } catch { return null; }
    return this.sites.find(s => s.hosts.some(h => host === h || host.endsWith("." + h))) || null;
  },

  // A file's kind ("stl"), lowercase; "" without one. From a name, a path, or an address (whose ?query and #part
  // aren't the name's: a name itself can start with "#", as "#3DBenchy.stl" does).
  kindOf(path) {
    let name = String(path || "");
    if (/^[a-z][a-z0-9+.-]*:\/\//i.test(name)) name = name.split(/[?#]/)[0];
    name = name.split(/[\\/]/).pop();
    const dot = name.lastIndexOf(".");
    return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
  },

  opens(path) {
    return this.kinds.includes(this.kindOf(path));
  },

  // Words on a site's own download controls (not "Downloads" counters or menus).
  isDownloadLabel(text) {
    const t = String(text || "").replace(/\s+/g, " ").trim();
    if (!t || t.length > 40) return false;
    return /^(download|download all( files)?|all (print |model )?files( \(.*\))?|download (stl|3mf|step|obj|files?|model|zip|all)\b.*)$/i.test(t);
  },

  // A download of printer files only (G-code), which ShapeCraft can't open: "All print files", or a file row
  // marked GCODE / BGCODE.
  isPrintOnly(label, el) {
    if (/print files/i.test(String(label || ""))) return true;
    let row = el;
    for (let i = 0; i < 6 && row?.parentElement; i++) {
      row = row.parentElement;
      // A row: as far up as one file's box goes (it stops before the list holding several).
      if (row.querySelectorAll("button, a").length > 6) break;
      if (/\b(b?gcode|g-codes?)\b/i.test(row.textContent || "")) return true;
    }
    return false;
  },

  // A Creative Commons address as people write it ("CC BY-NC-SA 4.0", "CC0").
  licenseFromUrl(href) {
    const m = /creativecommons\.org\/(licenses|publicdomain)\/([a-z-]+)\/([\d.]+)/i.exec(String(href || ""));
    if (!m) return "";
    if (m[1].toLowerCase() === "publicdomain") return m[2].toLowerCase() === "zero" ? "CC0" : "Public domain";
    return "CC " + m[2].toUpperCase() + " " + m[3];
  },

  // A page title without the site's tail ("… | Printables.com", "… - Thingiverse") and its " by Maker".
  tidyTitle(title, siteName) {
    let t = String(title || "").replace(/\s+/g, " ").trim();
    t = t.split(" | ")[0];
    if (siteName) t = t.replace(new RegExp("\\s+[-–—|]\\s+" + siteName + ".*$", "i"), "");
    let author = "";
    const by = t.lastIndexOf(" by ");
    if (by > 0) {
      author = t.slice(by + 4).trim();
      t = t.slice(0, by).trim();
      // Thingiverse repeats it: "Benchy by CreativeTools.se by CreativeTools".
      const again = t.lastIndexOf(" by ");
      if (again > 0 && t.slice(again + 4).trim().toLowerCase().startsWith(author.toLowerCase())) t = t.slice(0, again).trim();
    }
    return { title: t.slice(0, 120), author: author.slice(0, 80) };
  },
};
