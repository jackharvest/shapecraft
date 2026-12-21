# ShapeCraft's browser extension

Many model sites (Printables, Thingiverse, MakerWorld, GrabCAD, Free3D) have no way for an app to search or
download from them. Shape Warehouse opens them in your browser instead, and ShapeCraft's browser extension brings
what you download there straight into ShapeCraft: into the open project, and into the warehouse's Library with the
model's picture, maker and license.

It works in Chrome, Edge, Brave and other Chromium browsers. The source is in [`browser-extension/`](../browser-extension):
plain JavaScript, no build step, nothing fetched from anywhere.

## Using it

1. In ShapeCraft, open Shape Warehouse, pick the **From Browser** tab (or any browser store's tab) and click
   **Set Up Browser**.
2. Click **Show Extension Folder**. Until the extension is in the browsers' stores, it's added from that folder:
   open `chrome://extensions` (Edge: `edge://extensions`), turn on **Developer mode**, click **Load unpacked** and pick
   the folder. ShapeCraft writes the folder from its own copy of the extension, so the two always match.
3. Click ShapeCraft's button in the browser's toolbar (under the puzzle piece; pin it to keep it in sight) and
   click **Connect**. ShapeCraft shows a card with the same four digits as the browser: click **Allow**.

Then, on a model's page, click **ShapeCraft** beside the site's own Download button (on Thingiverse, MakerWorld and
GrabCAD, the small one beside each model file), or just download as you always do. The model goes into the open
project (picked, with Move ready) or, with no project open, waits in the Library, and Shape Warehouse opens on that
site's tab with it marked New. A small card on the page says when it's there. Right-click any link to a model file ▸ **Send to ShapeCraft**
works on every site.

The toolbar button shows whether ShapeCraft is connected, the model on the current page, what was sent lately, and
three switches: send downloads from the model sites (on), place them in the open project (on), and also send
downloads from every other site (off).

To stop: **Turn Off** in the From Browser tab forgets every connected browser and closes the connection; or
**Disconnect** in the extension.

## What it can and can't do

- It reads model pages on the five sites above (for the model's name, maker, license and picture) and adds its
  button there. It doesn't read any other site.
- It watches the browser's downloads, and hands the ones from those sites (or the ones you send) to ShapeCraft by
  their place on disk. ShapeCraft checks each file (a kind it can open, 4 GB at most) and copies it into the
  Library; it never changes or deletes your download.
- It only talks to ShapeCraft on this computer (`http://127.0.0.1`). Nothing goes anywhere else, and nothing is
  collected. ShapeCraft itself fetches the model's picture from the site.
- The downloading is the site's own, with your own sign-in, so sites that ask you to sign in (GrabCAD, MakerWorld)
  work as they always do.

## How ShapeCraft keeps it safe

ShapeCraft listens only while it's turned on, on `127.0.0.1` port 47719 (or the next free one up to 47722), and:

- answers only requests addressed to `127.0.0.1` or `localhost` (no DNS rebinding);
- refuses anything that says it comes from somewhere other than this extension (`Origin` must be
  `chrome-extension://kcpfgioeghdmhamhpfdlgmmgdiadkbad`, fixed by the `key` in its manifest). Web pages always say
  where they come from, so no page can talk to it, and it answers no page with CORS headers;
- takes JSON only (`Content-Type: application/json`), 64 KB at most, a few connections at a time, with time limits;
- lets a browser pair only for five minutes after you click Set Up Browser (or Connect Another Browser), and only
  once you click Allow on the card showing the code. A pairing gives the extension a random token; ShapeCraft keeps
  only its SHA-256 (`bridge.json` beside the Library), and every other request needs the token.

## The protocol

Version 1, JSON over HTTP, `crates/plugin-host/src/bridge.rs`:

| Request | Body | Answer |
|---|---|---|
| `GET /v1/hello` | | `{"app": "ShapeCraft", "version", "protocol": 1, "paired", "pairing", "project"}` (`project`: the open project's name, only to a paired browser) |
| `POST /v1/pair` | `{"browser": "Chrome"}` | `{"request", "code"}`, or 409 while pairing is closed |
| `POST /v1/pair/wait` | `{"request"}` | `{"state": "waiting" \| "allowed" \| "denied" \| "gone"}`; `allowed` carries the `token`, once |
| `POST /v1/send` | `{"path", "name", "place", "page": {"url", "title", "author", "license", "thumbnail", "site", "picture"}}` | `{"id"}` |
| `GET /v1/sent/{id}` | | `{"state": "waiting" \| "working" \| "done" \| "failed", "project", "title", "message"}` |
| `POST /v1/unpair` | `{}` | `{"ok": true}` |

Everything after pairing carries `Authorization: Bearer <token>`. In a send, `name` is the file's name before the
browser numbered a second copy (used only when it's a plain name of the same kind), and `page.picture` a small
`data:image/jpeg;base64,…` copy of a picture the page already shows (for sites that refuse it to other programs; at
most 48 KB).

## Changing the extension

- `sites.js` lists the sites, where their model pages are and how to read them. A site that changes its page only
  loses ShapeCraft's button there: its downloads still arrive, because the extension watches downloads, not pages.
- Sites with file lists get a small button on each model file's row instead of the "download everything" button
  (`skip` and `rows` in `sites.js`): a model in many parts comes in a part at a time.
- The look comes from `brand.js`, made by `tools/make_brand.py /path/to/Inter-Bold.otf`: the app's Shape Warehouse
  icon (from `crates/ui-egui/src/icons.rs`) and the website's wordmark as outlines. The same script draws the
  toolbar icons. `art.js` turns them into SVG for the page and the popup.
- The app embeds the extension's files (`crates/ui-egui/src/workspace/browser_bridge.rs`): a new file goes in that
  list too, and the extension's `version` follows ShapeCraft's.
- To try a change: `chrome://extensions` ▸ the extension's reload arrow, then reload the model page.
