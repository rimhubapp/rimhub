<h1 align="center">RimHub</h1>

<p align="center">
  RimWorld mod manager for Windows. UI: <a href="https://github.com/anomalyco/rune">Rune</a>.
  Mod reading, sorting and saving: <a href="https://github.com/TheForgotten69/RimStack">RimStack</a>'s <code>rimstack-core</code>.
</p>

<p align="center">
  <a href="https://rimhub.dev">Website</a> ·
  <a href="https://rimhub.dev/docs">Documentation</a> ·
  <a href="https://github.com/rimhubapp/rimhub/releases">Releases</a> ·
  <a href="https://rimhub.dev/privacy">Privacy</a>
</p>

> **Beta.** RimHub reads and writes your real mod list. It keeps backups (see
> [Files it writes](#files-it-writes)). Report problems in
> [Issues](https://github.com/rimhubapp/rimhub/issues).

<p align="center">
  <img src="rimhub/screenshots/workbench.png" alt="Mods screen: inactive mods, load order, Details" width="900">
</p>

Screenshots use made-up mods (`--made-up`).

## Screens

| Group | Screen | What it does |
|---|---|---|
| | **Hub** | Changes to installed mods: Workshop updates, Git commits and releases, About.xml changes, RimWorld news. Read/unread, source and time filters. |
| Library | **Mods** | Inactive list, load order, Details. Activate, reorder, sort, save. |
| | **Workshop** | Workshop search and subscribe. |
| | **Downloads** | Workshop items, collections and Git links, fetched one at a time via SteamCMD, Steam or Git. Unsubscribe queue. |
| | **Lists**, **Modpacks** | Saved load orders with compare and history. Import `ModsConfig.xml`, RimSort, `.rml`, save and text lists, or a Workshop collection. Modpack import/export. |
| Worlds | **Saves** | Saves grouped by colony, newest first. Diff of each save's mods against the current load order; load a save's mod list. Earlier versions of a save. |
| | **Stats** | Play time, colonies and mod use, read from saves. Each colony counts once, by its newest save. |
| | **Timelapse** | Videos from Progress Renderer frames. Capture settings. |
| Tools | **Logs** | `Player.log` errors grouped and counted, launches compared, bisect for the mod causing an error. |
| | **Find in files** | Text or pattern search across mod files. |
| | **Textures** | Texture conflicts between active mods, and textures that replace the game's own (RimWorld 1.7). DDS counts, conversion, cleanup. |
| | **Mod config** | View and edit `Config/Mod_*.xml`. |

`Ctrl+1`…`Ctrl+0` or `Ctrl+Tab` switch screens. Navigation is a left rail or top tabs (Settings).

<p align="center">
  <img src="rimhub/screenshots/hub.png" alt="Hub: mod activity feed and Workshop suggestions" width="49%">
  <img src="rimhub/screenshots/logs.png" alt="Logs: one launch's errors, counts and launch history" width="49%">
  <img src="rimhub/screenshots/saves.png" alt="Saves: a colony's saves and the mods it is missing" width="49%">
  <img src="rimhub/screenshots/stats.png" alt="Stats: play time, colonies, most used and unused mods" width="49%">
</p>

## Load order

- **Sort**: previews each move with its reason; keep or cancel.
- **Save**: writes `ModsConfig.xml`. Refused while the game runs or if the file changed on disk.
- **Issues**: missing dependencies, load-rule conflicts and version advisories. `F8` / `Shift+F8`
  step through them.
- **Undo/Redo**: 100 steps.
- **Tags**: mark and group mods; import tags from RimSort, with undo.
- **Filter**: name, author, package ID, category, or terms (`is:new`, `author:name`).

<p align="center">
  <img src="rimhub/screenshots/sorting.png" alt="Sort preview: five moves, each with its reason" width="900">
</p>

## Layout and themes

Per-screen panel layout. **Customize** (status bar → Layout): drag to split or swap panels,
resize dividers, close panels to a tray. Presets: RimStack, RimPy-style, RimSort-style, Focus,
Mirrored. **Copy setup** / **Paste setup**: layout, navigation and theme as one `RIMHUB-SETUP-1:`
line.

Themes: RimHub Dark, Midnight, RimHub Light, OLED, Daylight, High contrast. Custom theme:
`theme.json` in RimHub's folder; omitted keys come from `base`.

```json
{ "name": "Ember", "base": "midnight", "bg": "#201a16", "fg": "#f1e8dc",
  "accent": "#c8643c", "brand": "#e2bb7c", "high_contrast": false }
```

<p align="center">
  <img src="rimhub/screenshots/customize.png" alt="Customize mode" width="49%">
  <img src="rimhub/screenshots/mirrored.png" alt="Mirrored layout" width="49%">
  <img src="rimhub/screenshots/settings.png" alt="Settings: Appearance" width="49%">
  <img src="rimhub/screenshots/theme-light.png" alt="RimHub Light theme" width="49%">
</p>

## Assistant

Optional. Backends: OpenAI-compatible API (OpenRouter, Ollama, LM Studio, …) or ACP (Claude
Code, Codex, Gemini CLI). Reads load order and logs. Changes are proposals; approved ones apply as
one undo step and are not saved until Save.

Chats are kept on this computer, with keys and personal paths removed.

## Community reports

Optional, off by default. After or during a game, mark mods as worked or didn't work on your
RimWorld version, review the answers, then send them. Mods with enough answers show the share of
players they worked for. What is sent, and how to delete it: [Privacy](https://rimhub.dev/privacy).

## Keys

| | |
|---|---|
| `Ctrl+K` | Command palette: commands and go to mod |
| `Ctrl+F` | Filter the current screen |
| `Ctrl+Shift+F` | Find in files |
| `Ctrl+S` | Save |
| `Ctrl+Z` / `Ctrl+Shift+Z`, `Ctrl+Y` | Undo / redo |
| `Ctrl+1`…`Ctrl+0`, `Ctrl+Tab` | Switch screens |
| `F8` / `Shift+F8` | Next / previous issue |
| `↑` `↓` / `Alt+↑` `Alt+↓` | Move selection / move the selected mod |
| `Enter` | Activate or deactivate the selected mod |
| `Escape` | Close menu, cancel Customize |

## Files it writes

| Path | When | Backup |
|---|---|---|
| `ModsConfig.xml` | Save | `.rimstack-backup` (previous), `.rimstack-original` (first save). Atomic write. |
| `Config/Mod_*.xml` | Mod config edit, modpack import | Previous file in RimHub's backups folder. |
| Mods folder | Downloads, texture changes, removal | Removal goes to the Recycle Bin. Texture renames are recorded and reversible. |
| `%APPDATA%\RimHub\` | Settings, layout, lists, Hub, Stats | — |

Update checks are off by default. The Assistant sends only on Send, unless you turn on its
error review (Settings → Assistant).

## Install

[Releases](https://github.com/rimhubapp/rimhub/releases): Windows x64 installer. It is not code-signed
yet, so Windows SmartScreen may ask you to confirm. The first start after installing reads every
mod; later starts reuse what it read.

From source (Rust stable):

```sh
cd rimhub
cargo run --release                # your installed game
cargo run --release -- --made-up   # 2,300 made-up mods
```

Game not found: set `RIMSTACK_GAME` (game folder) and `RIMSTACK_CONFIG` (folder with `ModsConfig.xml`).

## Development

State changes are named actions; controls have stable keys. Headless driving and rendering
(debug builds, or `--features tooling`):

```sh
cd rimhub
cargo test
./target/debug/rimhub --describe                          # state and every action, as JSON
./target/debug/rimhub --scene sorting --snap out.png      # render a named scene
./target/debug/rimhub --actions '[{"do":"sort"}]' --snap out.png
```

Structure: [ARCHITECTURE.md](rimhub/ARCHITECTURE.md).

| Path | |
|---|---|
| [`rimhub/`](rimhub/) | The app (own Cargo workspace). |
| [`crates/core/`](crates/core/) | `rimstack-core`, from RimStack, used unchanged: mod reading, rules, sorting, saving. |
| [`crates/app/`](crates/app/) | RimStack's original app, kept as reference. |
| [`RIMSTACK.md`](RIMSTACK.md) | RimStack's README. |

## Credits and licence

Fork of [RimStack](https://github.com/TheForgotten69/RimStack) by TheForgotten69. GPL-3.0.
RimWorld is a trademark of Ludeon Studios; RimHub is not affiliated with Ludeon. Icons from
[Lucide](https://lucide.dev) (ISC; notice in `rimhub/src/ui/lucide.rs`).
