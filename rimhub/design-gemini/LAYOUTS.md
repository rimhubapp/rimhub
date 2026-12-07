# RimHub Layout & Visual Direction Options

This document proposes **four concrete default layouts** for RimHub, shows how **Downloads, Lists, Logs, Saves, and Settings** slot into the shell without leaking chrome across screens, and offers **three overall visual directions** so the owner can choose both the spatial architecture and the personality of the app.

All four layouts obey `PRINCIPLES.md`: **zero clipped buttons at 1280–1440pt, docking invisible until summoned, `Play` always anchored, and dense scannable mod lists.**

---

## Part 1: Four Default Layout Options (Mods Screen)

### Option A — "Refined Workbench" *(Recommended Default)*

**The idea:** Keep the mental model RimStack users already love (3 balanced columns, hairline dividers, controls right above the data they act on), while cutting every ounce of RimHub's dock clutter and making the right-hand column a **polymorphic Inspector** (Details / Overview / Sort Preview / Problems).

```text
┌───────────────────────────────────────────────────────────────────────────────────────────────┐
│ * RimHub  [≡ List: 1.7? ▾]      [ Mods | Downloads | Logs | Saves ]   [⌘K Search] ⚙ ⊞ [▶ Play]│
├────────────────────┬───────────────────────────────────────────────┬──────────────────────────┤
│ Inactive 364       │ Load Order 512  [⚠ 3 errors ▲▼] ↶ ↷ [Sort][Save]│ [  16:9 Mod Preview   ]  │
│ [Category▾][Filter][◂]├───────────────────────────────────────────────┤                          │
│ ▸ Content          │ ⚠ 153 mods don't list 1.7   [Show] [Ignore 1.7]│ Mercenaries For Me       │
│  ◦ Layered Wall 1.6├───────────────────────────────────────────────┤ aRandomKiwi · 1.5 · 7MB  │
│  ◦ Leaf Like Li 1.5│ [🔍 Filter active and inactive mods    Ctrl+F]│ [+ Activate] [Folder][↗] │
│  ◦ Less Arbitra 1.4│  #   Mod                 Author        Ver  View├──────────────────────────┤
│  ◦ Let's Trade! 1.4│ ▾ Loaders 4                                   │ [About] [Order] [Files]  │
│  ◦ LinkableDoor 1.3│  1 [img] Harmony         A. Pardeike   3.0.4  │                          │
│  ◦ Loading In P 1.4│  2 [img] Visual Except.  A. Pardeike   1.5.1  │ Position: Not active     │
│  ◦ Locks 2      1.3│  3 [img] Better Stack 1.6 Aleksey      1.6  ⚠ │ Requires:                │
│  ◦ Logistics Me 1.6│  4 [img] Mod Options S.  Superniquito  1.7    │  • Harmony      active ✓ │
│  ◦ Majestic Fol 1.6│ ▾ Game and DLC 7                              │  • Core         active ✓ │
│  ◦ Many Jobs    1.5│  5 [img] Core            Ludeon               │                          │
│  ◦ Map Designer    │  6 [img] Royalty         Ludeon        1.7    │ Description wraps cleanly│
│  ... (26+ rows)    │  ... (15+ rows)                               │ without getting sliced   │
├────────────────────┴───────────────────────────────────────────────┴──────────────────────────┤
│ 512 active · 364 inactive · Saved · Last played 2026-12-06                  [Mod Swipe] [?Keys]│
└───────────────────────────────────────────────────────────────────────────────────────────────┘
```

- **Who it suits:** Everyday RimWorld players and migrating RimStack users who want instant familiarity, maximum visible mods, and zero learning curve.
- **Top bar contents (9 items total, never overflows):**
  - Left: Brand mark + `List: <name> ▾` popover (switch/save/rename/import lists, with amber unsaved dot).
  - Center: Compact segmented tabs (`Mods`, `Downloads` w/ queue count, `Logs` w/ error badge, `Saves` — and future `Workshop` / `Textures` auto-fold into `More ▾` if window narrows).
  - Right: `⌘K Search` pill, Settings gear `⚙`, Layout menu `⊞`, primary **`▶ Play`** button (with red/amber blocker badge when errors exist).
