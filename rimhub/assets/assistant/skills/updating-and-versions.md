---
name: updating-and-versions
when: The player asks about game versions (1.5, 1.6), "outdated" mods, whether a mod works on their version, what the "works on" percentages mean, Workshop updates, or whether an error began after an update.
---
# Updating and versions

## Game versions
RimWorld has major versions (1.5, 1.6). Mods are built for them. A mod that targets a version
the player does not run is likely to break, but not always. `state` shows the player's game
version.

## `supportedVersions`
- A mod's About.xml lists `supportedVersions` (for example 1.5 and 1.6). `mod_info` shows it.
- If the player's version is not listed, the game warns that the mod may be outdated.
- **Outdated by the list does not mean broken.** Many content-only mods (XML, textures) work on
  the next version unchanged; the author just did not update the list. Mods with code
  (assemblies) are more likely to break, especially across a major version.
- A mod with a version folder (such as `1.6/`) or a `LoadFolders.xml` is built for several
  versions; see `mod-structure`.

## RimHub's "works on" figures
- RimHub can show what other players report: the share of those who answered that a mod works on
  this game version. It shows a figure once at least 3 players have answered.
- **Green: 70% or more. Amber: 40-69%. Red: below 40%.** These are player reports, not a
  guarantee, and they may lag behind an update. With fewer than 3 answers there is no figure.
- It helps with a mod marked outdated: green is a reason to keep it, red a reason to suspect it
  if errors appear.
- The **Did it work?** panel lets the player say which mods worked in their last game; nothing is
  sent until the player reviews it and presses Send.
- The mod lists' filter can narrow by this figure.

## Workshop updates and local copies
- Steam updates Workshop mods itself. A mod can change under the player between sessions. The
  **Hub** screen lists what changed: version bumps, new requirements and more, newest first.
- A **local copy** (a mod folder placed in the game's Mods folder) is not updated by Steam. It
  stays as it was until the player replaces it; a Workshop twin may be newer.
- If a Workshop mod and a local copy share a packageId, only one can be active; check which.
- You cannot update or download mods. Tell the player to use **Downloads** or Steam.

## Did the error start after an update?
1. Ask what changed: the game, a mod, or the order. The **Hub** screen shows recent changes.
2. Look at the error type. `MissingMethodException`, `TypeLoadException`, "Method not found" or
   "Could not find a type named" after an update suggest a mod and what it relies on no longer
   match (see `debugging-errors`).
3. Check the mod's `supportedVersions` and whether its dependencies updated at the same time.
4. An update can add a requirement: a mod now needs another mod or a DLC. `problems` shows
   missing dependencies.
5. `log_lines` can read the previous log: an error in the new log and not the old one points at
   what changed.
6. To test, the player can restore an older load order from **Lists**, or run a hunt.

## Advice
- After a game version change: update all mods together, give authors of key frameworks time,
  and expect errors from mods that have not updated.
- Do not tell the player to edit `supportedVersions` unless nothing else works; it hides the
  warning, it does not make the mod compatible.
- When unsure whether a mod works, say so and cite the figure or the log, not a guess.
