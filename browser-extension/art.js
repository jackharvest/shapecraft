// ShapeCraft's look, drawn as SVG (no picture files, no HTML strings): the app's Shape Warehouse icon and the
// wordmark, from brand.js. Shared by the page script and the popup.
"use strict";

globalThis.SC_ART = (() => {
  const NS = "http://www.w3.org/2000/svg";
  const el = (name, attrs) => {
    const e = document.createElementNS(NS, name);
    for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
    return e;
  };
  const pts = list => list.map(([x, y]) => x + "," + y).join(" ");
  let gradients = 0;

  return {
    // As the app draws it (icons.rs): grey walls and door, the box in the doorway in the light ink, its edges cut
    // in the colour behind it.
    logoSvg(size, behind) {
      const w = SC_BRAND.warehouse;
      const svg = el("svg", { viewBox: "0 0 24 24", width: size, height: size, "aria-hidden": "true" });
      for (const l of w.lines) svg.append(el("polyline", { points: pts(l), fill: "none", stroke: w.grey, "stroke-width": w.thin }));
      svg.append(el("polygon", { points: pts(w.box), fill: w.ink }));
      for (const l of w.cuts) svg.append(el("polyline", { points: pts(l), fill: "none", stroke: behind || w.cell, "stroke-width": w.cut }));
      return svg;
    },

    // "ShapeCraft" as on the website and in the ads: Inter Bold, tight, "Shape" in the text colour, "Craft" in the
    // blue gradient. em: the font size in pixels.
    wordmarkSvg(em) {
      const m = SC_BRAND.wordmark;
      const [x, y, w, h] = m.box;
      const svg = el("svg", { viewBox: [x, y, w, h].join(" "), width: (w / m.upm * em).toFixed(2),
        height: (h / m.upm * em).toFixed(2), role: "img", "aria-label": "ShapeCraft" });
      const id = "sc-grad-" + ++gradients;
      const grad = el("linearGradient", { id, x1: "0", x2: "1", y1: "0", y2: "0" });
      SC_BRAND.gradient.forEach((c, i) => grad.append(el("stop", { offset: ["0", "0.6", "1"][i], "stop-color": c })));
      const defs = el("defs", {});
      defs.append(grad);
      svg.append(defs, el("path", { d: m.shape, fill: "currentColor" }), el("path", { d: m.craft, fill: `url(#${id})` }));
      return svg;
    },
  };
})();
