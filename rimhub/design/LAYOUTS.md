# RimHub layout options

**Recommendation.** Start with **Workbench** and the **Dense workbench** visual direction. RimStack's three columns make the workflow legible at a glance. Inactive supplies the mods, Active shows what RimWorld will load, and Details explains the selection. RimHub can keep that clarity and add a reversible sort preview, better issue resolution and optional docking.

## What every preset shares

The top bar carries **Mods · Downloads · Lists · Logs**, a labeled **Settings** entry, **Find anything**, the application menu and a fixed **Play** slot. Add **Saves** when it ships. Use a labeled **More** menu for Workshop, Textures and Find in files when ready, and fold lower-frequency destinations into it first as width shrinks. Keep the current screen identifiable, even when it comes from More. The current list name is a Mods workspace control that opens the Lists selector. `Ctrl+K` jumps across screens, commands and installed mods, while `Ctrl+F` filters the current screen. On wide windows **Layout** can be a single workspace menu. At tight widths it lives in the application menu. All diagrams use this same top bar.

Play stays one click away in the ready state. If pending changes exist, make the launch choice explicit with **Save and play** and **Cancel**, and name the last saved order if offering it as an option. A failed Save keeps the draft and returns focus to its error. A blocker opens its actionable issue list. A version advisory alone keeps launch available.

**Editing every preset.** Open **Layout → Edit layout**. Inside the workspace, reveal presets, panel tray, grips, dividers, maximize and close. Give focused panels a **Move panel** menu with the same docking targets. **Done** saves the screen's arrangement, while **Cancel** or Escape restores it. **Restore default** returns to Workbench, or the normal layout for the current screen. Keep **Mirror columns** as a Workbench variant inside Layout. Its inspector sits on the left and the two mod lists stay adjacent.

## A. Workbench · recommended

For frequent switching between browsing, changing and validating a load order. This is the RimStack workflow with RimHub's sort preview and optional docking. The inspector needs its own height. Classic's permanent Overview makes the issue list hard to find and competes with Details.

```text
RimHub | Mods Downloads Lists Logs Settings | Find anything | Menu | Play
List: Medieval run v  Mod Swipe   Filter active and inactive   Layout v
+-------------------+--------------------------------+------------------+
| Inactive    2178  | Active 122  Undo Redo Sort Save| Selected mod     |
| Category v        | 2 errors, 59 advisories [Review]| Activate / ...   |
| Name  (game ver.) | #  Name          Author  Mod v | About Order Files|
| ...               | 1  Vanilla ...   Oskar   1.0.0 | [tab contents]   |
|                   | ...                            |                  |
+-------------------+--------------------------------+------------------+
```

- Give Active the largest share, Inactive the smallest, and Details enough width for readable descriptions. Both lists scroll independently and keep their place through filter and inspector changes where the selected row still matches.
- Category controls only Inactive. The common filter covers both panes. **Review** opens the Issues view in the inspector and selects the first issue. The underlying table keeps its width and selection.
- Sort uses the same right-hand inspector slot temporarily. It shows old and new positions with reasons, with changed destinations also on the Active rows. **Keep sort** or **Cancel** restores the previous inspector tab and selection. Save stays with Active. Play stays in the top bar.
- Open **Layout → Edit layout** to move or mirror the inspector, dock Overview, or change presets. **Done** keeps the layout. Escape restores the entry layout.
- At narrower widths, collapse Details to a one-action drawer and keep the two lists and local controls. If minimum names and controls cannot fit, fall back to the single-list presentation below and remember the chosen preset for wider windows.

## B. Single-list focus

For smaller windows and people who mainly search, activate or reorder. A single table makes room for names and author/version columns. Switching between Active and Inactive costs one action, so use this as the narrow fallback and an elective wide preset.

```text
RimHub | Mods Downloads Lists Logs Settings | Find anything | Menu | Play
List: Medieval run v  Mod Swipe   Filter mods (both lists)      Layout v
+-----------------------------------------------------------------------+
| [Active 122] [Inactive 2178]       2 errors [Review]  Undo Sort Save   |
| #   Name                           Author             Mod version    |
| 1   Vanilla Furniture 1           Oskar              1.0.0           |
| ...                                                                   |
+-----------------------------------------------------------------------+
| Selected mod   [Details ^]                         [Deactivate] ...  |
+-----------------------------------------------------------------------+
```

- Keep independent scroll positions for the two tabs. Show the query's match counts on both. The Inactive view exposes Category and the selected row's **Activate**. Sort, undo/redo and Save stay in the common Load order header so edits remain committable from Inactive.
- The bottom selection strip exposes the action and opens Details as a drawer. Its alternate views show Issues or Sort Preview. Opening a warning selects Active. Closing restores focus to the trigger. Play stays in the top bar.
- Open **Layout → Edit layout** to pin or reposition the drawer. **Done** keeps the layout. Escape restores the entry layout.

