<h1 align="center">RimHub</h1>

<p align="center">
  <b>Your RimWorld mods, in one place.</b><br>
  A fast, native mod manager with a workspace you arrange yourself.<br>
  Built on RimStack's engine, drawn on the GPU with <a href="https://github.com/anomalyco/rune">Rune</a>.
</p>

<p align="center">
  <img src="rimhub/screenshots/workbench.png" alt="RimHub's Workbench layout: inactive mods, the load order table, and the Details inspector" width="860">
</p>

> **Early days.** RimHub is under active development. It reads your mods and can save your load
> order (keeping a backup every time), and shares `rimstack-core` with RimStack. See
> [ROADMAP.md](rimhub/ROADMAP.md).

## Arrange it your way

RimHub is split into screens — **Mods**, **Downloads**, **Lists**, and **Logs** (`Ctrl+Tab` or
`Ctrl+1..4` moves between them), shown either as top tabs or as a slim left rail in **Settings**.
Each screen keeps its own layout, so the Mods workbench stays calm, and anything can still be
opened side by side from the command palette (`Ctrl+K`).

To rearrange panels, click **Layout** in the bottom-right status bar (or **Customize layout** in
the palette) to enter **Customize mode**: drag a panel's title bar onto another panel's edge to
split it, onto its centre to swap them, or onto the window's edge to run it along the whole side.
Drag the hairlines to resize, or double-click a title bar to fill the window. Close a panel and it
waits in the customize bar above. Click **Done** to keep your arrangement or press **Escape** to
put it back.

| | |
|---|---|
| **Workbench** | Inactive mods, the load order table, and the right-hand inspector (default). |
| **Focus** | Just the load order and the inspector, for smaller windows or long reorder sessions. |
| **Mirrored** | The inspector on the left, both mod lists side by side on the right. |

<p align="center">
  <img src="rimhub/screenshots/mirrored.png" alt="The Mirrored layout" width="49%">
  <img src="rimhub/screenshots/customize.png" alt="Customize mode with panel grips, presets, and closed-panel tray" width="49%">
</p>

## Themes

The gear in the top bar (or bottom of the left rail) opens **Settings**. Pick a theme and it
applies at once, so clicking through them is the preview:

| | |
|---|---|
| **Midnight** | RimStack's cool slate-navy dark (the default), reserving colour for Play and warnings. |
| **RimHub Dark** | RimHub's warm dark palette. |
| **RimHub Light** | The same warmth on paper. |
| **OLED**, **Daylight** | True black and cool light palettes from RimStack. |
| **High contrast** | White on black, a yellow accent, and stronger edges and secondary text. |

Category colours are redrawn for each theme so they stay readable on it. Settings also lets you
switch between **Top tabs** and **Left rail** navigation, adjust text size, interface size, and
reduced motion, and configure version advisories. Your choices are kept in `settings.json` in
RimHub's folder (`%APPDATA%\RimHub` on Windows, `~/.config/RimHub` elsewhere).

To make your own, save a `theme.json` in that folder. Every key is optional; what you leave out
comes from `base`:

```json
{ "name": "Ember", "base": "midnight", "bg": "#201a16", "fg": "#f1e8dc",
  "accent": "#c8643c", "brand": "#e2bb7c", "high_contrast": false }
```

It joins the list as its own card, and RimHub reads it again whenever you save it.

<p align="center">
  <img src="rimhub/screenshots/settings.png" alt="Settings: themes, text and interface size, navigation, and About" width="49%">
  <img src="rimhub/screenshots/theme-light.png" alt="The Workbench layout in RimHub Light" width="49%">
</p>

### Share your setup

In **Customize**, press **Copy setup** to put a one-line `RIMHUB-SETUP-1:` code on the clipboard:
every tab's layout, the navigation style and the theme. Paste it in Discord, a guide or a forum.
Anyone can press **Paste setup** to try it, and **Undo setup** to go back to their own. The
palette (Ctrl+K) has both too. Codes survive chat apps that wrap long lines.

## Manage your load order

- **Drag mods** between the lists to turn them on or off, or onto a load-order row to put them
  just above it. Double-click or press `Enter` to do the same with the selected mod.
- **Sort** previews every move in the right-hand inspector without narrowing the load order. Keep
  it or cancel it, and undo works either way.

  <img src="rimhub/screenshots/sorting.png" alt="Sort's preview in the inspector: three moves, each with its reason" width="720">

