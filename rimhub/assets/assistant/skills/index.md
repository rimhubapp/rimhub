---
name: index
when: You want the list of available skills; read this first if unsure which skill applies.
---
# Skills index

Load a skill with `read_skill{name}`. Read only the ones you need.

- `reading-player-log` - where Player.log is, harmless vs real errors, mapping traces to mods, common messages.
- `debugging-errors` - exception traces in depth, error types (null, missing method, type load), once vs every tick, from trace to suspect mod.
- `load-order` - canonical order (Harmony, Core, DLC, frameworks, content, patches) and About.xml order rules; prefer `propose_sort`.
- `xml-patching` - PatchOperation classes, XPath pitfalls, MayRequire, smallest patch, offering one with `propose_patch` (saved in "RimHub Patches", undoable).
- `mod-structure` - About.xml, LoadFolders.xml, version folders, Workshop vs local copies.
- `common-conflicts` - same-def patch fights, Combat Extended, performance mods, race frameworks.
- `performance` - low FPS vs low TPS vs slow loading, usual causes, load-time column, profiling.
- `save-safety` - adding or removing mods mid-save, backups, "mod mismatch" on load, updates mid-save.
- `updating-and-versions` - 1.5/1.6, supportedVersions, outdated vs works-anyway, "works on" figures, Workshop updates.
- `triage` - step-by-step method for "something is broken", including `propose_hunt`.
- `rimhub-tools` - tool classes, the propose-and-approve rule, when to point at a RimHub screen.
- `using-rimhub` - where things are, Customize layout, Ctrl+K, the tour, Save vs live state, undo, lists.
