# DXMod Tauri shell (`doryx-app`)

Wires `doryx-core` / `doryx-vfs` / `doryx-sort` to the UI contract `app/src/api/contract.ts`.
The TypeScript side is `app/src/api/tauri.ts` (switch `app/src/api/index.ts` to it when the UI is ready).

## Runtime files next to `doryx-app.exe`

| File | Where it comes from |
|---|---|
| `usvfs\usvfs_x64.dll`, `usvfs_x86.dll`, `usvfs_proxy_x64.exe`, `usvfs_proxy_x86.exe` | copied by `build.rs` from `vendor\usvfs\0.5.6.1` |
| `doryx-launch.exe` | `build.rs` runs `cargo build -p doryx-launch --release` into `<target>\dxmod-helpers` and copies it |
| `doryx-unrar.exe` | RAR helper (UnRAR licence, kept out of `doryx-app.exe`): `crates\doryx-install\build.rs` runs `cargo build -p doryx-unrar --release` into `<target>\dxmod-helpers` and copies it |
| `dxmod-data\` | created at runtime: `settings.json` (also sort mode and mod locks per profile), `webview\` (the window's WebView2 data: cache, local storage; `WEBVIEW2_USER_DATA_FOLDER` overrides), `logs\`, `cache\icons\` (program icons, safe to delete), `cache\preflight\<hash>.json` (preflight facts by file size + mtime, safe to delete), `loot\skyrimse\` (LOOT masterlist + prelude, downloaded by `updateMasterlist`), `sort-known\<hash>.json` (auto sort: mod and plugin names already seen per instance + profile) (`DXMOD_DATA_DIR` overrides) |
| `<instance>\dxmod\` | per MO2 instance, created on first launch/edit: `root-state\` (Root deploy recovery), `backups\` (profile lists + INIs, newest 20; one per smart sort apply, used by `undoSort`), `sort-rules.json` (user sort rules, written only by `addSortRule` / `removeSortRule`), `sort-undo.json` (undo record of the last sort write, see below), `preflight.json` (preflight mode and ignored issues, written only by `setPreflightMode` / `ignorePreflight`) |

`build.rs` copies into the profile folder of the current build (`<target>\debug` or `<target>\release`),
so `tools\dev.cmd npm run tauri dev` (from `app\`) and `cargo test -p doryx-app` find them without extra steps.
`DXMOD_SKIP_HELPERS=1` skips the nested helper build.

### LOOT masterlist cache

The LOOT masterlist (+ prelude) is cached in `<DXMod data dir>\loot` (`loot\skyrimse\`), never inside an MO2
instance. In dev the data dir is `target\debug\dxmod-data`, so the cache is `target\debug\dxmod-data\loot`
(git-ignored with `/target/`). In a release the data dir sits next to `doryx-app.exe` (or `DXMOD_DATA_DIR`) and must
stay outside any git repository. The masterlist is licensed CC BY-NC-SA 4.0 by the LOOT team: it is downloaded at
runtime by `updateMasterlist` and is never committed or bundled.

## Packaging

- `bash tools/package-release.sh` builds the release folder `dist-release\DXMod\` (`DXMod.exe` = `doryx-app.exe`
  built with `tauri/custom-protocol` and without `qa`, `usvfs\`, `doryx-launch.exe`, `doryx-unrar.exe`, `LICENSE`,
  `THIRD-PARTY.txt`) from a clean folder and checks its contents. A plain `cargo build --release` without
  `tauri/custom-protocol` would load the window from the dev server instead.
- `dxmod-data` must be writable: install per-user (NSIS `currentUser`) or into a portable folder, not `Program Files`.
- `data\starter-pack.json` is embedded at build time; ship a copy as `data\starter-pack.json` next to the exe to
  update it without a rebuild.
- usvfs is GPL-3.0 (MO2 2.5.2 build, hashes in `vendor\usvfs\README.md`); keep the licence notice in the bundle.

## Tests

```
tools\dev.cmd cargo test -p doryx-app --target-dir target-app
tools\dev.cmd cargo test -p doryx-app --target-dir target-app --lib -- --ignored --nocapture real_instance
```

The synthetic instance lives in `<target>\dxmod-tests` and is deleted on success. The ignored tests only read
`D:\TrueAE\TRUEAE_V54_EXT` and check afterwards that the profile files and `ModOrganizer.ini` are unchanged.
`real_instance_folders_and_icons` prints the «Открыть папку» list and the icon timings; with
`DXMOD_ICON_DUMP=<folder>` it also saves the extracted icons there as PNG files.
`real_instance_sort_preview` (in `src\tests\sort.rs`) prints `previewSort("all","fix")` and, when the dev masterlist
`target\debug\dxmod-data\loot` exists (copied into the scratch data folder), `previewSort("plugins","loot")`; it never
applies and checks that the profile files, `ModOrganizer.ini` and `<instance>\dxmod` are unchanged.

## Smart sort (`src\sort.rs`)

- `previewSort` snapshots the session (profile, plugin list, current conflict index or a fresh one, DXMod mod locks,
  user rules) and runs `doryx_sort::mods::preview` and `doryx_sort::plugins::preview` without the session lock, as the
  `sort` task. Engine errors and panics become warnings. `fromIndex` = row in `listMods` / `listPlugins`.
- `applySort` refuses while the game / a tool / MO2 runs or another sort write is busy, checks staleness with
  `order::apply_moves`, makes ONE unthrottled backup, then writes `modlist.txt` and/or the three plugin files through
  the doryx-core writers (`lockedorder.txt` pins re-applied). `"all"` = selected moves of a fresh preview with the
  last scope (default `all`) and ALWAYS the `fix` style, even after a `loot` preview: it never applies a full LOOT
  order the user did not review.
- Every sort write (apply or auto placement) stores the undo record `<instance>\dxmod\sort-undo.json`: backup folder,
  FNV-1a hashes of the four list files before (= the backup copies) and after, which files changed,
  `createdLockedOrder`, time. `canUndoSort` / `undoSort` read it, so undo works after a restart. `undoSort` restores
  only the changed files (removes the ones the sort created) while the lists still hash to what the sort wrote and
  the backup to what was there before, then reloads the session and deletes the record. A record that is damaged,
  belongs to another instance or whose backup folder is gone is deleted when found; a hash-guard refusal keeps it.
- Modes (`sort-status` event, snapshot command `current_sort_status`): `manual` and `auto` report `hints: null`
  (nothing checked). `suggest` recomputes mods + plugins "fix" ~1.5 s after the list opens or changes; from the
  start of the debounce it reports `busy: true, hints: null`, then `hints` (moves found) with `error: null`, or
  `hints: null` + `error` when the check failed, or `hints` + `error` («Плагины не проверены: …», LOOT not run) when
  a part failed. `auto` records the known names the first time (and again whenever the mode is switched to auto),
  then places only new names with `place_new` of both engines, applied like `applySort` (skipped and retried on the
  next change while the game, MO2 or another write is busy) and reported in `lastAuto` (with its `time`).

## Preflight (`src\preflight.rs`, `src\preflight\`)

- `preflightReport` = quick checks (`checks.rs`: MO2 / Root, SKSE loader, plugin masters / order / limits,
  executables, game INI traps, free disk space; ~25 ms on TrueAE) + the issues of the last background scan.
- The scan (`scan.rs`, task `preflight-scan`) starts when the conflict index of the current list is ready (after
  every list or profile change) and reads only files that win in the VFS: SKSE plugin DLLs (PE exports,
  `SKSEPluginVersionData`, class names for Papyrus natives, Address Library), `.pex` natives, SKSE script copies,
  per-mod requirements (doryx-insight), SPID / KID / BOS INIs, `.hkx` / actor `.nif` headers, Pandora
  `ActiveMods.json`, BodySlide projects, Engine Fixes TOML, long paths, `skse64.log`. Facts are cached in
  `dxmod-data\cache\preflight` (TrueAE: cold ~3-18 s depending on the OS file cache, warm ~1 s). The report says
  `scanning` meanwhile; the `preflight` event pushes the full report when it is done.
- Fixes (`fixes.rs`) back up the profile first (reason `preflight`); `changes-files` fixes only rename to
  `.mohidden` or extract missing files from the mod's own archive, and write `preflight-fix.json` into the backup.
- Mode `block` refuses a game launch (not tools) while unignored errors remain: `launch` rejects with
  `PREFLIGHT_BLOCKED`.
- Real build: `tools\dev.cmd cargo test -p doryx-app --release --lib -- --ignored --nocapture real_instance_preflight`
  (read-only; `DXMOD_PREFLIGHT_DUMP=<file>` writes the report as JSON).