- **Where key controls live:**
  - **Sort, Save, Undo, Redo:** Directly in the `Load Order` pane header (`0pt` from target). `Revert` lives in the Load Order overflow `⋯` menu (and `Ctrl+K`), never competing with `Save`.
  - **Play:** Always anchored top-right (global CTA).
  - **Filters:** Single `Filter active and inactive mods (Ctrl+F)` input at the top of the `Load Order` column, plus `Inactive`-specific `Order ▾` and `Filter ▾` dropdowns + `◂` collapse-to-rail button in the `Inactive` header.
  - **Warnings:** Bulk version mismatches collapse into 1 dismissible inline banner above the filter; real errors/warnings sit in a clickable pill `[⚠ 3 errors ▲▼]` in the `Load Order` header. Clicking the pill opens **Problems** in the right Inspector.
  - **Details / Overview / Sort Preview:** Share the full-height right-hand **Inspector**. Nothing selected → Load Order Overview (ready-to-play verdict + health, no giant rainbow chart). One mod selected → full-height Details with `About | Order | Files` tabs. `Sort` clicked → **Sort Preview** replaces the Inspector with `Keep sort` / `Cancel` pinned at top, leaving `Load Order` wide (`~620pt`) and readable.
  - **Mod Swipe:** Quiet secondary launch trigger in the bottom-right status bar (or `Inactive` header / `Ctrl+K`), opening a focused overlay or Review preset—no longer squatting in the top bar or closed-panel tray.
- **Entering & leaving Layout Editing:**
  - **Normal state:** Locked, frameless 1px hairlines, zero drag grips, zero panel close/maximize icons, zero presets in toolbar.
  - **Enter:** Click `⊞` in top-right (shows quick popover: `Classic · Mirrored · Focus · Review` + `Customize workspace…`) or press `Ctrl+Shift+L`.
  - **Active edit mode:** A slim `36pt` amber/accent banner drops directly under the top bar:
    `Customizing layout — drag panel headers to split or swap  [Tray: +Overview +Mod Swipe]  [Reset]  [Done]`
    Panel title grips, maximize, and close buttons appear *only* during this mode.
  - **Leave:** Click `[Done]` or press `Esc`. Layout locks, saves to `layout.json`, and all docking chrome vanishes back to calm hairlines.

---

### Option B — "Studio Rail" *(Best for 8+ Screens & Modern Desktop Calm)*

**The idea:** Move top-level navigation to a slim **52pt vertical icon rail** on the left (like Linear, VS Code, or Discord). This solves RimStack's hardest future scaling problem—fitting 8+ screens (`Mods`, `Downloads`, `Lists`, `Textures`, `Workshop`, `Saves`, `Logs`, `Search`, `Settings`) without a crowded top bar—while giving the top bar total calm.

```text
┌────┬──────────────────────────────────────────────────────────────────────────────────────────┐
│ *  │ [≡ List: 1.7? ▾]  512 active · 364 inactive        [🔍 Search or jump… Ctrl+K]  [▶ Play] │
├────┼────────────────────┬──────────────────────────────────────────┬──────────────────────────┤
│ ◫  │ Inactive 364       │ Load Order 512  [⚠ 3 ▲▼] ↶ ↷ [Sort][Save]│ [  16:9 Mod Preview   ]  │
│Mod │ [Cat▾][Filt▾] [◂]  ├──────────────────────────────────────────┤                          │
│    │ ▸ Content          │ ⚠ 153 mods don't list 1.7 [Show][Ignore] │ Mercenaries For Me       │
│ ⬇  │  ◦ Layered Wall 1.6├──────────────────────────────────────────┤ aRandomKiwi · 1.5 · 7MB  │
│Dwn │  ◦ Leaf Like Li 1.5│ [🔍 Filter lists…                 Ctrl+F]│ [+ Activate] [Folder][↗] │
│  2 │  ◦ Less Arbitra 1.4│  #   Mod                Author      Ver  ├──────────────────────────┤
│    │  ◦ Let's Trade! 1.4│ ▾ Loaders 4                              │ [About] [Order] [Files]  │
│ ≡  │  ◦ LinkableDoor 1.3│  1 [img] Harmony        A. Pardeike 3.0.4│                          │
│Lst │  ◦ Loading In P 1.4│  2 [img] Visual Except. A. Pardeike 1.5.1│ Position: Not active     │
│    │  ◦ Locks 2      1.3│  3 [img] Better Stack   Aleksey     1.6 ⚠│ Requires:                │
│ ☰  │  ◦ Logistics Me 1.6│  4 [img] Mod Options    Superniq.   1.7  │  • Harmony      active ✓ │
│Log │  ... (26+ rows)    │  ... (15+ rows)                          │                          │
│ 9k │                    │                                          │                          │
│    │                    │                                          │                          │
│ ⛁  │                    │                                          │                          │
│Sav │                    │                                          │                          │
│    │                    │                                          │                          │
│ ── │                    │                                          │                          │
│ ⊞  │                    │                                          │                          │
│ ⚙  │                    │                                          │                          │
├────┴────────────────────┴──────────────────────────────────────────┴──────────────────────────┤
│ Ready · Saved to ModsConfig.xml                                            [Mod Swipe] [?Keys]│
└───────────────────────────────────────────────────────────────────────────────────────────────┘
```

