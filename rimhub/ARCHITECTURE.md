# How RimHub fits together

RimHub is one binary crate in a Cargo workspace of its own (`rimhub/Cargo.toml`). It depends on:

- **`rimstack-core`** (`../crates/core`): reads mods, rules and the game's files, sorts, and writes
  `ModsConfig.xml`. RimHub uses it unchanged. A change there also affects the gpui RimStack app,
  so make it in RimStack's style and run both test suites.
- **`rune` / `rune-kit`**: the UI framework and its components, pinned to one `dev` revision.
  Rune needs `[patch.crates-io]` entries (winit, wgpu-hal, naga, parley, AccessKit). That's why
  RimHub has its own workspace: the patches never reach the gpui build in the root workspace.

## Data flow

```
 input (click, key, drag, --actions JSON, test)
        │
        ▼
   Action ──► App::apply ──► App::run ──► Mods / DockLayout / Game
                                  │                 │
                                  ▼                 ▼
                           App::notice        (refresh rows, revision++)
                                                    │
 Rune re-runs ui::view(&App) ◄──────────────────────┘
```

Every state change is an `Action` (`src/app.rs`). The UI builds an `Action` and calls `act`.
Tests and `--actions` do the same. Nothing else mutates `App`. The only exceptions are pure
view state: clicking to select, typing in the filter, the Lists fields or the palette, picking a
list in the Lists panel, collapsing a category heading, and divider ratios while dragging.

## Modules

