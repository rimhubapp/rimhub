---
name: save-safety
when: The player asks about adding, removing or updating mods in an existing save, a "mod mismatch" warning on load, missing things after a change, or backing up saves.
---
# Save safety

A save stores which mods it was made with and the things those mods created. Changing the list
mid-save has different risks in each direction.

## Adding a mod to an existing save
- Often fine for mods that only add content used later (new items to craft, new furniture).
- Riskier for mods that change the world as it already is: world generation, biomes, factions,
  or rules that expect to run from the start of a game.
- A mod that adds something to existing pawns or the map may need a new game to behave right.
- Put it where `propose_sort` places it, then test.

## Removing a mod from an existing save
This is the dangerous direction. Things the save holds from that mod have nothing to load:
- items, buildings, plants, animals and pawns of that mod can vanish or load as errors;
- hediffs, traits, thoughts and abilities from the mod can be dropped or throw errors on the
  pawns that had them;
- research, quests, scenario parts or world objects tied to the mod may break;
- the game logs errors such as "Could not resolve cross-reference" on loading.
Sometimes it works with only red errors; sometimes pawns or maps are damaged. It cannot be
predicted from outside.

If the player wants to remove a mod: back the save up first, remove one mod at a time, load, and
check. For a framework other mods rely on, the dependent mods have to go too.

## Backups
- Saves are plain files in the game's saves folder. Copying the file is a backup.
- RimHub copies the newest save before a mod hunt, so a hunt can be undone by going back to it.
  Say this when proposing a hunt.
- Do not claim RimHub backs up saves at other times unless a tool result says so.
- Autosaves rotate; copy a good save under a new name before experiments.
- The **Saves** screen lists saves with the mods each used and what is missing or different now.

## "Mod mismatch" on load
When loading, the game compares the save's mod list with the active one and warns about:
- **missing mods** - the save used mods that are not active now;
- **new mods** - active mods the save did not have;
- **different order or version** - the same mods in another order, or at another version.
The player can still load, at their own risk. Advice:
1. Do not load yet. Use **Saves** to see what differs (`state` and `load_order` help).
2. If the difference is unintended (a mod got turned off, an update changed something), fix the
   list first. A list kept in **Lists** from before can restore it.
3. If it is intended, back up first, then load and read the log.

## Updating mods or the game mid-save
- Most mod updates are safe; check the mod's changelog if it has one.
- A mod that renamed defs or changed its data can break old saves. Read its description or notes
  (`read_mod_file`), or look at the **Hub** screen for what changed.
- A game version change (1.5 to 1.6) is a bigger step: mods must support the new version, and
  saves from an older version may load with errors. Back up, update together, and test; see
  `updating-and-versions`.
- If an update broke a save, going back to the saved copy and the older mod version is safest.

## Do not
- Tell the player a removal is safe because the mod "looks small".
- Suggest editing save files by hand.
- Say errors on load mean a corrupt save; they usually mean missing data.