- **Save** writes RimWorld's `ModsConfig.xml` and keeps the previous one beside it. RimHub won't
  save while the game is running, and won't overwrite the file if something else changed it.
- **Revert** lives in the load order's `⋯` menu. **Undo/Redo** go back 100 steps.
- **Issues & advisories**: Mods missing a current game version summary appear as one quiet
  banner above the load order (**Show** / **Ignore for 1.x**); real load-order errors appear in
  the load-order header and open in the inspector's **Issues** view (`F8` / `Shift+F8` steps
  through them).
- **Details** gives each mod **About**, **Load order** (position, requirements, load rules), and
  **Files** tabs.
- **Filter** by name, author, package ID, or category (`Ctrl+F`), or jump straight to any mod or
  command with `Ctrl+K`.

### Keys

| | |
|---|---|
| `Ctrl+K` | Command palette (commands and go-to-mod) |
| `Ctrl+F` | Focus the mod filter |
| `Ctrl+S` | Save |
| `Ctrl+Z` / `Ctrl+Shift+Z` or `Ctrl+Y` | Undo / redo |
| `Ctrl+1` … `Ctrl+4` / `Ctrl+Tab` | Switch screens (Mods, Downloads, Lists, Logs) |
| `F8` / `Shift+F8` | Next / previous issue in the load order |
| `↑` `↓` / `Alt+↑` `Alt+↓` | Move the selection / nudge selected mod earlier or later |
| `Enter` | Add or remove the selected mod (on the Mods screen) |
| `←` `→` | Mod Swipe: skip / add (while Mod Swipe is open) |
| `Escape` | Close menu, cancel customizing, or return inspector to Details |

On macOS, use `Cmd` for `Ctrl`.

## Try it

Download the installer from the [latest release](https://github.com/rimhubapp/rimhub/releases/latest)
(Windows x64). It opens on your installed game. Or build it from source with Rust (stable):

```sh
cd rimhub
cargo run --release                  # your own mods
cargo run --release -- --made-up     # 2,300 made-up mods, to look around safely
```

RimHub finds RimWorld the way RimStack does. If it can't, set `RIMSTACK_GAME` to the game's
folder and `RIMSTACK_CONFIG` to its settings folder (the one holding `ModsConfig.xml`). Your
layout is kept in `%APPDATA%\RimHub\layout.json` (or `~/.config/RimHub/` elsewhere); delete it to
start fresh.

## Safety

RimHub changes exactly one file, `ModsConfig.xml`, and only when you press Save. Before writing,
it keeps the old file as `ModsConfig.xml.rimstack-backup`, plus a `.rimstack-original` copy made
the very first time and never overwritten. The new file is written beside the old one and moved
into place, so a crash can't leave half a file.

## Contributing

RimHub is built to be easy for people *and* coding agents to work on. Everything the app does is a
named action, every control has a stable key, and the whole window can be rendered and checked
without a display.

- [AGENTS.md](rimhub/AGENTS.md): how to work on RimHub (rules, the verify loop, the subagents).
- [ARCHITECTURE.md](rimhub/ARCHITECTURE.md): how it fits together.
- [ROADMAP.md](rimhub/ROADMAP.md): what's next, as self-contained work packages.

```sh
cd rimhub
cargo test                                         # behaviour, layout, and real pointer drags
./target/debug/rimhub --describe                   # the app's state and every action, as JSON
./target/debug/rimhub --snap out.png --scene sorting
```

## This repository

| Path | What it is |
|---|---|
| [`rimhub/`](rimhub/) | **RimHub**: the app, in a Cargo workspace of its own. |
| [`crates/core/`](crates/core/) | The engine RimHub runs on: reading mods and their rules, sorting, saving. It comes from [RimStack](https://github.com/TheForgotten69/RimStack) and is kept in step with it. |
| [`crates/app/`](crates/app/) | RimStack's original app, kept as the reference for screens RimHub hasn't ported yet. It goes once RimHub catches up. |
| [`RIMSTACK.md`](RIMSTACK.md) | RimStack's own README, for the engine's background. |

## Credits and licence

RimHub is a fork of [RimStack](https://github.com/TheForgotten69/RimStack) by TheForgotten69.
Reading mods, their rules, sorting and saving all come from RimStack's engine (`rimstack-core`),
used unchanged. RimHub is licensed under the GPL-3.0, like RimStack. RimWorld is a trademark of
Ludeon Studios; RimHub is not affiliated with Ludeon. Icons are from
[Lucide](https://lucide.dev) (ISC licence; the notice is in `src/ui/lucide.rs`).