- **Who it suits:** Power users who love modern desktop workspaces (Zed, Linear, Obsidian) and want effortless scaling as RimHub grows from 4 screens to RimStack's full 8–9 screens (`Workshop`, `Textures`, `Saves`, `Search`, `News/Hub`).
- **Top bar contents (only 4 elements!):**
  - Left: `List: <name> ▾` profile selector + quiet active/inactive count summary.
  - Center: Generous `Ctrl+K` command/search pill.
  - Right: **`▶ Play`** button.
  - Bottom of left rail: `⊞ Customize layout` and `⚙ Settings` (anchored cleanly out of the way).
- **Where Sort / Save / Filters / Warnings / Details live:** Identical pane-local discipline as Option A (`Sort`/`Save`/`Undo`/`Redo`/`Warnings` inside `Load Order` header; polymorphic `Inspector` on the right).
- **Entering & leaving Layout Editing:** Clicking `⊞` at the bottom of the left rail toggles the top `Customizing layout` strip and reveals panel grips/tray/presets; clicking `Done` or `⊞` again exits and locks.
- **Trade-off vs Option A:** Costs `52pt` of horizontal width on the `Mods` 3-column view (`1388pt` instead of `1440pt`—still plenty for `270 + 738 + 380`), in exchange for an ultra-calm 4-item top bar that will *never* crowd even with 10 screens.

---

### Option C — "Commander Split" *(Load-Order First, Drawer Catalog)*

**The idea:** Optimize for the **80% use case**: you already built your 400-mod load order, and today you are reordering, resolving warnings, sorting, saving, and launching. Give `Load Order` a huge `65%` primary canvas with rich table columns, and tuck `Inactive Mods` into a 1-click collapsible left rail/drawer (`+ Add mods` or `I`).

```text
┌───────────────────────────────────────────────────────────────────────────────────────────────┐
│ * RimHub  [≡ List: 1.7? ▾]      [ Mods | Downloads | Logs | Saves ]   [⌘K Search] ⚙ ⊞ [▶ Play]│
├──┬─────────────────────────────────────────────────────────────┬──────────────────────────────┤
│+ │ Load Order 512   [⚠ 3 errors ▲▼]   ↶ ↷  [Sort]  [Save]     │ [     16:9 Mod Preview     ] │
│I │─────────────────────────────────────────────────────────────┤                              │
│n │ ⚠ 153 mods do not list RimWorld 1.7   [Show] [Ignore 1.7]  │ Vanilla Expanded Framework   │
│a │─────────────────────────────────────────────────────────────┤ Oskar Potocki · 1.7 · 42 MB  │
│c │ [🔍 Filter load order… (or press + for inactive)    Ctrl+F]│ [Remove] [↑][↓] [Folder] [↗] │
│t │  #   Preview  Name                    Author         Ver Sz ├──────────────────────────────┤
│i │ ▾ Loaders 4                                                 │ [About] [Load Order] [Files] │
│v │  1   [img]    Harmony                 A. Pardeike   3.0  2M │                              │
│e │  2   [img]    Visual Exceptions       A. Pardeike   1.5  1M │ Position: Loads 15 of 512    │
│  │  3   [img]    Better Stacktraces 1.6  Aleksey       1.6  1M │ Requires:                    │
│3 │  4   [img]    Mod Options Sort        Superniquito  1.7  1M │  • Harmony          active ✓ │
│6 │ ▾ Game and DLC 7                                            │                              │
│4 │  5   [img]    Core                    Ludeon                │ Loads after:                 │
│  │  6   [img]    Royalty                 Ludeon        1.7     │  • Core, Royalty, Biotech    │
│  │  ... (16+ wide rows with full names, zero truncation)       │                              │
├──┴─────────────────────────────────────────────────────────────┴──────────────────────────────┤
│ 512 active · 364 inactive · Saved                                          [Mod Swipe] [?Keys]│
└───────────────────────────────────────────────────────────────────────────────────────────────┘
```