| File | Holds | Depends on |
|---|---|---|
| `src/main.rs` | `AppSpec`, the named `SCENES`, `setup`/`poll` wiring | everything |
| `src/brand.rs` | The app's name, folder and credit. Renaming RimHub changes only this file. | — |
| `src/app.rs` | `App` (all state), `Action`, `apply`. Save runs off-thread, landed by `poll`. | model, layout, game, sorting |
| `src/model.rs` | `Mods`: both lists by `uid`, rows, filter, undo/redo snapshots, change count, problems | `rimstack-core` types only |
| `src/layout.rs` | `Panel`, `Screen` (the tabs, each panel's home tab, each tab's default), `Preset`, the `Workspace` JSON (every tab's `DockLayout`), the coalescing background layout writer | `rune-kit` dock types |
| `src/game.rs` | `Game`: the installed library, the `ModsConfig.xml` path, the expected order, `Saving` | `rimstack-core` |
| `src/sorting.rs` | Sort preview: `ordering::sorted_by_category` and `sort_reasons`, turned into moves | `rimstack-core` |
| `src/lists.rs` | `Lists`: kept load orders (`kept::lists` JSON), the list actions, share-format text; one background reader and one ordered writer | app, model, `rimstack-core` |
| `src/palette.rs` | Command palette: `commands` (entries built from `Action`s that make sense now), `matches` (fuzzy, plus "go to mod"), the palette actions | app, layout, model |
| `src/agent.rs` | Start-up flags (`--installed`, `--layout`, `--actions`, `--fresh`) and `--describe` | app, layout |
| `src/ui/mod.rs` | The window: toolbar, tray, dock, status bar, `on_key`, the kit/palette | app, panels |
| `src/ui/panels.rs` | Panel chrome and each panel's body (lists with thumbnails, swipe, overview, sort) | app, model |
| `src/ui/lists.rs` | The Lists panel's body | app, lists |
| `src/ui/palette.rs` | The palette's modal overlay (rune-kit `Dialog`), its keys and rows | app, palette |
| `src/ui/details.rs` | The Details body: hero, badges, actions, requirements, the description's markup blocks | app, info, images |
| `src/images.rs` | `Images`: previews decoded at the size shown on worker threads, an LRU bounded by count and bytes | `image`, `rune::Pixels` |
| `src/info.rs` | `Info` (what Details shows beyond the row), made-up facts, `OpenFolder`/`OpenWorkshop` queuing | app, `rimstack-core` |
| `src/downloads.rs` | `Downloads`: the paste, the queue, the `Downloader` trait, the downloads actions, landing jobs in `poll` | app, model |
| `src/downloads/` | `parse` (core's link readers), `real` (core's SteamCMD, Steam subscribe, Git), `fake` (made-up, no network), `store` (`downloads.json`), `wiring` (which downloader a run gets, `--describe`, the scene) | `rimstack-core` |
| `src/ui/downloads.rs` | The Downloads panel: paste box, what it understood, the virtualized queue | app, downloads |
| `src/ui/icons.rs` | SVG glyphs rune-kit doesn't ship | — |
| `src/ui_tests.rs` | Headless window tests: real pointer drags through `rune::Runtime` | all |

## Rules the code relies on

- **`uid` is identity.** A mod's `uid` is its index in `Mods::all`, stable for the run. Rows,
  selection, drags and undo carry a `u32`, never a name or a clone. Actions from outside use
  names, package IDs or `#uid`, resolved by `App::find`.
- **Rows are derived.** `Mods::refresh` rebuilds both sides' rows after every change and bumps
  `revision`. The virtualized lists key their rebuild on `(revision, selected)`.
- **Undo is a snapshot.** It holds both lists and every mod's category, because Sort can move a
  mod between categories.
- **The UI thread never blocks on the disk.** Saves run on a thread and wake the window, and
  `App::poll` lands them. Layout writes go through one coalescing writer. Headless runs have no
  waker, so saves run in place there; that's deliberate, so tests stay synchronous.
- **Pictures arrive on their own.** `Images::get` returns a `rune::Pixels` handle at once; with a
  window, worker threads decode at the shown size (`THUMB` 80×80 fill, `HERO` fit 960×540) and
  `Pixels::set` wakes the window, so rows never rebuild for a picture. The newest asked decode
  first, and asks scrolled past are dropped. Headless runs call `Images::stay_in_place`, because
  Rune runs `setup` there too and a snapshot must not depend on timing.
- **Opening things is the window's job.** `OpenFolder`/`OpenWorkshop` queue an `Opening` in
  `App::opening`; `ui::open_pending` hands them to Rune's `Tx::open_path`/`open_url`, which
  records them and launches nothing in headless runs and tests.
- **Downloads never block and never fake a real game.** Each look-up or download is one job on
  a thread that wakes the window; `App::poll` lands its messages and starts the next. Headless
  (no waker) jobs run in place, so tests stay synchronous. Made-up mods get the `Fake`
  downloader; an installed game gets the real one in the window and an `Unavailable` one
  headless, so a test or `--snap` never reaches Steam or the network.
- **Headless means hands off.** `--snap`, `--tree`, `--script`, `--describe` and the rest neither
  read nor write the user's saved layout.
- **Lists: RimHub writes only its own folder.** Lists are `kept::lists` files in
  `<data>/RimHub/lists` (`<data>` = `%LOCALAPPDATA%`, `~/.local/share` or
  `~/Library/Application Support`). RimStack's `<data>/RimStack/lists` is read and shown with a
  badge, never renamed or deleted; saving under its name makes RimHub's own copy, which wins.
  Loading a list is one undo step (`Mods::replace_active`) and reaches the game only on Save.
  Only a real window with an installed game reads or writes lists; headless and made-up runs keep
  them in memory, and tests point `Lists::at` at a temp dir.
- **The palette is built from `Action`s.** Each entry carries the `Action` it runs (or a `uid` to
  go to), recomputed from state each frame, so it can't offer what the app would refuse.
  `palette_run { query, at }` runs entry `at` of what `query` finds, exactly as typing does.
- **Tabs swap layouts.** `App::layout` is the showing tab's layout; `App::show` stashes it in
  `App::stashed` and brings the other back, so panel and dock code never needs to know about tabs.
  The tray lists the showing tab's own closed panels (`Panel::home`).
- **Sort's preview is transient.** `Panel::Sort` opens and closes with a sort, never shows in the
  tray, and any edit to the load order drops a sort on show.

## Testing layers

1. `model.rs` tests: list behaviour with no UI.
2. `app.rs` tests: actions end to end, including saving to a throwaway `ModsConfig.xml`.
3. `layout.rs` tests: presets and JSON round trips.
4. `ui_tests.rs`: the real view in `rune::Runtime`, driven by pointer events, asserting on state
   and on laid-out rects by key.
5. By eye: `--snap` a scene and look at the PNG. CI runs 1–4. Step 5 is for whoever changes the
   UI.
