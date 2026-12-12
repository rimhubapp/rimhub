---
name: common-conflicts
when: Two or more mods seem to fight, a trace shows several mods, or the player asks about performance mods, Combat Extended, race frameworks or "which mod is causing this".
---
# Common conflict patterns

General patterns only. Do not claim a specific mod is "bad" or "banned"; judge from the
log, `mod_info` and the declared rules.

## Several mods patching the same def
Symptoms: `Patch operation failed` for one of them, a value that is not what either mod says,
or a `Config error in` on a def two mods touch.
- Use `find_def{defName}`: it lists which mods define or patch it.
- Whichever patch or def loads last wins. Operations that `Replace`/`Remove` a node another
  patch expects (`Add` into it) cause failures for whoever runs second.
- Fix options: reorder (`propose_sort` first), choose one of the two mods, or a tiny
  compatibility patch that applies the value the player wants: offer it with `propose_patch`
  (read `xml-patching`); it goes into "RimHub Patches" and can be undone.

## Combat Extended (CE) and its compatibility patches
CE rewrites weapons, armor, ammo and pawn stats. Content mods that add weapons, apparel or
animals need a CE patch or they appear with vanilla stats or throw errors.
- Typical signs: `Config error in` mentioning ammo, `AmmoSet`, `CombatExtended`, missing
  `ammoSet` / `Bulk` / `WornBulk` stats, or CE namespace frames in traces.
- Fix: a compatibility patch mod for that content (often called a "CE patch" or "CE compat")
  placed after both CE and the content mod; or removing the content mod.
- CE is a large framework: it should sit above its dependants, and CE-specific patches below.
- If the player is not using CE, patches that target CE do nothing (they should be guarded).

## Performance and tweak mods
- Performance mods often patch core methods with Harmony (pathfinding, tick, rendering, UI).
  They can conflict with other Harmony patchers of the same methods.
- Signs: exceptions with a performance mod's namespace in a Harmony frame around vanilla
  methods; behavior changes (pawns freezing, missing UI) after enabling.
- Fix: disable one at a time; keep the one that fixes the actual problem. Do not advise piling
  several performance mods that patch the same area.
- Mods that ask to be last: leave them last; do not sort them away.

## Race / humanoid frameworks
Alien-race frameworks add custom pawn rendering, body types, apparel mapping and genes.
- Signs: errors in pawn rendering or apparel graphics, `Cannot find body/head` style texture
  errors, "Could not resolve cross-reference" to race-specific defs.
- Cause: a race mod loaded before its framework, two frameworks active together, or content
  mods assuming a different one.
- Fix: framework above all its race/content mods; one framework unless the mods say otherwise.
- Pawn-rendering conflicts between mods are a common source of repeated exceptions.

## Duplicate content
- Same mod twice (Workshop + local, or old + new fork): duplicate-def errors. Keep one.
- Two mods adding "the same thing" are not duplicates unless they share a `defName`.

## Version mismatches
- Mod built for an older game version (DLL errors, `MissingMethodException`, `TypeLoadException`)
  or a different DLC set. Check `supportedVersions` in `mod_info`, but it is only a hint.

## Recognising them in a trace
1. Take the top mod frame, then the next mod frame below it: two different namespaces in one
   trace means interaction.
2. Search the log for the same def/method name across other errors.
3. Check each named mod with `mod_info`; read its rules in `About.xml` via `read_mod_file`.
4. If still unclear, offer `propose_hunt` rather than guessing.

## Wording
Say "likely" or "probably" when inferring from a trace. Name the evidence line. Offer one fix
at a time; do not blame the mod author.
