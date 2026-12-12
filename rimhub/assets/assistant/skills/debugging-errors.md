---
name: debugging-errors
when: The player shows or describes red in-game errors, an exception trace, "NullReferenceException", "MissingMethodException", "TypeLoadException", "Could not find a type named", or errors that keep repeating.
---
# Debugging errors in depth

Read `reading-player-log` first for the shape of the log. This skill is about turning a trace
into a suspect and knowing what to ask for. Start with `log_errors`, then `log_lines` around the
first occurrence.

## Anatomy of a trace
```
Exception ticking Pawn_Name: System.NullReferenceException: Object reference not set ...
  at SomeMod.Namespace.SomeClass.Method () [0x00000] in <hash>:0
  at Verse.Pawn.Tick () ...
```
- The first line is the exception type and what the game was doing.
- Frames (`at ...`) go from the failing code outward to the game.
- Read **downward from the top** and take the first frame that is not `System.*`, `Verse.*`,
  `RimWorld.*`, `UnityEngine.*` or `Mono.*`. Its namespace usually names the mod.
- A frame such as `Verse.Pawn.Tick_Patch1`, `DMD<...>` or `(wrapper dynamic-method)` means a
  Harmony patch is running. The mod that owns the patch is often named in a nearby frame. The
  patched game method is the victim, not the cause.

## Common headings
- **Exception ticking X** - something failed during a game tick for one thing (a pawn, a building,
  a map). Look at the first mod frame.
- **Root level exception in OnGUI() / Update()**, or a trace through `UIRoot` / `MapInterface.MapInterfaceOnGUI` - a mod's UI or per-frame
  code failed. These usually repeat every frame, so the log fills quickly. Read the **first**
  one only.
- **NullReferenceException** in a mod's namespace - that mod's code met something missing: a def
  another mod removed, a setting not loaded, a mod it expects that is not there. Check
  dependencies with `mod_info` and the order with `load_order`.
- **MissingMethodException / MissingFieldException / TypeLoadException / MethodAccessException**
  (often "Method not found: ...") - a mod was built against a different version of the game,
  Harmony or another mod than the one running. Typical after a game or mod update. Check which
  versions the mod supports (`updating-and-versions`) and whether the mod it depends on updated.
- **Could not find a type named X** - a def refers to a class that does not exist: the mod that
  defines it is missing, off, or too old. Use `find_def` and check dependencies and order.
- **ReflectionTypeLoadException** - a mod's assembly could not load fully. The lines after it
  ("Could not load type ...") name the missing type; the mod that owns that type is the one
  needing an update, or its framework is missing.
- **Could not resolve cross-reference** - a def refers to another def that is not there; see
  `reading-player-log`.
- **Harmony patch failed** - a mod tried to patch a method that changed. Same family as
  MissingMethodException: a version mismatch.

## Once or every tick?
- **Once at load** - usually a def, XML or patch problem. Often harmless, sometimes the cause of
  missing content.
- **A few times, then no more** - messages sent with ErrorOnce print once only; and after a
  flood RimWorld stops all logging ("Reached max messages limit. Stopping logging to avoid
  spam."), so later errors may be missing entirely. Read the first errors, not the last.
- **Every tick or frame** - a failing Tick or GUI method. It costs performance and can break
  gameplay; worth fixing even if the game seems fine.
- **Only after a specific action** - note the action (open a tab, select a pawn, start a raid).
  That narrows the mod.

## Turning a trace into a suspect
1. Take the first non-game frame; note the namespace or assembly name.
2. Match it to an installed mod with `list_mods` or `find_def`. Namespaces often differ from the
   mod's name, so say "likely" unless a def path or assembly name matches.
3. If two mods appear, the lower frame usually called into the other. Test the mod that **owns
   the failing code** first, then its dependency.
4. Look at the mod's About.xml (`mod_info`): supported versions, dependencies, load-after rules.
5. Check for a recent change: a new mod, an update, a changed order.
6. If you cannot tie it to one mod, say so and suggest `propose_hunt`.

## What to ask the player for
- The first error after a fresh start, not the last one in a long session.
- What they did just before it appeared.
- Whether it appears in a new game with the same mods.
- Their game version and DLCs, if `state` does not show them.
- The whole trace, not one line: only the frames identify the mod.

## Do not
- Blame a mod only because it is in the top line if it is a Harmony shim.
- Say a red error is the cause of a crash without evidence; many red errors are cosmetic.
- Suggest editing C# or DLLs. Fixes you can propose: order, activation, an XML patch, a hunt.