## C. Wide tables with a bottom inspector

For diagnosing dependencies, comparing versions or reading long names on a wide display. It keeps both lists open and trades lower rows for a wide space that fits diagnostics and comparisons. The bottom inspector can collapse to its tab strip for long reorder sessions.

```text
RimHub | Mods Downloads Lists Logs Settings | Find anything | Menu | Play
List: Medieval run v  Mod Swipe   Filter active and inactive   Layout v
+-----------------------------+-----------------------------------------+
| Inactive 2178    Category v | Active 122   2 errors [Review] Sort Save|
| Name              Game ver. | #   Name                  Author  Mod v |
| ...                         | ...                                     |
+-----------------------------+-----------------------------------------+
| [Details] [Issues] [Sort preview]   Selected mod    [Activate] [More v]|
| [About | Load order | Files]   Dependency status and available actions|
+-----------------------------------------------------------------------+
```

- Category is local to Inactive. The shared filter spans both lists. Active owns history, Sort and Save. Play stays in the top bar.
- **Review** opens the bottom Issues tab. Sort opens Sort Preview in the same region. A collapsed inspector expands for either command. Keep it collapsible and restore the previous height after the preview closes.
- Open **Layout → Edit layout** to resize, move or dock another panel into the bottom region. **Done** keeps the layout. Escape restores the entry layout.

## Other destinations across all presets

| Screen | Default workspace | Useful cross-screen behavior |
| --- | --- | --- |
| Downloads | Link composer and validation at the top, queue below. Show job details only for a selected queue item or validated link. Keep progress, failure and Retry with the job. | Keep the queue running while navigating. A finished job offers **Show in Mods** and selects its Inactive row. Retain RimHub's mixed-link validation. Future updates or replacement suggestions get their own view within Downloads, as RimStack's workflow warrants. |
| Lists | Saved lists with a selected-list summary and **Load into Mods**, plus explicit Import and Save current order as list. Preview missing mods before applying where possible. | The Mods list selector provides fast switching. The Lists workspace owns import/export and maintenance. Loading a list opens Mods with the draft still pending Save. |
| Logs | Keep RimHub's error groups, virtualized lines and full-message reader. Use a persistent log filter above the lines and expose Open game log in the source header. | A suspected mod link opens that mod in Mods. Preserve log filter, group and scroll so returning to Logs continues the investigation. |
| Saves | When ported, put save list and filter on the left, status and differences on the right. Show missing and extra mods for the selected save. | **Use this save's mod list** stages an undoable draft. A missing mod can lead to Downloads. Keep save-specific file commands by the selected save. |
| Settings | A contained settings column with labeled categories for Appearance, Game paths, Sorting and other available groups. Keep the current theme preview, scale and motion controls. | Apply appearance settings immediately and show validation beside fields such as paths. Keep the return destination and position when leaving. |

Each destination opens its own workspace. Docking a secondary panel is an explicit editing action and uses the same data. For example, a Downloads panel docked into Mods shows the same queue as the Downloads destination.

## Visual directions

| Direction | What changes | Best use |
| --- | --- | --- |
| **Dense workbench** · recommended | One-line rows by default, stable text columns, quiet separators, real thumbnails where useful, a compact missing-art treatment. Strong emphasis marks the screen's next action and small severity cues mark affected rows. | Routine maintenance of hundreds of mods. Best starting point for matching the RimStack benchmark. |
| **Guided manager** | Use the same scopes and actions with more explicit first-run steps, bigger selected-row controls and optional comfortable rows. Let the selected item lead the reading order. | New players and people who edit small lists occasionally. Offer as an opt-in presentation with its own density expectations. |
| **Diagnostic workspace** | Keep dense rows and foreground row reasons, before/after positions and the selected error message. Use monospace for logs, package IDs and positions where alignment matters. Open the bottom issue inspector by default in this preset. | Sorting and troubleshooting sessions. The diagnostic area costs visible rows while expanded. |

All three directions should work in the available themes. `theme-light.png` retains the same hierarchy and layout constraints as Classic, so changing theme alone leaves the reach and density problems in place.

## Decisions for the owner

1. Approve Workbench as the default and choose which alternate preset to build first. Single-list focus solves the narrow-window need. The bottom inspector suits diagnostics.
2. Decide whether real thumbnails are on by default in Active. Use the density gate either way. Keep the Inactive list compact.
3. Set the timing for Play and Saves parity. Play is a release-level decision because it completes the main workflow. Saves can enter navigation when its comparison is usable.
