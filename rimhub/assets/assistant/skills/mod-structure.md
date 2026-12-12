---
name: mod-structure
when: You need to understand a mod's folders, About.xml fields, version folders, LoadFolders.xml, or Workshop vs local copies.
---
# Mod structure

A mod is a folder. RimHub reads these (use `mod_files{id,glob}` and `read_mod_file`).

```
ModFolder/
  About/About.xml          required
  About/Preview.png        Workshop image (optional)
  About/PublishedFileId.txt  Steam item id (Workshop copies; local copies may have one)
  LoadFolders.xml          optional: choose folders per game version
  Defs/                    XML definitions (ThingDef, RecipeDef, ...)
  Patches/                 XML patches on other defs
  Assemblies/              compiled .dll (C# code, often uses Harmony)
  Textures/ Sounds/        content, loaded by relative path
  Languages/<Lang>/        Keyed, DefInjected, Strings translations
  1.5/ 1.6/ ...            version folders with the same layout
  Common/                  shared content, referenced from LoadFolders.xml
```

## About.xml fields
- `<name>`, `<author>`, `<description>`, `<url>` - display only.
- `<packageId>` - unique id, `author.modname`, lowercase, the key for all dependency rules.
- `<supportedVersions><li>1.5</li><li>1.6</li></supportedVersions>` - versions the author tested.
  Unlisted version still loads with a warning; it is not proof of breakage nor of safety.
- `<modDependencies>`, `<modDependenciesByVersion>` - required mods.
- `<loadAfter>`, `<loadBefore>` (with `<loadAfterByVersion>`, `<loadBeforeByVersion>`), `<forceLoadAfter>`, `<forceLoadBefore>`.
- `<incompatibleWith>` and `<incompatibleWithByVersion>`.
- `<descriptionsByVersion>` - per-version notes.

## Version folders and LoadFolders.xml
Without `LoadFolders.xml` the game looks for a folder named after the running version
(e.g. `1.5`), then falls back to the closest older one, and always includes `Common`
if present, then the mod root.
With `LoadFolders.xml`, the author lists exact folders per version:
```xml
<loadFolders>
  <v1.5><li>/</li><li>1.5</li><li IfModActive="ludeon.rimworld.royalty">Royalty</li></v1.5>
</loadFolders>
```
`IfModActive` / `IfModNotActive` gate folders on packageIds. If a mod "has no content in 1.6", check
whether `1.6` or a matching `LoadFolders` entry exists before blaming the player.

## Where things go wrong
- Missing/invalid `packageId` or duplicated `packageId` across two folders: only one is loaded.
- `Assemblies/` built for the wrong game version: `TypeLoadException`, `MissingMethodException`.
- Case-sensitive paths on Linux/macOS: `Textures/Foo.png` vs `textures/foo.png`.
- Patches in the wrong folder (not under a loaded folder): never run.
- Translations: loaded from `Languages/`; harmless if absent.

## Workshop vs local copies
- Workshop mods live in Steam's `workshop/content/294100/<id>/` and are managed by Steam; the
  player cannot edit them durably and Steam can replace them anytime.
- Local mods live in RimWorld's `Mods/` folder next to the game; the player owns them.
- A mod can exist twice (Workshop and local) with the same `packageId`: treat as a duplicate and
  advise keeping one.
- **Never edit Workshop files.** Fixes belong in a separate local patch mod: `propose_patch` puts approved patches in RimHub's own "RimHub Patches" mod (read `xml-patching`).
- Mods unsubscribed in Steam may leave an empty folder; ignore it.
