---
name: load-order
when: The player asks about mod order, "what should load before/after what", sorting, or you suspect an order problem from the log.
---
# Load order

RimWorld loads mods top to bottom. Later mods override earlier ones for the same def; patches
run in order. Wrong order causes unresolved references, failed patches and missing overrides.

## Canonical shape (top to bottom)
1. **Harmony** (`brrainz.harmony`) goes at the very top, above Core. Its About.xml asks to
   load before Core and the game's own sorter places it there.
2. **Core** (`Ludeon.RimWorld`), then the **DLCs** in release order: Royalty, Ideology,
   Biotech, Anomaly, Odyssey. Only the ones the player owns and activated.
3. **Library / framework mods** that others depend on (HugsLib, Vanilla Expanded Framework,
   Humanoid Alien Races, Combat Extended core when used...). They sit above the mods that use
   them; their own `loadAfter`/`loadBefore` usually says so.
4. **Content mods**: factions, items, animals, buildings, ideology memes.
5. **Compatibility / patch mods**: patches that adapt mod A to mod B go after both A and B.
6. **Late mods**: UI tweaks, performance mods, and mods that explicitly ask to be last.
Order inside a group usually matters little unless a mod says so. Do not invent hard rules.

## About.xml order controls
- `<loadAfter>` : this mod must be somewhere below the listed packageIds. Soft: ignored if absent.
- `<loadBefore>` : this mod must be above the listed ones. Soft.
- `<forceLoadAfter>` / `<forceLoadBefore>`: same, but a hard requirement in the game's sorter
  where supported (1.4+); if the mod is missing, nothing happens.
- `<incompatibleWith>`: both mods should not be active together. The player may ignore it, but
  expect errors if they do.
- `<modDependencies>` (with `packageId`, `displayName`, optional `steamWorkshopUrl`): required
  mods. They must be active; the game warns but does not auto-order unless `loadAfter` also says so.
- `<modDependenciesByVersion>`, `<loadAfterByVersion>`, `<incompatibleWithByVersion>`: the same
  idea, keyed by game version (`<v1.5>...</v1.5>`).
packageIds are case-insensitive and should be lowercase; compare accordingly.

## What RimHub already does
RimHub's sort applies these About.xml rules plus the canonical group order. So:
- Prefer **`propose_sort`** to fix general ordering. It is correct, whole-list, and reviewable.
- Use **`propose_order{moves[]}`** only for a specific, justified exception (a single mod that the
  sorter cannot know about, or a trace that proves a pair must flip). Keep moves few.
- Read first: `load_order`, `problems`, `mod_info{id}` (shows its declared rules).
- Never claim you reordered anything: you propose, the player approves, then Save.

## Diagnosing order problems
- Many `Could not resolve cross-reference` for defs from a framework: the framework is below or
  missing. Check `load_order` positions and `mod_info` dependencies.
- A patch that "did nothing" for a mod loaded after the patching mod: put the patch mod below the
  mod it adapts, and check that its `PatchOperationFindMod` / `MayRequire` matches the right packageId.
- Two mods overriding the same def: the lower one wins; decide which one the player prefers.
- Save game warns "mods differ": the active list or order changed since the save; mostly a warning.

## Do not
- Do not tell the player to alphabetise.
- Do not move Core, or put DLC-dependent mods above their DLC.
- Do not rely on `Steam Workshop` subscription order; it has no meaning for load order.
- Do not claim a rule exists for a particular mod unless `mod_info` shows it.
