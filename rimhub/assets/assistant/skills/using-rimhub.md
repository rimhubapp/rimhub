---
name: using-rimhub
when: The player asks where something is in RimHub, how to do something in the app (save, undo, lists, layout, search), or needs a screen explained.
---
# Using RimHub

## The screens
Switch with the tabs along the top, or with the palette.
- **Mods** - main panels: **Inactive mods** (installed, not in the order), **Load order** (drag
  a mod to move it, or drop one from Inactive to add it) and **Details** (the selected mod).
  Also **Mod Swipe** (review inactive mods one at a time: left skips, right adds), **Overview**
  (counts and what needs a look) and **Sort preview** (every move sort would make, with its
  reason; nothing changes until kept).
- **Hub** - what changed in your mods, newest first.
- **Downloads** - paste Workshop links, collections or Git links, check them, download.
- **Lists** - named load orders: load one, or share one as text.
- **Logs** - errors grouped, the mod each points at, the whole log.
- **Saves** - which mods each save used, what is missing or different now.
- **Stats** - hours and facts per world; mods no save has used.
- **Find in files** - search text in mods' files.
- **Workshop** - search the Steam Workshop and queue items on Downloads.
- **Textures** - textures two mods both ship; DDS files.
- **Mod config** - mods' saved settings files and an editor for active mods.
- **Timelapse** - colony pictures as you play, and a video.
- **Settings** - theme, text size, motion, about, and the intro tour.

## Layout and Customize
Panels can be moved, closed and docked: drag a panel's title bar onto another panel's edge or
centre, or onto the window's edge. **Customize layout** in the top bar (also in the palette)
offers presets and lets the player rearrange. If a panel seems missing, it may have been
closed; Customize layout or a preset brings it back.

## Ctrl+K palette
Ctrl+K opens the search for commands and mods by name. It can open screens and run actions such
as the intro tour or Setup. If the player cannot find a button, suggest it. It is not the same
as **Find in files**, which searches the text inside mods.

## The intro tour
The tour can be started again from Settings, or from the palette ("Take the tour"). It walks
through the main screens.

## Save versus live state
- Changes in RimHub (order, on/off) are a **draft**. Nothing reaches the game until the player
  presses **Save**.
- Save keeps a backup and a take-back, so it can be undone.
- If the game does not show a change, the likely cause is that Save was not pressed. Remind the
  player.
- Approved proposals change the draft only; the player still presses Save. The exception is an
  XML patch (`propose_patch`): approving it writes one file into the "RimHub Patches" local mod
  right away, and History can take it back.
- Launching is the player's button. You cannot do it.

## Undo
- Moves, activations and approved proposals can be undone. An approved order or activation
  proposal is one undo step.
- After Save, the take-back can restore the previous state.
- If you are not sure undo covers something, say so and point at the screen.

## Lists
Use **Lists** to keep a known-good order under a name before experiments, and to load it back.
Lists can be shared as text that RimStack and RimSort also read. Suggest keeping one before a
hunt or a big change.

## Helping the player find things
Say the screen and the panel ("Logs, then the group of errors"), and offer to show it with the
ui tools. Keep the steps few. If you are unsure of a button's name, describe the goal instead
of inventing a label.
