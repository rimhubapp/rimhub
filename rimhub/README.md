<h1 align="center">RimHub</h1>

<p align="center">
  <b>Your RimWorld mods, in one place.</b><br>
  A fast, native mod manager with a workspace you arrange yourself.<br>
  Built on RimStack's engine, drawn on the GPU with <a href="https://github.com/anomalyco/rune">Rune</a>.
</p>

<p align="center">
  <img src="screenshots/classic.png" alt="RimHub's Classic layout: inactive mods, the load order, details and an overview" width="860">
</p>

> **Early days.** RimHub is under active development. It reads your mods and can save your load
> order (keeping a backup every time), but most of RimStack's other screens haven't moved over
> yet. See [ROADMAP.md](ROADMAP.md).

## Arrange it your way

RimHub is split into tabs along the top: **Mods**, **Downloads** and **Lists** (Ctrl+Tab moves
between them). Each tab has its own panels and remembers its own layout, so the mods screen stays
calm, and anything can still be opened side by side from the command palette (Ctrl+K).

Every part of RimHub is a panel you can move. Drag a panel's title bar onto another panel's
edge to split it, onto its centre to swap them, or onto the window's edge to run it along the
whole side. Drag the gaps to resize. Double-click a title bar to give that panel the whole window.

Close a panel and it waits in the tray at the top: click it to bring it back, or drag it straight
to where you want it. Your layout is remembered between launches.

Prefer things to stay put? Pick a layout and press **Lock**:

| | |
|---|---|
| **Classic** | Inactive mods, the load order, details and an overview, left to right. |
| **Mirrored** | Details on the left, the inactive list in the middle, the load order on the right. |
| **Review** | Mod Swipe and details beside the load order, for going through what's installed. |
| **Focus** | Just the load order and the selected mod. |

<p align="center">
  <img src="screenshots/mirrored.png" alt="The Mirrored layout, locked" width="49%">
  <img src="screenshots/rearranged.png" alt="A rearranged workspace with Mod Swipe open" width="49%">
</p>

## Themes

The gear at the right of the toolbar opens **Settings**. Pick a theme and it applies at once, so
clicking through them is the preview:

| | |
|---|---|
| **RimHub Dark** | The warm dark RimHub has always had (the default). |
| **RimHub Light** | The same warmth on paper. |
| **Midnight**, **OLED**, **Daylight** | RimStack's cool blue dark, true black, and cool light. |
| **High contrast** | White on black, a yellow accent, and stronger edges and secondary text. |

Category colours are redrawn for each theme so they stay readable on it. Settings also has text
size, interface size, reduced motion, and About. Your choices are kept in `settings.json` in
RimHub's folder (`%APPDATA%\RimHub` on Windows, `~/.config/RimHub` elsewhere).

To make your own, save a `theme.json` in that folder. Every key is optional; what you leave out
comes from `base`:

```json
{ "name": "Ember", "base": "rimhub-dark", "bg": "#201a16", "fg": "#f1e8dc",
  "accent": "#c8643c", "brand": "#e2bb7c", "high_contrast": false }
```

It joins the list as its own card, and RimHub reads it again whenever you save it.

<p align="center">
  <img src="screenshots/settings.png" alt="Settings: the theme cards, text and interface size, motion, and About" width="49%">
  <img src="screenshots/theme-light.png" alt="The Classic layout in RimHub Light" width="49%">
</p>

## Manage your load order

- **Drag mods** between the lists to turn them on or off, or onto a load-order row to put them
  just above it. Double-click or press Enter to do the same with the selected mod.
- **Sort** shows every move it would make, and why, before anything changes. Keep it or cancel
  it, and undo works either way.

  <img src="screenshots/sorting.png" alt="Sort's preview: three moves, each with its reason" width="720">

- **Save** writes RimWorld's `ModsConfig.xml` and keeps the previous one beside it. RimHub won't
  save while the game is running, and won't overwrite the file if something else changed it.
- **Revert** goes back to the load order as last saved. **Undo/Redo** go back 100 steps.
- **Overview** counts your load order by category and lists what needs a look: mods made for an
  older RimWorld, the game or a DLC loading after content, and duplicates.
- **Mod Swipe** shows your inactive mods one at a time: Left to skip, Right to add.
- **Filter** by name, author or category.

### Keys

| | |
|---|---|
| `Ctrl+S` | Save |
| `Ctrl+Z` / `Ctrl+Shift+Z` or `Ctrl+Y` | Undo / redo |
| `Ctrl+1` … `Ctrl+4` | Classic, Mirrored, Review, Focus |
| `↑` `↓` | Move the selection |
| `Enter` | Add or remove the selected mod |
| `←` `→` | Mod Swipe: skip / add (while it's open) |

On macOS, use `Cmd` for `Ctrl`.

## Try it

RimHub isn't packaged yet. Build it from source with Rust (stable):

```sh
cd rimhub
cargo run --release                  # 2,300 made-up mods, to look around safely
cargo run --release -- --installed   # your own mods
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

- [AGENTS.md](AGENTS.md): how to work on RimHub (rules, the verify loop, the subagents).
- [ARCHITECTURE.md](ARCHITECTURE.md): how it fits together.
- [ROADMAP.md](ROADMAP.md): what's next, as self-contained work packages.

```sh
cargo test                                         # behaviour, layout, and real pointer drags
./target/debug/rimhub --describe                   # the app's state and every action, as JSON
./target/debug/rimhub --snap out.png --scene sorting
```

## Credits and licence

RimHub is a fork of [RimStack](https://github.com/TheForgotten69/RimStack) by TheForgotten69.
Reading mods, their rules, sorting and saving all come from RimStack's engine (`rimstack-core`),
used unchanged. RimHub is licensed under the GPL-3.0, like RimStack. RimWorld is a trademark of
Ludeon Studios; RimHub is not affiliated with Ludeon. Icons are from
[Lucide](https://lucide.dev) (ISC licence; the notice is in `src/ui/lucide.rs`).
