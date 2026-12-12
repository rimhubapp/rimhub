---
name: xml-patching
when: A fix needs an XML patch, the player asks about a Patches file, or a "Patch operation failed" / XPath error appears.
---
# XML patching

Patches change defs at load time without editing the source files. They live in a mod's
`Patches/` folder as XML with root `<Patch>`.

## Rules for you
- **Never edit another mod's files.** Not in Workshop, not in a local copy. Updates overwrite them
  and it breaks the player's trust.
- Offer a patch with `propose_patch{target_mod, file, xml, title}`. `target_mod` is the installed
  mod it is for (name or package ID); `file` is a short name such as `FixWeapons.xml`. RimHub
  checks it (root `<Patch>`, vanilla classes only, at most 64 KB) and shows the player the XML on
  a card. If the player approves, RimHub saves it as one file in its own local mod **RimHub
  Patches** (made on first use, in the game's `Mods` folder) and offers to turn that mod on.
  Nothing is written until then, and never into the target mod's folder.
- An approved patch can be undone: History takes the file back, restoring an earlier file of the
  same name. The player can also delete the file or the whole mod folder. Say so.
- Do not paste a patch as a code block and tell the player to install it; propose it.
- RimHub Patches loads like any mod: it must sit after the mod it patches. Mention it if the
  patch seems to do nothing (see `load-order`).
- Make the **smallest patch** that fixes the symptom. One def, one field, one operation.
- Read the target def first (`find_def{defName}`, `read_mod_file`). Quote what you will change.
- Guard against absent mods so the patch is a no-op when the target is missing.
- Explain what it does and how to undo it (the player can take the file back in RimHub).

## File skeleton
```xml
<?xml version="1.0" encoding="utf-8"?>
<Patch>
  <Operation Class="PatchOperationReplace">
    <xpath>Defs/ThingDef[defName="Example"]/statBases/MarketValue</xpath>
    <value><MarketValue>50</MarketValue></value>
  </Operation>
</Patch>
```

## Operation classes (vanilla `PatchOperation*`)
- `PatchOperationAdd`: add `<value>` children into matched nodes. `<order>Append</order>` (default)
  or `Prepend`.
- `PatchOperationInsert`: insert `<value>` before/after the matched node; `<order>Prepend</order>` places
  before, `Append` after.
- `PatchOperationRemove`: delete matched nodes.
- `PatchOperationReplace`: replace the matched node with `<value>`.
- `PatchOperationAttributeAdd` (`<attribute>`, `<value>`), `PatchOperationAttributeSet`,
  `PatchOperationAttributeRemove`: edit attributes such as `Class` or `MayRequire`.
- `PatchOperationConditional`: `<xpath>` test; runs `<match>` if found, else `<nomatch>`.
- `PatchOperationSequence`: `<operations><li Class="...">...</li></operations>`; runs in order and
  stops at the first failure.
- `PatchOperationFindMod`: `<mods><li>Mod Name</li></mods>` matching by **name**, with `<match>` and
  `<nomatch>`. Use it to guard mod-specific patches.
- `PatchOperationTest`: succeeds if the xpath matches; useful as a guard in a Sequence.
- `PatchOperationAddModExtension`: adds `<value>` entries to a def's `modExtensions`.
- `PatchOperationSetName`: renames the matched node to `<name>`.
- Every operation takes an optional `<success>` (`Normal`, `Invert`, `Always`, `Never`);
  `Always` stops a failed step from logging an error or failing its Sequence.
Other operation classes exist (including library-added ones that need that library active); use
only vanilla classes unless you have seen another in the player's own files. RimHub checks that the root
is `<Patch>` and every `Class` is a known vanilla `PatchOperation*` before offering the proposal.

## XPath pitfalls
- Match by `defName`, not by position: `Defs/ThingDef[defName="X"]`. Positional `[1]` breaks easily.
- Abstract defs have `Name="..."` not `defName`: `Defs/ThingDef[@Name="BaseThing"]`.
- Typos are silent: a wrong path matches nothing and the operation fails with a log line.
- Defs of other types: a `ThingDef` vs `PawnKindDef` mismatch matches nothing.
- `ParentName` inheritance: patching a parent also affects children that inherit
  the field; a child that overrides it must be patched separately.
- List items (`<li>`) have no stable name; match by child content, e.g. `li[text()="Foo"]`.
- `Add` to a node that does not exist fails; add the parent first or use `Conditional`.
- XPath is case-sensitive.
- Do not use `//` over the whole Defs tree; it is slow and can match unintended defs.

## MayRequire and optional content
- `MayRequire="packageId"` works on list entries (`<li>`) and on top-level defs, not on plain
  field nodes (`<MarketValue MayRequire=...>` is ignored). Use packageIds in lowercase (e.g.
  `ludeon.rimworld.royalty`).
- `MayRequire` (or `MayRequireAnyOf`) on the `<Operation>` element itself skips the whole
  operation when the mod is absent. It matches packageIds, which is more reliable than
  `PatchOperationFindMod`'s display names (authors rename mods).
- `MayRequireAnyOf="a,b"` is the "any of" form.
- Prefer `MayRequire` on list items, and `MayRequire` on the `<Operation>` to guard whole patches.

## Typical fixes
- Make a missing reference optional: patch the referencing def to remove or guard the `<li>`.
- Value tweaks to resolve a conflict between two mods: `Replace` the one number.
- Add a missing `ModExtension` only when a mod's docs say it is needed.
Always end with: what changed, why, how to revert.
