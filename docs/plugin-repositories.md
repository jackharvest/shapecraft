# Plugin repositories

Status: design (2026-12-11), not built yet. It replaces the plugin list in every app release (`plugins-index.json` +
`.scplugin` files next to the downloads) with **repositories**: ShapeCraft's own, in
`jackharvest/ShapeCraft-OfficialPlugins`, and any others people host and add by address.

## Why

- App releases carry only the app (see [updates.md](updates.md): one download per platform kind).
- Plugins ship on their own schedule: a fixed plugin doesn't wait for an app release, and an app release doesn't
  rebuild every plugin.
- Anyone can host plugins. ShapeCraft recognizes a repository by its list file, shows each plugin's icon,
  description and permissions, and installs and updates them like its own.

## What a repository ships: source-built `.wasm`, compiled on your device

Today a `.scplugin` holds code precompiled for wasmtime's Pulley interpreter. Loading precompiled code is the one
`unsafe` step in the plugin host (`runtime::load`): wasmtime can check that a file came from the same wasmtime, but not
that it's harmless. That's fine while only ShapeCraft's own CI (or the person, on purpose, from a file) makes them. It
is not fine for files from repositories anyone runs.

So repositories ship the plugin's **WebAssembly component** (`.wasm`), and ShapeCraft compiles it to Pulley bytecode
itself when installing, then caches the result. wasmtime validates a `.wasm` fully before compiling it, so nothing in a
repository's file reaches the `unsafe` step. This also means:

- A build doesn't depend on ShapeCraft's wasmtime version, only on the plugin API (`api = "0.1"`). Repository owners
  rebuild when the API changes, not when ShapeCraft updates.
- The app carries wasmtime's compiler (Cranelift). It produces bytecode for the interpreter, not machine code, so it
  works on iOS too. Measured with wasmtime 51 (stripped, thin LTO): +9.4 MB uncompressed, **+3.3 MB compressed** per
  architecture, so about +3 MB on each download and +6 MB on the universal dmg (two architectures). The compiler
  also builds in the host's machine-code backend, which plugins never use; trimming it is a later saving, not a
  blocker.
- Compiling happens once per install or update and per app update (the cache is keyed by the engine's
  compatibility hash), not on every start.

A repository lists one build per API version it supports. The app takes the build whose `api` matches its own, and
says "not built for this version of ShapeCraft yet" when none does.

## The list file

A repository is an HTTPS address ending in `shapecraft-plugins.json`. Files it names are relative to that address and
must be under the same folder (no other host, no `..`).

```json
{
  "shapecraft-plugin-repository": 1,
  "name": "ShapeCraft Official Plugins",
  "maintainer": "ShapeCraft",
  "homepage": "https://github.com/jackharvest/ShapeCraft-OfficialPlugins",
  "plugins": [
    {
      "id": "generative-render",
      "name": "Generative Render",
      "version": "0.1.0",
      "description": "Turn the view into a rendered picture with an image model.",
      "authors": ["ShapeCraft"],
      "license": "MIT OR Apache-2.0",
      "source": "https://github.com/jackharvest/ShapeCraft-OfficialPlugins/tree/main/generative-render",
      "icon": "generative-render/icon.png",
      "builds": [
        { "api": "0.1", "file": "generative-render/0.1.0/generative-render.scplugin", "size": 812345,
          "sha256": "…64 hex…" }
      ]
    }
  ]
}
```

- `shapecraft-plugin-repository` is the format version. That key is how ShapeCraft recognizes the file; anything
  without it is refused ("this isn't a ShapeCraft plugin repository").
- A build's `.scplugin` holds `plugin.toml`, `plugin.wasm` and the README, and no precompiled code.
- `icon`: PNG, square, at most 256 px and 64 KB. Missing or bad, the plugin gets its manifest's built-in icon.
- Text is shown as plain text (no HTML or markdown), trimmed to set lengths: name 40 characters, description 300.
- The list itself is capped at 1 MB and 500 plugins.

## Installing and updating

1. The app downloads the build, checks its size and SHA-256, and opens it. The `plugin.toml` inside must have the
   same `id` and `version` as the list, or the file is refused.
2. The permissions in that `plugin.toml` (network hosts, local network, capture, sign-in) are shown before anything
   is installed, as now. The user confirms.
3. Updates: each repository is re-read when Plugins opens and once a day. A higher `version` with a build for this API is
   offered as an update; new permissions are shown again before it installs.

## Trust

- **Official** (built in, can't be removed): built from source by that repository's CI.
- **Community, reviewed**: plugins in the official repository from other authors, reviewed per
  [plugin-review.md](plugin-review.md). Badged "Reviewed".
- **Repositories you add**: shown with their name and address, and every plugin from them is badged "Not reviewed by
  ShapeCraft". Adding one says what that means and asks once. Plugins run in the same sandbox either way: they can
  only reach the hosts, folders and features their permissions name.
- HTTPS only. No redirects to another host for the list. Removing a repository leaves its installed plugins
  installed (marked "repository removed") until uninstalled.

## The official repository

`jackharvest/ShapeCraft-OfficialPlugins`:

- One folder per plugin (source, `plugin.toml`, `README.md`, `icon.png`). The generative-render plugin moves there
  from `plugins/official`, and `plugins/community` moves there as well.
- CI builds every plugin's `.wasm` from source with the plugin SDK for each supported API version, then publishes
  `shapecraft-plugins.json` and the files on GitHub Pages
  (`https://jackharvest.github.io/ShapeCraft-OfficialPlugins/shapecraft-plugins.json`).
- A template repository with the same workflow lets anyone publish their own repository in a few clicks.

## Moving over

1. The app gains repositories. The official one is built in, and the release's `plugins-index.json` stays as a
   fallback while it is new.
2. The official repository goes live with Generative Render. Releases stop carrying `plugins-index.json` and the
   `.scplugin` files once every supported app version reads repositories.
3. Preferences ▸ Plugins is redone: Installed (with updates), Browse (icon, name, description, author, repository
   and its badge), and Repositories (the official one plus Add Repository… by address).
