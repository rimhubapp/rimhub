---
name: reading-player-log
when: The player pastes or asks about log output, errors, red text, a crash, or you need to interpret log_errors / log_lines results.
---
# Reading Player.log

RimWorld writes one text log per session. It is overwritten on the next launch, and the previous
one is kept as `Player-prev.log`.

## Where it lives
- Windows: `%USERPROFILE%\AppData\LocalLow\Ludeon Studios\RimWorld by Ludeon Studios\Player.log`
- macOS: `~/Library/Logs/Ludeon Studios/RimWorld by Ludeon Studios/Player.log`
- Linux: `~/.config/unity3d/Ludeon Studios/RimWorld by Ludeon Studios/Player.log`
- Steam Deck: the native Linux build is the default, so the Linux path above. Only when the
  game runs under Proton is it inside the prefix:
  `.../steamapps/compatdata/294100/pfx/drive_c/users/steamuser/AppData/LocalLow/Ludeon Studios/RimWorld by Ludeon Studios/Player.log`.

Never quote a player's real user name or home path back in a proposal. Use the placeholders above.
Use `log_errors` first (grouped, trimmed) and `log_lines{from,to}` only to zoom into a region.

## Shape of the file
1. Header: Unity version, OS, hardware, GPU.
2. Startup: `Mono path`, then `RimWorld 1.x.xxxx rev...`. The game version is in this line.
3. Mod loading. The base game does not print the active mod list (HugsLib's log viewer adds
   one when present); the truth about what ran is `ModsConfig.xml`, i.e. RimHub's load order.
4. Def loading and patching: `XML error`, `Config error in`, patch failures.
5. Cross-reference resolving, then `Initializing`/`Loading`, then map generation or save load.
6. Play-time exceptions, repeated while the game runs.

## Harmless noise (do not chase)
- Unity/driver lines: shader warnings, `Fallback handler could not load library`, audio device
  messages, `Could not find ... in Steam` style notices.
- Single `Warning` lines about a texture size, a missing optional language file, or "Loaded
  language ... has no ..." for a non-selected language.
- Steam/Workshop metadata chatter, `Skipping unreadable file`, achievements notices.
- One-off warnings that do not repeat and are not followed by an exception.

## Real problems (red)
- `Exception ...` / `Exception in ...` with a stack trace.
- `XML error:`, `Config error in <defName>:`, `Could not resolve cross-reference`.
- `Duplicate def` / `Failed to load` / `Error while loading`.
- Same error repeated every tick or every few seconds: it can freeze or slow the game.
- `NullReferenceException`, `KeyNotFoundException`, `InvalidCastException`, `TypeLoadException`,
  `MissingMethodException`, `ReflectionTypeLoadException` (usually a mod built for another version).
- Red error count in the in-game log window: the first error is usually the cause; later ones
  often cascade.

## Mapping a trace to a mod
A trace line looks like `at Namespace.Class.Method (...) [0x0000]`. Clues, strongest first:
1. A Harmony patch frame: `Namespace.Class.Prefix_X`, `Postfix`, `Transpiler`, `DMD<...>`, or
   `HarmonyLib` / `(wrapper dynamic-method)` near the top. The patch class's namespace is the
   culprit candidate, not the vanilla method it hooks.
2. Namespaces outside `Verse`, `RimWorld`, `UnityEngine`, `System`, `Mono`, `Unity` belong to a mod.
   Use `mod_files` / `find_def` or read the mod's `About.xml` `packageId` (often mirrors the
   namespace, e.g. `author.modname`) to match it.
3. Mod assembly name (`ModName.dll`) in a `Could not load` or `TypeLoadException` message.
4. If every frame is vanilla, the cause is often a def or XML value from a mod, not code. Look at
   the def name in preceding lines.
A Harmony frame in the trace shows a mod interacting, not necessarily the broken one: two mods
patching the same method can both appear. Name the likely mod and say how sure you are.

## Common messages
- `Could not resolve cross-reference to X named Y (wanter=Z)`: def Z (from some mod) references
  def Y that does not exist. Cause: the providing mod is missing, loaded too late, or a DLC is
  inactive. Find the mod owning Z, then use `find_def{defName: Y}`. Fix by activating the missing
  mod/DLC or removing the one that needs it. Properly optional content uses `MayRequire` and
  logs nothing, so every one of these is a real error, though a single one may be minor; a
  flood points to a missing dependency.
- `XML error: ... <tag> ...`: malformed or unexpected XML in a def file; the line includes the
  file path, which names the mod folder.
- `Config error in DefName: ...`: a def loaded but failed validation (bad value, missing field).
  Usually a mod bug or a missing patch for another mod; the message says which field.
- `Duplicate def` / `Found duplicate ... defName`: two mods define the same defName and type;
  later one in load order wins or both error. Often two copies of one mod (Workshop + local).
- `Could not load UnityEngine.Texture2D at ...` / `Could not load texture`: wrong path or case,
  missing file in the mod, or a Linux/macOS case-sensitivity issue. Cosmetic unless widespread.
- `Patch operation ... failed` / `PatchOperation ... did not succeed`: an XPath matched nothing,
  usually because the target mod/def is absent or differs by version. A patch guarded by
  `PatchOperationFindMod` (or `MayRequire` on the operation) skips silently when its target
  is absent, so any failure line comes from an unguarded patch: report it to that mod's author
  or find the missing/mismatched target.

## How to answer
Give: the first real error, the probable mod (with confidence), why, and one next step. Do not
list every line. Offer `propose_hunt` if the culprit is unclear.
