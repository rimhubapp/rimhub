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

The Mods filter is its terms (`is:new`, `author:ann`: anything `filter::is_term` reads as more
than plain text) held as pills in `App::filter_pills`, and the plain text in the box after them;
`Mods` gets the two joined (`filter::compose`). Typing a term and a space lifts it into a pill
(`filter::lift`, view state like the rest of typing); taking one out is `filter_remove`, and
Backspace in the empty box takes the last. The Inactive panel's All / New tabs show whenever an
inactive mod is new (`seen.txt`, as RimStack keeps it): New is the `is:new` pill (`new_show`),
with Activate all (`new_activate`, one undo step) and Mark as seen (`new_seen`; Play does it too).

## Modules

| File | Holds | Depends on |
|---|---|---|
| `src/main.rs` | `AppSpec`, the named `SCENES`, `setup`/`poll` wiring | everything |
| `src/brand.rs` | The app's name, folder and credit. Renaming RimHub changes only this file. | — |
| `src/app.rs` | `App` (all state), `Action`, `apply`. Save runs off-thread, landed by `poll`. | model, layout, game, sorting |
| `src/model.rs` | `Mods`: both lists by `uid`, rows, filter, undo/redo snapshots, change count, problems | `rimstack-core` types only |
| `src/layout.rs` | `Panel`, `Screen` (the tabs, each panel's home tab, each tab's default), `Preset`, the `Workspace` JSON (every tab's `DockLayout`), the coalescing background layout writer | `rune-kit` dock types |
| `src/game.rs` | `Game`: the installed library, the `ModsConfig.xml` path, the expected order, `Saving` | `rimstack-core` |
| `src/sorting.rs` | Sort preview: `ordering::sorted_by_category` and `sort_reasons`, turned into moves; your rules and the community's go in as `Extra`; made-up mods are sorted against a stand-in library keyed by `model::rule_key` | `rimstack-core` |
| `src/community.rs` | `CommunityData`: RimSort's community rules, the works-on list, Use This Instead's replacements and the Workshop names, fetched only on `community_fetch` (a thread, landed in `poll`) through a `Source` (`Web`, `Fake`, `Unavailable`); per-database on/off (`Prefs::databases_off`); pushes the works-on list and names into `Mods`; `replaced`/`replacement` for Issues and Details, `replacement_ignore`/`replacement_open` | app, model, `rimstack-core` community |
| `src/yours.rs` | `Yours`: your own load rules (`userrules::UserRules`), add/remove/pick actions, broken rules as Issues (`your_order`) and `user_rule_fix`, RimSort `userRules.json` import, the click that completes a pick, a newest-wins writer thread | app, model, `rimstack-core` userrules |
| `src/notes.rs` | `Notes`: your notes and tags on mods (`kept::notes`, by package ID, so copies share one), `note_set`/`note_edit`/`note_cancel`, tags pushed into `Mods` for the filter, a newest-wins writer thread; two made-up notes | app, model, `rimstack-core` notes |
| `src/hidden.rs` | `SetAside`: textures set aside (`mods::hidden`: renamed with `.rimstack-hidden`, DDS twin too), RimHub's record plus RimStack's read-only one, `hide_file`/`unhide_file`/`unhide_all` run on a thread and landed in `poll`; made-up mods in memory | app, `rimstack-core` hidden |
| `src/copies.rs` | Mods installed more than once (same `rule_key`) and lookalikes by name, cached per `Mods::total`; which copy the game uses (the one in the load order); `copy_use`; palette entries for notes, set-aside files and copies | app, model |
| `src/ui/marks.rs` | Row marks (note, copies, set aside), the note and copies line under Details' badges, the note editor, Files tab's Set aside / Copies / Look alike sections | app, notes, hidden, copies |
| `src/ui/community.rs` | Settings' Community data section and the Details Load order tab's "Your rules" block | app, community, yours |
| `src/lists.rs` | `Lists`: kept load orders (`kept::lists` JSON), the list actions, share-format text; one background reader and one ordered writer | app, model, `rimstack-core` |
| `src/palette.rs` | Command palette: `commands` (entries built from `Action`s that make sense now), `matches` (fuzzy, plus "go to mod"), the palette actions | app, layout, model |
| `src/workbench.rs` | Customize mode, inspector views (`Details`, `Issues`, `Sort`), issue stepping, Play, navigation style, Logs jump-back | app, model, layout, play |
| `src/hunt.rs` | Mod hunt: core's `Bisect` beside the load order it began with (by `uid`); `hunt_start`/`hunt_answer`/`hunt_cancel`/`hunt_drop_found`, each round put on the load order only (the game gets it on Save); `Keeper`: the hunt kept in `<data>/RimHub/bisect.json` (RimStack's format plus rounds and the save copied) and picked up at start, the newest save copied to `<data>/RimHub/save-before-search` first, both on one thread landed in `poll`; `hunt_open_backups` | app, model, lists, `rimstack-core` bisect, saves |
| `src/play.rs` | Game launch entry point (`launch(app)`): Steam (`steam://run` with the launch arguments) or the game's own program, per Settings | app |
| `src/before_play.rs` | "Before you play": what's in the way (`InTheWay`), Play / Save and play / Sort first / Show the problems, the launch settings, and the offer after the game empties its list (`Live::reset`) | app, play, live, lists |
| `src/language.rs` | `LANGUAGES` (RimStack's nine catalogs from `crates/app/assets/languages`, with RimHub's own wordings from `languages/` laid over them through `translate::table`), the language installed for the frame, `tr`/`upper` and the `tr!`/`tr_n!`/`tr_count!` macros (core's `Sentence`, so places fill and plurals count the language's way) | `rimstack-core` translate, sentence |
| `src/agent.rs` | Start-up flags (`--installed`, `--layout`, `--actions`, `--fresh`) and `--describe` | app, layout |
| `src/ui/mod.rs` | Window root: view composition, dock, `on_key`, `kit()`, `reveal`, `open_pending` | app, chrome, panels |
| `src/ui/play.rs` | The "Before you play" popup, the game-reset strip, the banner for a load order changed outside RimHub, the status bar's "Running" mark and Settings' Play section | app, before_play |
| `src/ui/chrome.rs` | Top bar (brand, list selector, tabs, search, gear, Play), left rail, customize bar, status bar | app, layout, menus |
| `src/ui/panels.rs` | Panel frame, customize grip bar, panel headers (Inactive, Load order, Inspector), Swipe, Overview | app, model, rows |
| `src/ui/rows.rs` | Virtualized Inactive rows (single line) and Active load-order table (columns, advisory banner, previews) | app, model, images |
| `src/mod_menu.rs` | The mod menu's and the tag headings' entries (`mod_entries`, `tag_entries`: built from state, read by tests without a window), the actions behind the new ones (`mod_open_page`, `mod_copy`, `mod_workshop_page`, `mod_git_page` read off-thread and landed in `poll`, `mod_git_update` through Downloads, `tag_fold`, `shortcuts_open`, `mod_column_move`), the menus a key or an action asks for | app, model, notes, downloads, info |
| `src/ui/shortcuts.rs` | The Keyboard page (F1, `?`): RimStack's groups of keys as a modal | app |
| `src/ui/inspector.rs` | Polymorphic right-hand inspector views: Sort preview and Issues list | app, sorting, model |
| `src/ui/hunt.rs` | The inspector's Mod hunt view (round, progress, Save / Play / answer steps, suspects, the result) and the load order header's `Hunt · round n` chip | app, hunt |
| `src/ui/menus.rs` | Dropdown triggers & root-layer overlays: List selector, Active overflow (`⋯`), Inactive categories | app, model, layout |
| `src/ui/lists.rs` | The Lists panel's body | app, lists |
| `src/ui/palette.rs` | The palette's modal overlay (rune-kit `Dialog`), its keys and rows | app, palette |
| `src/ui/details.rs` | The Details view: hero preview / fallback glyph, badges, actions, and `About` / `Load order` / `Files` tabs | app, info, images |
| `src/images.rs` | `Images`: previews decoded at the size shown on worker threads, an LRU bounded by count and bytes | `image`, `rune::Pixels` |
| `src/info.rs` | `Info` (what Details shows beyond the row), made-up facts, `OpenFolder`/`OpenWorkshop` queuing | app, `rimstack-core` |
| `src/downloads.rs` | `Downloads`: the paste, the queue, the `Downloader` trait, the downloads actions, landing jobs in `poll` | app, model |
| `src/downloads/` | `parse` (core's link readers), `real` (core's SteamCMD, Steam subscribe, Git), `fake` (made-up, no network), `store` (`downloads.json`), `wiring` (which downloader a run gets, `--describe`, the scene) | `rimstack-core` |
| `src/mod_updates.rs` | Mods changed since the game last started (`at-launch.json`, `Player.log`), their change notes, the `changed_*` actions | app, model, `rimstack-core` changes |
| `src/mod_updates/remote.rs` | Updates waiting upstream: Steam asked about installed Workshop mods, SteamCMD copies and watched items, Git about each checkout in the Mods folder (`Ask`: `Web`, a fake in tests), on a thread landed in `poll`; by themselves only with `Prefs::mod_checks`, every `mod_check_minutes`; kept in `<data>/RimHub/updates.json` (RimStack's `LastCheck`); updates queued through Downloads (`Entry::update`); the `mod_update*` actions | app, downloads, `rimstack-core` kept::updates, sources::downloads, git |
| `src/ui/downloads.rs` | The Downloads panel: Mod updates card, paste box, what it understood, the virtualized queue; Settings' Mod updates section | app, downloads, mod_updates |
| `src/logs.rs` | The Logs panel's state: a log read, split into line offsets and its errors grouped and blamed (core's `mods::blame`: a mod's code in the trace, else its package ID in the first line), off-thread; the errors counted by mod (`View::Mods`) and narrowed to one (`only`); the filter (searched off-thread, newest edit wins) and the selection. A made-up log for scenes and tests. | `rimstack-core` logs |
| `src/ui/logs.rs` | The Logs panel's body: the header (launch, time, version and build, every count named), error groups (title, rest of the line, ×N) or errors by mod (`logs-view`), the narrowed-to bar, the virtualized log (blocks of fixed-height lines), the line strip, the selected problem's pane (Show in log, Copy report, its mods with Go to mod, Logged, the stack trace with Wrap long lines), `reveal` from `poll` | app, logs |
| `src/launches.rs` | The Logs screen's launches: `Pick` (last, previous, recorded n), `History` (the game's two logs' times and different-error counts, RimHub's recorded launches newest first, "started outside"), `Store` (`<data>/RimHub/launches.json`, RimStack's format, and kept copies of the game's logs in `<data>/RimHub/logs`), all read, noted and kept on the log-reading thread; Play records a launch on its own thread. Made-up launches for made-up mods. | `rimstack-core` launches, logs |
| `src/ui/launches.rs` | The launches column (each with a red/green/quiet pill: errors, Clean, Not read) and what was recorded of a launch whose log wasn't kept | app, launches |
| `src/saves.rs` | `Saves`: the game's saves read off-thread (`rimworld::saves` headers, RimSaves folders, facts and pictures), each compared with the load order (`Compared::of`, cached by `Mods::revision`), made-up saves for made-up mods, the saves actions | app, lists, `rimstack-core` saves |
| `src/ui/saves.rs` | The Saves screen: the virtualized list of saves, the selected save against the load order, its keys | app, saves |
| `src/find.rs` | Find in files: the options, core's `mods::find` search run on a thread (streamed batches, Stop), made-up files for made-up mods, the results grouped by mod and file (RimStack's `Results`, keyed by `uid`), the preview read, the `find_*` actions; recent searches (`kept::searches` in `<data>/RimHub/searches.json`, RimStack's read until RimHub has its own) and `find_recent`; `find_show_mods` hands the mods with matches to the Mods filter's `in:search` (`Mods::set_searched`) | app, model, `rimstack-core` find, searches |
| `src/ui/find.rs` | The Find in files screen: query bar, where/match/types/leave-out side with the mods with matches, virtualized results in blocks, the file preview strip, its keys | app, find |
| `src/first_run.rs` | The first run's steps (Found, Community data, Sorting, Appearance, Start): the game looked for on a thread with the player's chosen folders (`Prefs::folders`), made-up folders for made-up runs, `setup_done`, and Start putting a newly found game in place | app, game, prefs, `rimstack-core` paths |
| `src/ui/first_run.rs` | The first run's window: brand and step marks, the step's blocks, Back / Skip to Start / Next / Start | app, first_run, settings |
| `src/tour.rs` | The intro tour: nine steps, each pointing at an anchor key; `Tour` state (step, anchors' drawn rects), `Tour*` actions, `Prefs::tour_seen`; starts after the first run's Start in a window and from Settings / Ctrl+K | app, prefs, first_run |
| `src/ui/tour.rs` | The tour's dimmed overlay with a cut-out, the callout (dots, Back / Next / Done, Skip tour, Esc and arrows), and `mark`, which makes an anchor element report its rect while the tour is on it | app, tour |
| `src/workshop.rs` | The Workshop browser: core's browse sources (`Fixture` made up, `Cache` over the downloaded Workshop database, `Steam` with a key), searches, related lists, details and pictures on threads landed in `poll`, the database download, the hand-off to the Downloads queue (`Downloads::queue_workshop`), the `workshop_*` actions | app, downloads, `rimstack-core` browse |
| `src/workshop/` | `facets` (RimStack's sidebar filters and sorts), `shown` (cards and the opened item), `key` (the Steam Web API key in the system's credential store, `Watch` for refusals), tests | `rimstack-core`, `keyring-core` |
| `src/ui/workshop.rs` | The Workshop screen: search bar, filters at the side (behind a button when narrow), result cards, the details column, the sort menu's items | app, workshop |
| `src/gallery.rs` | The picture viewer: a Workshop item's pictures (preview, screenshots, description pictures) or an installed mod's (`Preview.png`, its `About` folder's other pictures listed on a thread, a Workshop mod's Workshop pictures asked on `gallery_workshop`); only the picture stepped to is fetched, on a thread landed in `poll`, kept in `<data>/RimHub/previews` under core's cap; big pictures decoded by an `Images` of its own (6 pictures, 48 MB); painted pictures for made-up mods and items; the `gallery_*` actions | app, workshop, images, `rimstack-core` previews, markup |
| `src/ui/gallery.rs` | The viewer's overlay: title, "n of m", arrows, the picture, thumbnails to jump to; Left/Right/Home/End/Escape, the wheel and a swipe | app, gallery |
| `src/textures.rs` | The Textures screen's state: one job at a time on a thread (read every mod's textures: `textures::summarize` per mod and `conflicts::files_with_hidden` per active mod, paired by name; convert/remove, `ddsaudit`, `spare`, keep a pair's texture through core's `hidden`), landed in `poll`, Stop; confirmation (`Ask`) before removing all, setting aside or deleting spare files; made-up rows, pairs and pictures for made-up mods; `TextureView` (zoom, pan, the slider's divider, shared by every look) and its framed pictures, drawn on the UI thread from at most 512-px previews and kept by what they were drawn from | app, `rimstack-core` textures, conflicts, hidden, spare, ddsaudit, texdiff |
| `src/ui/textures.rs` | The Textures screen: Conflicts (pairs and their textures, both versions side by side, in one picture with a draggable divider, or their difference, each zoomed by the wheel and panned by dragging; use either) and DDS files (RimStack's table, its actions, the picked mod and found files beside it), the confirm bar, its keys | app, textures, images |
| `src/ui/icons.rs` | SVG glyphs rune-kit doesn't ship | — |
| `src/theme.rs` | `Theme` (built-ins and the player's `theme.json`), the kit built from it, `install`/`kit()`/`hue()` | `rune-kit` palette |
| `src/prefs.rs` | `Settings`: theme, navigation style (`Tabs`/`Rail`), ignored advisory version, text/interface size, motion; `settings.json` writer; `theme.json` watcher | theme |
| `src/ui/lucide.rs` | Lucide glyphs, generated by `tools/icons.py` (ISC notice inside) | — |
| `src/ui/settings.rs` | The Settings panel's centered column | app, prefs, theme |
| `src/ui/empty.rs` | The shared empty state: glyph, line, hint | — |
| `src/ui_tests.rs` | Headless window tests: real pointer drags through `rune::Runtime` | all |
| `src/design_tests.rs` | Headless audit tests: toolbar fit at 1280/1440, row density, customize gating, contrast, input-replay fixes | all |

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
  waker, so saves run in place there; that's deliberate, so tests stay synchronous. Logs work the
  same way: a log is read and grouped on a thread, and each filter edit searches on a thread whose
  result `poll` lands only if it's still for the text in the box.
- **Nothing on a frame grows with the log.** The log is one string plus line offsets; rows are
  cut at `LISTED_CHARS` before shaping and never measured ahead. Rune keeps a key per virtual row
  and walks them all when the rows change, so the log's virtual rows are blocks of 32 lines,
  keyed by `(revision, block)`. A line inside one is keyed `log-<line>`, and a jump reveals it as
  `block/log-<line>`, which Rune lands even before the block is built.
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
- **Update checks ask the network only when the player does.** Check for updates, or the checks
  by themselves turned on in Settings (off at first), run on a thread landed in `App::poll`,
  whichever screen shows; `mod_updates::remote::window_effects` wakes the window when one is due.
  Updating is always a press: a checkout is pulled fast-forward only (`git::update`), a SteamCMD
  copy downloaded again and swapped in (`redownload::put_in_local`, recorded in
  `steamcmd-copies.json`), Steam asked to download its own, all as Downloads queue rows. Made-up
  mods get made-up answers; an installed game headless gets none.
- **Headless means hands off.** `--snap`, `--tree`, `--script`, `--describe` and the rest neither
  read nor write the user's saved layout.
- **Community data and your rules live beside the lists.** `communityRules.json`,
  `worksOn-<game>.xml`, `replacements.json.gz`, `workshopNames.tsv` and `rules.json` (RimStack's names and formats) in `<data>/RimHub`; RimSort's replacements list and `dbs/userRules.json` in `<data>/RimSort` are read, never written. Until
  RimHub has its own copy, RimStack's in `<data>/RimStack` is read, never written. Nothing is
  downloaded until the player asks; made-up mods get made-up data and headless runs on an
  installed game get none, so tests and `--snap` never touch the network.
- **Notes and set-aside files live beside the lists.** `notes.json` and `hidden.json` (RimStack's
  names and formats) in `<data>/RimHub`. Notes read RimStack's file until RimHub has its own; the
  set-aside record always reads RimStack's too, so its textures can be put back, and never writes
  it. Renaming a mod's file happens only in a real window on the installed game, off the UI
  thread; headless runs refuse, made-up mods keep it in memory.
- **Set aside mod settings** is the one move out of the game's `Config` folder besides saving
  (`settings_screen`): core's `maintenance::set_mod_settings_aside` into a dated folder in
  RimHub's data folder, journalled, refused while the game runs. Its take-back moves the files
  home only when all are unchanged and none has been written again.
- **Lists: RimHub writes only its own folder.** Lists are `kept::lists` files in
  `<data>/RimHub/lists` (`<data>` = `%LOCALAPPDATA%`, `~/.local/share` or
  `~/Library/Application Support`). RimStack's `<data>/RimStack/lists` is read and shown with a
  badge, never renamed or deleted; saving under its name makes RimHub's own copy, which wins.
  Loading a list is one undo step (`Mods::replace_active`) and reaches the game only on Save.
  "Add to load order" appends the list's mods that aren't active in one undo step, keeping the
  current order in place; missing mods are offered for queueing on Downloads (`ListQueueMissing`)
  and join the load order when their download lands. List files are read into a list named after
  the file (core's `mods::list_file::read`: `ModsConfig.xml`, RimSort lists, `.rml`, saves,
  RimStack JSON and text), and the load order can be saved as `ModsConfig.xml`, both off the UI
  thread. A Workshop collection becomes a list whose not-yet-installed items are stored as
  `steam:<workshop id>` entries (JSON `{"name","ids"}` stays the same format; old list files are
  unchanged) and become package IDs once installed.
  Only a real window with an installed game reads or writes lists; headless and made-up runs keep
  them in memory, and tests point `Lists::at` at a temp dir.
- **The palette is built from `Action`s.** Each entry carries the `Action` it runs (or a `uid` to
  go to), recomputed from state each frame, so it can't offer what the app would refuse.
  `palette_run { query, at }` runs entry `at` of what `query` finds, exactly as typing does.
- **Tabs swap layouts.** `App::layout` is the showing tab's layout; `App::show` stashes it in
  `App::stashed` and brings the other back, so panel and dock code never needs to know about tabs.
  The tray lists the showing tab's own closed panels (`Panel::home`).
- **Colours come from the theme in use.** `ui::view` calls `theme::install` first each run; it
  rebuilds the kit only when the theme or text size changed. `ui::kit()` and `panels::hue()` read
  it, so panel code never names a colour. Category hues are one hue wheel drawn at a lightness per
  theme (`Theme::hue_tone`); a test checks every built-in keeps them at 3:1 or better.
- **Settings are the player's, not the layout's.** `Settings::load` runs only for a real window
  (never headless or `--fresh`), and writes go through one coalescing thread like the layout's.
  `theme.json` is polled off the UI thread and landed in `App`'s `poll`.
- **Icons are generated.** `python tools/icons.py` rewrites `src/ui/lucide.rs` from RimStack's
  Lucide SVGs and redraws `assets/rimhub.{svg,ico}` and `rimhub-256.png` from numbers, byte for
  byte the same each run. `build.rs` puts the .ico in the Windows program; `main` gives the PNG to
  the window.
- **Textures change mod files only when asked, and every change can be undone or was confirmed.**
  Reading and every change run as one job on a thread (headless: in place). Keeping an earlier
  mod's texture renames the later one's to `.rimstack-hidden`, recorded in
  `<data>/RimHub/hidden.json`, and keeping the later one renames it back. Converted DDS files are
  listed in `<data>/RimHub/textures.json` before they're put in place, and only those still as
  written are removed. Setting aside renames a bad DDS to `.dds.rimstack-bad`. Deleting spare DDS
  files (from 1.7, Workshop mods, which Steam restores) and removing all converted ones wait for
  `textures_confirm`. RimStack's manifest and record are read until RimHub has its own; never
  written. Made-up mods get made-up textures and touch nothing.
- **Launches are RimHub's own.** Play records each launch that started in
  `<data>/RimHub/launches.json`; reading a game log notes the newest launch's different errors
  and copies the game's two logs into `<data>/RimHub/logs` (the newest 10), all off the UI
  thread. Only an installed game in a real window has a `Store`; headless runs and tests write
  nothing. A recorded launch opens only a log inside that folder. Every count of errors the
  player sees (the tab's badge, the Errors tab, the launches) is of different errors; the header
  also says how many times they were logged.
- **Saves are read, never written.** Showing the Saves screen reads the installed game's
  `Saves` folder on a thread (`App::poll` lands it; headless in place); made-up mods get made-up
  saves and nothing is read. The comparison with the load order isn't read: it's worked out from
  the headers whenever the load order changes. "Use this save's mods" is one undo step
  (`Mods::replace_active`) and reaches the game only on Save, as loading a list does.
- **Opening an installed library.** A normal player window reads preferences and shows a
  themed loading view while a worker detects folders and reads the game. The window wakes
  on completion, restores the saved workspace and starts the usual background services.
  Headless runs, explicit layouts, fresh sessions and startup actions still load synchronously.
  The worker reads every mod's About, but takes what its other files hold from the last start
  (`kept_mods.rs`) when its stamp is the same; `live` then reads everything behind the window
  and takes whatever differs. The watcher's rescans do the same with the last reading in
  memory, while it is the library in place; Read again reads everything. Core's own record of
  the mods' code (`library::remember_code`) is off in RimHub: stamping every file of every mod
  costs a Windows rescan about as much as it saves. `tools/bench_startup.py` times a build from
  outside.
  Set `RIMHUB_STARTUP_LOG` to a writable file path to append elapsed milliseconds from
  main through the scan and first view builds. View builds precede display by the GPU.
- **The first run shows once, and only to the player.** It begins in `agent::startup` when the
  player's own window (not headless, `--fresh` or `--layout`) has `setup_done` unset, or with
  `--first-run`; scenes and `first_run_show` ask for it. While it shows it takes the whole window
  and the workbench's keys. Settings are read before the game, so folders chosen there are where
  the game is looked for next time.
- **The Workshop browser asks the network only when the player does.** A search (and its cards'
  pictures), an opened item, the database download and a key check each run on a thread landed
  in `poll`. The database (`workshopIndex`, `workshopNames.tsv`) is RimHub's in `<data>/RimHub`,
  RimStack's read until then; previews are cached in `<data>/RimHub/previews`, trimmed to core's
  cap. The key lives only in the credential store (a `steam_key_kept` flag in `settings.json`
  says to look); it's never in state, `--describe`, logs or an action's `Debug`. Made-up mods get
  made-up items and pictures painted in memory; an installed game headless gets no source.
- **Big pictures wait for the player.** The picture viewer fetches only the picture stepped to
  (Workshop pictures and description pictures over the network, on a thread landed in `poll`),
  into the Workshop browser's previews folder under core's cap; what the details column already
  fetched shows at once. Its big pictures have their own bounded `Images`, so thumbnails stay.
- **Only what a player reads is translated.** The UI passes English to `tr("…")` or `tr!("… {}", x)`
  where it shows text; keys, roles, actions, filter words and saved files stay English. The
  language is a thread-local installed by `ui::view` each frame (`prefs.language`, picked in
  Settings and on the first run's first step; the system's language on first start), so helpers
  and virtual rows need no `App`. A text neither table has shows in English. Virtual lists put
  the language in their `virtual_rows_version` so a switch rebuilds them. RimHub's own wordings
  live in `languages/<name>.json`; `language::tests` checks each keeps its English's `{}` places.
  `App::apply` installs the language too, so action messages are translated when they are
  built. Every catalog covers every literal the UI passes (`reports_literal_translation_coverage`);
  text built without `tr` (the load-order picker, the unsubscribe failure) still shows in English.
  Mod and Workshop content and theme names show as supplied.
- **Settings is a screen, not a tab.** `Panel::Settings` lives on `Screen::Settings`, opened by
  the toolbar's gear; it never shows in the tray, and Ctrl+Tab steps only `Screen::TABS`.
- **Inspectors share the right-hand slot.** `Panel::Details` renders `Details`, `Issues`, `Sort` preview or the Mod hunt in place so the load order never narrows; if `Details` is closed, `Panel::Sort` docks beside the load order transiently and closes when kept or cancelled.
- **The mod menu is drawn in the window.** Rune's pop-up can't carry glyphs, headings or a danger colour, so a right-click, the Menu key, Shift+F10 or `mod_menu` asks Rune for a pop-up only to learn where it goes, and `ui::menus::row_menu` draws `mod_menu::mod_entries` there (`App::mod_menu.open` says which). A tag heading is a `Row::Sub` inside a category run (the load order's order is never changed, only headed); folding it is `tag_fold`. "Ignore the game version mismatch" is a note's `version_ok`, which `Mods` treats as the works-on list does. Nothing in the menu reads a disk on the window's thread, and the entries RimHub can't do safely are left out: Download again with SteamCMD (it replaces a Workshop folder).
- **Layout editing lives in Customize mode.** Panel grips, close/maximize buttons, presets, and the closed-panel tray appear only while `App::is_customizing()` is true; `CustomizeCancel` (or Escape) restores the pre-edit layout.

## Testing layers

1. `model.rs` tests: list behaviour with no UI.
2. `app.rs` & `workbench.rs` tests: actions end to end, including saving to a throwaway `ModsConfig.xml`.
3. `layout.rs` tests: presets and JSON round trips.
4. `ui_tests.rs`: the real view in `rune::Runtime`, driven by pointer events, asserting on state and on laid-out rects by key.
5. `design_tests.rs`: audit invariants (1280/1440 toolbar fit, row density, customize-mode chrome, primary action restraint, theme contrast, input-replay fixes).
6. By eye: `--snap` a scene and look at the PNG. CI runs 1–5. Step 6 is for whoever changes the UI.
