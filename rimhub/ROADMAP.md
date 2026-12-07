# Roadmap

Each package below is sized for one person, or one subagent, working in one branch or worktree
without stepping on another. Each one says what's done when it's done. Paths are from the repo
root. "gpui" means the RimStack app in `crates/app`, a reference for behaviour: read it, but don't
copy its structure. Follow [AGENTS.md](AGENTS.md) for the rules and the verify loop.

Status: ✅ done · 🔨 in progress · ⬜ not started

## Done

- ✅ **Dockable workspace**: drag, split, swap, tray, maximize, presets (Classic, Mirrored,
  Review, Focus), lock, layout saved as JSON.
- ✅ **Mods screen**: virtualized lists by category, filter, drag between lists and within the load
  order, details, Mod Swipe, overview with problems, undo/redo.
- ✅ **Save, Revert, Sort with reasons**: save through `modsconfig::write` with backups, refuse
  while the game runs, preview every sort move before keeping it.
- ✅ **Agent surface**: `Action`, `--describe`, `--actions`, scenes, headless UI tests.

## Next

### 1. ✅ Fast Logs viewer
RimStack slows to a crawl on big logs. The goal is to stay smooth on a 200k-line
`Player.log`.
- Core: `crates/core/src/rimworld/logs.rs` (`read`, `levels`, `errors`, `mods_in`, `files`).
- gpui reference: `crates/app/src/ui/logs/`, `crates/app/src/workspace/logs.rs`.
- Add `Panel::Logs`: an error-group list (count, the mod the stack trace points at) beside the
  log. The log is virtualized with `virtual_rows` and fixed-height rows; long lines truncate, and
  are wrapped only in a detail view.
- Read and group off the UI thread (`rune::task` or a thread plus the waker, as Save does). Never
  measure every line's width up front.
- **Done when:** a scene opens a generated 200k-line log, `--snap` shows it, and a test scrolls
  the whole log in debug in under the frame budget Rune prints. Actions: `logs_open`,
  `logs_filter { text }`, `logs_select_group { at }`.
- **Landed:** `Panel::Logs` (`src/logs.rs`, `src/ui/logs.rs`), scenes `logs` and `logs-filtered`,
  actions `logs_open`, `logs_generate`, `logs_filter`, `logs_select_group`, `logs_select_line`.
  The log list's virtual rows are blocks of 32 fixed-height lines, so landing a filter re-keys
  ~6k blocks, not 200k lines: clearing a filter on 200k lines went from a 32 ms frame to 8 ms in
  release, most of it building the rows that come into view. `ui_tests` counts the work a frame
  does on a 200k log against a 20k one rather than timing it.

### 2. ✅ Mod images and rich details
Your current RimStack shows preview images in rows and a large one in Details.
- Core: `crates/core/src/sources/previews.rs`, `crates/core/src/mods/details.rs`,
  `crates/core/src/mods/describe.rs`.
- gpui reference: `crates/app/src/ui/pictures.rs`, `crates/app/src/ui/thumbs.rs`,
  `crates/app/src/ui/mods/details.rs`.
- Decode at the size shown, off the UI thread, in a bounded cache (count *and* bytes). Rune has
  `rune-image`, and `Pixels` for dynamic buffers.
- Details gains a hero image, the description (rune-kit `Markdown` or plain wrapped text),
  supported versions, requirements (clickable to select), Workshop link, Open folder.
- **Done when:** rows show 40-point thumbnails without dropping frames while scrolling 2,000
  mods, and Details matches the gpui screen's content.

### 3. ✅ Lists (profiles)
- Core: `crates/core/src/kept/lists.rs`, `crates/core/src/mods/share.rs`.
- gpui reference: `crates/app/src/workspace/lists.rs`.
- `Panel::Lists`: save the load order under a name, load one (into the editor, undoable, not
  saved until Save), export and import as text.
- **Done when:** actions `list_save { name }`, `list_load { name }` and `list_delete { name }`
  work, are tested, and lists written by RimStack load in RimHub.
- Shipped: `src/lists.rs`, `src/ui/lists.rs`, scene `lists`. Also rename, export/import as text,
  missing mods reported. Lists live in `<data>/RimHub/lists`; RimStack's are read (not written).

### 4. ✅ Command palette
- gpui reference: `crates/app/src/ui/command_list.rs`, `crates/app/src/ui/commands.rs`.
- `Ctrl+K` opens a rune-kit `Combobox` over every `Action` that makes sense right now, plus
  "go to mod" by fuzzy name. Each entry shows its shortcut.
- **Done when:** every toolbar button and panel action is reachable from the palette, and a test
  runs one by typing.
- Shipped: `src/palette.rs`, `src/ui/palette.rs`, scene `palette`, toolbar button
  `palette-open`. Actions `palette_open`, `palette_close`, `palette_run { query, at }`.

### 5. 🔨 Downloads
- Core: `crates/core/src/sources/downloads.rs`, `crates/core/src/sources/` (Steam, SteamCMD,
  Git).
- gpui reference: `crates/app/src/workspace/downloads.rs`, `crates/app/src/workspace/download_list.rs`.
- `Panel::Downloads`: paste Workshop, collection or Git links, see the queue with progress, retry
  or cancel. A finished download appears in Inactive.
- **Done when:** the queue survives a restart and progress shows without blocking the UI.
- Built (`src/downloads.rs`, `src/downloads/`, `src/ui/downloads.rs`, scene `downloads`): one
  paste box for any mix of Workshop items, collections and Git links, with what each one is
  (kind, Steam's title, a collection's size, new / installed / duplicate / queued / not on Steam)
  before anything starts; a queue with queued, resolving, downloading (with progress), installing,
  done and failed-with-reason, retry, cancel and clear finished; finished mods join Inactive; the
  queue is kept in `downloads.json` and waits to be resumed after a restart. Every job runs on a
  thread and lands in `App::poll`. Tests, headless runs and made-up mode use the fake downloader.
- Remaining: run the real downloader (`downloads/real.rs`: SteamCMD, Steam subscribe, Git clone,
  all core's own code) once against a real install, since tests never touch the network; an undo
  for a download (it writes into the game's Mods folder, as RimStack's does).

### 6. ⬜ Sort detects rules from files
RimStack's sort also reads Harmony patches and XML patches inside mods
(`crates/core/src/mods/infer.rs`). The gpui app drives this through a background conflict scan
(`crates/app/src/workspace/load_order/rules.rs`, `Detected`). Port that scan to a background
task, then pass its results as `Sources::from_files` in `src/sorting.rs`.

### 7. ⬜ Live updates
The gpui app watches mods, saves and `ModsConfig.xml` (`crates/core/src/base/watch.rs`). When the
file changes outside RimHub, offer that list without forcing it, as RimStack does.

### 8. ⬜ Packaging and updates
Windows installer, AppImage and dmg, following `packaging/`. A RimHub app icon from
`ui::icons::HUB`.

## Later

Settings screen · translations (`crates/core/src/base/translate.rs`, `crates/app/assets/languages`)
· Saves, Textures, Workshop browser, Find (port from gpui) · light theme · mod news and update
feed (the "hub" part: author updates, changelogs, Workshop announcements, gathered in one
panel).