- **Who it suits:** Players running huge 300–800 mod packs on laptops (`1280–1440px`) who hate narrow truncated mod names and only browse `Inactive` when adding new mods.
- **How `Inactive` works:** Clicking the `36pt` left edge rail (or pressing `I` / typing a search that matches inactive mods) slides `Inactive` open—either pinned as a full 3rd column (turning it into Option A) or as an overlay drawer for quick drag-and-drop.
- **Where everything else lives:** Same clean top bar, pane-local Active controls, polymorphic Inspector, and explicit `Customize` mode as Option A.
- **Trade-off:** Cleaner and roomier on 1280–1440px screens, *but* makes browsing and activating inactive mods 1 click further away on first launch (which is why **Option A with a 1-click `Hide` rail** is better as the out-of-the-box default—and Option C becomes the `Focus` preset!).

---

### Option D — "Triage Board" *(3 Columns + Collapsible Bottom Utility Drawer)*

**The idea:** Keep 3 full-height columns (`Inactive | Active | Details`) untouched on top, and give all **diagnostic & transient views** (`Problems`, `Sort Preview`, `Logs tail`, `Downloads queue`) a collapsible IDE-style **bottom drawer** (collapsed to a single `28pt` strip until opened).

```text
┌───────────────────────────────────────────────────────────────────────────────────────────────┐
│ * RimHub  [≡ List: 1.7? ▾]      [ Mods | Downloads | Logs | Saves ]   [⌘K Search] ⚙ ⊞ [▶ Play]│
├────────────────────┬───────────────────────────────────────────────┬──────────────────────────┤
│ Inactive 364       │ Load Order 512       ↶ ↷  [Sort]  [Save]     │ [  16:9 Mod Preview   ]  │
│ [Cat▾][Filter▾][◂] │ [🔍 Filter lists…                     Ctrl+F]│                          │
│  ◦ Layered Wall 1.6│  #   Mod                 Author        Ver    │ Vanilla Biomes 1141      │
│  ◦ Leaf Like Li 1.5│  1 [img] Harmony         A. Pardeike   3.0.4  │ Taranchuk · 1.4 · 24 MB  │
│  ◦ Less Arbitra 1.4│  2 [img] Visual Except.  A. Pardeike   1.5.1  │ [Remove][↑][↓][Folder]   │
│  ...               │  3 [img] Vanilla Biomes  Taranchuk     1.4 →14│ [About] [Order] [Files]  │
│                    │  ... (10–11 rows when drawer open)            │ Needs: Expanded Traits ! │
├────────────────────┴───────────────────────────────────────────────┴──────────────────────────┤
│ [Problems 61] [● Sort Preview: 3 moves] [Logs]          [Cancel] [Keep sort]            [▾ ×] │
│  3 → 14   Vanilla Biomes 1141     with the rest of Content                         [Jump]     │
│  6 → 104  Alpha Armour 2091       with the rest of Textures                        [Jump]     │
│  1 → 116  Tribal Biomes 2300      with the rest of Interface                       [Jump]     │
├───────────────────────────────────────────────────────────────────────────────────────────────┤
│ 512 active · 364 inactive · 3 pending sort moves                           [Mod Swipe] [?Keys]│
└───────────────────────────────────────────────────────────────────────────────────────────────┘
```

