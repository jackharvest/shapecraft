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

## What makes a file fit an app

A `.scplugin` holds precompiled code for wasmtime's Pulley interpreter (no compiler inside the app). It loads only in
an app with the same **runtime**: the same wasmtime version and engine settings, and the same plugin API
(`api = "0.1"`). Two parts tell which runtime a build is for:

- `api`: the plugin API version (`manifest::API`, now 0.1).
- `runtime`: 16 hex digits, a fingerprint of the engine (wasmtime's `Engine::precompile_compatibility_hash`,
  hashed). It changes only when ShapeCraft moves to another wasmtime or changes engine settings, not with every
  release. Preferences ▸ Plugins shows it, and `cargo xtask plugin runtime` prints it.

A repository lists one build per runtime it supports. The app takes the build whose `runtime` and `api` match its own,
and says "not built for this version of ShapeCraft yet" when none does.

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
        { "api": "0.1", "runtime": "3f9c0a41d2b7e856", "file": "generative-render/0.1.0/3f9c0a41d2b7e856.scplugin",
          "size": 812345, "sha256": "…64 hex…" }
      ]
    }
  ]
}
```

- `shapecraft-plugin-repository` is the format version. That key is how ShapeCraft recognizes the file; anything
  without it is refused ("this isn't a ShapeCraft plugin repository").
- `icon`: PNG, square, at most 256 px and 64 KB. Missing or bad, the plugin gets its manifest's built-in icon.
- Text is shown as plain text (no HTML or markdown), trimmed to set lengths: name 40 characters, description 300.
- The list itself is capped at 1 MB and 500 plugins.

## Installing and updating

1. The app downloads the build, checks its size and SHA-256, and opens it. The `plugin.toml` inside must have the
   same `id` and `version` as the list, or the file is refused.
2. The permissions in that `plugin.toml` (network hosts, local network, capture, sign-in) are shown before anything
   is installed, as now. The user confirms.
3. Updates: each repository is re-read when Plugins opens and once a day. A higher `version` for this runtime is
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
- CI builds every plugin for each runtime the current app releases use. It uses the plugin SDK and
  `cargo xtask plugin build` from the ShapeCraft tag that defines the runtime. It then publishes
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
