# RimHub design principles

## 1. Put each control where its effect can be seen

| Scope | Placement |
| --- | --- |
| Whole app | The top bar contains destinations, **Find anything** (`Ctrl+K`), **Play**, and one menu for application commands. Keep Play anchored at the right. |
| Current screen | Put controls shared by multiple panels above their shared region. **Filter mods** (`Ctrl+F`) sits over both mod lists. **Mod Swipe** starts from the Mods workspace. |
| One panel or collection | Put controls in its header or beside the relevant field. Load order owns Sort, undo/redo and Save. Inactive owns its category filter. The download composer owns Download. |
| One item | Put the frequent action beside the selected row or in its inspector. Focus reveals the same direct affordance as hover. An item menu holds occasional actions such as Open folder, Copy ID and Workshop page. |
| Occasional or expert work | Group Revert under the Load order menu and presets under Layout. The palette mirrors relevant commands and destinations using the same names. Keep a visible route to every core task. |

**Why.** A player can predict the action's effect from its location and verify it in the same area.

**Test.** Every core control has an assigned scope, sits in its owning region, and remains reachable if optional panels close. Run the scope and distance checks in [AUDIT.md](AUDIT.md).

## 2. Give each screen one next action for its current state

| Screen | Primary action or target |
| --- | --- |
| Mods | In priority order, emphasize **Keep sort** during preview, **Review blockers** when a blocker prevents the next step, **Save load order** for pending changes, **Activate** for an inactive selection, or **Play** when ready. Play stays visible in every state and takes secondary emphasis during editing. Deactivate is a local secondary action. |
| Downloads | Focus **Paste links** when empty, then emphasize **Download N items** after validation. An individual failed job gets a local **Retry**. |
| Lists | **Load into Mods** for the selected saved list. With no saved list, emphasize **Save current order as list** when an order exists, or **Import list** when it does not. A loaded list becomes an undoable draft. |
| Logs | **Open game log** before a file is loaded. Once loaded, the error groups become the primary targets. Selecting one reveals its first line and full message. |
| Saves, when ported | **Compare mod list** on a selected save. The comparison offers **Use this save's mod list** to stage a draft in Mods. |
| Settings | The selected setting is the target. Apply appearance and motion immediately. Give pending edits an explicit **Apply** where required, and place the resulting status by that setting. |
| Workshop, Textures and Find in files, when ported | **Find mods** in Workshop, then **Download** on a selected result. **Scan textures** before results. **Search files** beside the query in Find in files. |

**Why.** The strongest emphasis points to the next meaningful step, even while Play and navigation remain within reach.

**Test.** Across ready, selected, dirty, preview and blocked fixtures, there is one visually dominant target in each state, including a focused field or selected group where the task requires no button.

## 3. Spend the viewport on comparing mods

Default to one-line Inactive rows with name and compatibility when relevant. Active is an ordered table with position, name, author and version when width permits, plus optional small real thumbnails. Show compatibility separately from the mod's own version. Reduce secondary columns before truncating the name. Use a compact icon for a missing image and use the Details header for identity, status and actions. Offer comfortable rows as a preference.

**Why.** Players scan hundreds of names, compare versions and verify relative position repeatedly in one session.

**Test.** At 1440 × 880 points, the default shows at least 28 full Inactive rows and 16 full Active rows on the audit fixture. Name, position and applicable issue cues survive the narrow layout. User text scaling takes precedence over row counts.

## 4. Make layout editing a deliberate mode

Normal mode opens a complete, stable workspace with simple headers. **Layout → Edit layout** reveals grips, drop zones, maximize, close, the panel tray and presets. **Done** keeps the arrangement for the screen. **Cancel** or Escape restores the entry arrangement. **Restore default** is available from Layout and the empty-workspace recovery. Keep keyboard alternatives for moving, hiding and restoring panels. Prevent an unusable empty layout from becoming the saved default.

**Why.** Players configure a workspace occasionally and use its content every session.

**Test.** Normal mode has zero dock editing controls. Edit, cancel, commit and reopen a layout with the keyboard. Selection, filters and unsaved mod changes survive each path.

## 5. Put the diagnosis beside the symptom

The Load order header shows separate blocking errors and advisories. One compact summary identifies the biggest issue and offers **Review issues**. On affected rows, pair a severity icon with an accessible reason. The issue list selects the row and opens the relevant inspector tab with a remedy such as **Activate dependency** or a next step such as **Find dependency**. Group missing game-version declarations as advisories, and scope any Ignore action to the affected game version. Report actual blockers at Play too. Keep category totals in an optional Overview.

**Why.** A warning is useful when it names the affected mod and leads to an action the player understands.

**Test.** An installed inactive dependency can be resolved in at most three interactions from the warning summary. The issue count updates and focus lands on a meaningful target.

## 6. Put recovery where work stopped

Distinguish no game path, no mods installed, no matches, scanning, and failure. Offer **Set game folder**, **Open Downloads**, **Clear filter**, or **Retry** in the affected area as appropriate. During loading, preserve the last usable view and show progress nearby. Failed saves keep the draft and explain the cause next to Save. Failed downloads show their own reason and retry. When all panels close in layout editing, place **Restore default** in the empty workspace.

**Why.** Players can recover without guessing whether their data, query or layout caused the interruption.

**Test.** Each fixture identifies the cause and exposes its recovery action where space allows, with the action reachable without scrolling or hover.

## 7. Keep keyboard and pointer paths equivalent

Use `Ctrl+K` for global commands and mod jumps, `Ctrl+F` for the focused screen's filter, `Ctrl+S` for saving from the mod editor, and arrow keys within a focused list. Give reorder a shortcut and named Move up/down actions. Enter activates within the focused mod list or invokes the focused button. Escape closes a transient surface and returns focus to its trigger. Show shortcuts beside the controls that teach them. Use the platform's command modifier where appropriate.

**Why.** Frequent edits stay fast, and focus identifies the object a key will act on.

**Test.** Finish the core task scripts with the keyboard alone. Typing in a field, reading Logs, or using Settings cannot toggle a mod through a background shortcut.