- **Who it suits:** Heavy troubleshooters and modpack curators who want to inspect **Details** *and* **Sort Preview / Problems** simultaneously without replacing Details.
- **Where Sort / Save / Play / Warnings / Details live:**
  - `Details` stays 100% dedicated to the selected mod (never swapped out).
  - Clicking `Sort` or `Problems 61` pops the bottom drawer up (`~200pt` tall) with horizontal rows that never truncate titles or squeeze column widths.
  - Collapsed by default, the drawer is just a quiet tab strip above the status bar (`Problems (3) · Sort · Logs`).
- **Entering & leaving Layout Editing:** Same `⊞ Customize` mode banner as Option A.
- **Trade-off:** When the drawer is open, it cuts vertical mod count by ~4–5 rows across all 3 columns; however, because it's collapsed by default, resting density stays identical to Option A.

---

### Layout Recommendation

**Pick Option A ("Refined Workbench") as the default**, with two deliberate borrowings from Options B and C:
1. Keep **Option C** as the built-in **`Focus` preset** (and reachable in 1 click via the `◂` Hide button on Inactive).
2. If RimHub's roadmap will bring back all 8 RimStack tabs (`Mods`, `Downloads`, `Textures`, `Workshop`, `Saves`, `Logs`, `Search`, `Settings`) plus a `Hub/News` feed, adopt **Option B's 52pt left navigation rail** right now so the top bar stays permanently uncluttered forever.

---

## Part 2: How Every Other Screen Slots In

A core failure of RimHub today is treating every screen as "the Mods toolbar + a dock card". Under the new shell, **the top bar contains ONLY global controls**, and each screen owns its full canvas cleanly—zero dock title bars, zero Mods buttons (`Filter mods`, `Sort`, `Revert`, `Save`) leaking onto other screens.

### 1. `Downloads`
- **Layout:** Clean **2-zone vertical workflow** (or 70/30 split *only* when an item in the queue is clicked to inspect it—never showing an unrelated active mod from the Mods tab!).
  - Top: Full-width **Paste & Stage box** (Workshop links, collections, Git repos) + parsed preview rows (`New`, `Installed`, `Duplicate`, `Not on Steam`) + **one primary CTA: `Download N new`**.
  - Bottom: Full-width **Queue & Updates table** (status, progress bar, speed/error reason, inline `Retry` / `Cancel`, header `Clear finished` + future `Check Workshop updates`).
- **Top bar:** Global only (`Mods | Downloads | Lists | Logs` + `Ctrl+K` + `Play`). No `Filter mods`, no `Sort`/`Save`.
- **Finished items:** Clicking a finished download offers one-click `Activate` or `Reveal in Mods`.

### 2. `Lists` (Profiles)
- **Primary daily reach (0 tab switches):** Lives in the **top-left `List: <name> ▾` popover** (like RimStack) for 1-click switching, saving changes to the current list, or saving a new snapshot.
- **Full `Lists` screen (for management & sharing):** Clean master-detail (35% Saved Lists sidebar with search, mod count, source badge `RimHub` / `RimStack` | 65% Selected List diff & preview showing missing mods with `Download missing`, `Load into editor`, `Compare with current`, `Export text`, `Import text`).
- **Never** jammed into a 283pt bottom-right box under `Details` with `Import` sliced off.

### 3. `Logs`
- **Layout:** Keep RimHub's already-great 3-region master-detail (`Error groups` left 28% | `Log filter + virtualized 200k-line stream` top-right | `Wrapped trace detail` bottom-right), **stripped of its outer dock card and Mods toolbar**.
- **Per-screen header bar (`40pt`):** File selector (`Player.log · 200,000 lines · 9,287 errors · 14,787 warnings`) on left; `[Open game log]` `[Open file…]` `[Sample log]` on right.
- **The missing bridge to `Mods`:** In the bottom detail strip for a selected error group pointing at a mod (e.g. `→ Royal Cooking 381`), add two crisp contextual buttons: **`Show in Mods`** (switches to Mods and selects it) and **`Copy trace`**.

### 4. `Saves` *(Roadmap)*
- **Layout:** Clean master-detail matching `Lists` and `Logs`: Left column = discovered RimWorld saves (colony name, timestamp, game version, `✓ Matches` / `⚠ 4 mods differ` pill); Right column = structured diff (`Missing from load order`, `Extra in load order`, `Version mismatch`) + **one primary CTA: `Match load order to save`**.

### 5. `Settings`
- **Layout:** Opened via the `⚙` icon (replaces the canvas with a clean `← Back` or highlights `⚙` active; no closable dock card!).
- **Structure:** Left category rail (`Appearance`, `Game & Folders`, `Sorting & Rules`, `Downloads`, `About`) + right content column constrained to a calm **`720pt` max reading width**. Segmented controls (`Text size`, `Interface size`) sit at natural widths (`~360–440pt`), not stretched across 1,400pt.

### 6. Future Screens (`Workshop`, `Textures`, `Search`, `News/Hub`)
- In **Option A** (top tabs): Group into 5–6 top tabs (`Mods`, `Downloads`, `Workshop`, `Logs`, `More ▾` → `Saves`, `Textures`, `Search`).
- In **Option B** (left rail): Every screen gets its own clean icon in the `52pt` rail with zero crowding up to 9–10 screens.

---

## Part 3: Three Overall Visual-Direction Options

Rather than tuning padding numbers, these are **three distinct aesthetic systems** RimHub can commit to. Each changes surface hierarchy, contrast, imagery treatment, and emotional tone.

### Direction 1 — "Warm Obsidian / Linear Precision" *(Recommended)*
- **Atmosphere:** Keeps RimHub's warm dark charcoal/espresso-stone ink (`#171513`–`#211e1b`)—RimHub's best visual asset over RimStack's colder blue-slate—paired with razor-sharp modern desktop precision (Linear / Raycast / Zed).
- **What changes structurally:**
  - **Kill floating rounded cards & 6px gaps** in default mode. Panels meet edge-to-edge along crisp `1px` hairlines (`--border-subtle`), making the whole window feel larger, calmer, and unified.
  - **Kill letter-tile placeholder blocks (`AF`, `AW`, `BF`).** Inactive rows use crisp `14px` category glyphs; Active rows show `16:9` real Workshop previews *only* when an image exists (clean minimal glyph placeholder when absent).
  - **Restrained color budget:** Neutral warm stone everywhere; color reserved strictly for *meaning*—category dots (muted), red/amber warnings, green active/done states, and **one vivid focal accent** (warm cobalt or luminous amber-gold) exclusively for `Play` and the active primary CTA.
  - **Typography:** Crisp tabular numerals (`tabular-nums`) for load order `#`, counts, and log line numbers; strong contrast between mod title (primary ink) and author/version (quiet secondary ink).

### Direction 2 — "RimStack Instrument / Cool Technical Grid"
- **Atmosphere:** Deep cool slate-navy (`#10141c`–`#181e2a`), high-clarity tabular grid lines, electric cobalt `Play` CTA—an intentional refinement of RimStack's own Midnight aesthetic.
- **What changes structurally:**
  - Emphasizes **spreadsheet precision**: explicit faint horizontal row hairlines and column dividers in `Load Order`, slightly tighter row heights (`26pt` Inactive / `36pt` Active), crisp boxed filter fields and pill badges.
  - Highest information-per-inch feel; signals "engineering instrument" immediately to veteran RimStack / RimSort users.
  - Trade-off: Feels visually very close to RimStack (less distinct "RimHub" brand identity), though `RimHub Dark` remains selectable in Settings.

### Direction 3 — "Quiet Editorial / Soft Workshop"
- **Atmosphere:** Tactile, low-fatigue matte surfaces (both warm dark charcoal and warm paper light mode as first-class citizens), inspired by Things 3 / Bear / Arc.
- **What changes structurally:**
  - Stronger contrast between **dense operational lists** (clean, borderless hover rows with generous left/right margin breathing room) and **editorial reading panes** (`Details`, `Settings`, `Downloads`), where headings step up clearly (`18–20pt` mod title in Details), metadata compresses into a single quiet subtitle line instead of 6 separate grey boxes, and dividers fade almost invisible.
  - Subtle tonal surface shift (`Inactive` slightly darker recessed sidebar, `Active` primary canvas, `Details` slightly elevated sheet) replaces heavy borders altogether.
  - Trade-off: Slightly less "hardcore spreadsheet" density than Direction 2, requires careful contrast tuning so muted labels stay effortlessly readable in both light and dark themes.
