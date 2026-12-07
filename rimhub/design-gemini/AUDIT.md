# RimHub Objective Design Audit

This audit defines **machine-checkable UI quality metrics** runnable on RimHub's headless outputs (`--tree <file>.json`, `--describe`, and `--snap <file>.png`), establishes **RimStack** as the empirical baseline, and applies the rubric to all 12 current RimHub review scenes.

> **Reference inputs measured:**
> - **Baseline (RimStack):** `51aad6e7-...-724795dd.png` (`2000×1127` viewport).
> - **Current RimHub:** 12 PNGs in `rimhub/target/review/` (`2880×1760` at `scale: 2.0`, logical `1440×880`) paired with headless `--tree` JSON captured at the exact same `1440×880` logical viewport across 10 scenes (`classic`, `mirrored`, `focus`, `sorting`, `details-rich`, `lists`, `downloads`, `logs`, `settings`, `empty`).

---

## Part 1: Automated Audit Rubric (`--tree` + `--snap`)

Every metric below maps directly to fields in RimHub's `--tree` JSON (`viewport: [vw, vh]`, `elements[]: { key, path, rect: [x, y, w, h], role, text, textSize, focusable, fill }`) and `--describe` JSON.

### M1. Zero Viewport Clipping / Overflow
- **Formula (`--tree`):** For every visible interactive element (`role ∈ {button, tab, textbox, combobox, switch, checkbox}`), compute `overflow_x = (rect[0] + rect[2]) - viewport[0]` and `overflow_y = (rect[1] + rect[3]) - viewport[1]`.
- **RimStack baseline:** `0` clipped interactive elements (`0.0pt` overflow).
- **Pass:** `0` elements with `overflow_x > 0.5` or `overflow_y > 0.5` at `1280×720` and `1440×880`.
- **Hard fail:** Any primary or toolbar control clipped by `> 1pt` at `1440×880`.

### M2. Top-Level Toolbar Budget & Relevance
- **Formula (`--tree`):**
  - `toolbar_controls` = count of distinct interactive controls whose `path` starts with `kit-root/window/toolbar/` (counting composite inputs like `filter` as 1 control, not 3 sub-nodes).
  - `irrelevant_controls` = count of toolbar controls whose action does not operate on the active screen (`s.screen != Mods` yet `filter`, `sort`, `revert`, `save`, `undo`, `redo` remain visible).
- **RimStack baseline:** `13` total toolbar controls (including 8 centered nav tabs; only `5` non-tab items: `List`, `Mod Swipe`, `Search`, `Play`, plus brand), `0` screen-irrelevant controls.
- **Pass:** `<= 12` total toolbar controls (or `<= 6` non-tab controls); `0` screen-irrelevant controls on any screen.
- **Hard fail:** `> 15` toolbar controls, or `>= 1` screen-irrelevant control on non-Mods tabs.

### M3. Mods Visible Above the Fold (Information Density)
- **Formula (`--tree`):** Count `mod-*` rows (excluding `*-thumb`) fully enclosed inside `list-inactive` and `list-active` rects (`ry >= ly` and `ry + rh <= ly + lh`). Normalize to a standard `880pt` window height (`rows_norm = full_rows * (880 / vh)`).
- **RimStack baseline:**
  - Inactive: **34 full rows** at `1127px` (~**26.5 rows** normalized to `880pt`, `~27pt` row height).
  - Active: **15 full rows** + 3 headers + version banner + filter + column header at `1127px` (~**12–15 rows** normalized, with `#`, 16:9 preview, Name, Author, Version, and inline warning tint).
- **Pass:** At `1440×880`: Inactive `>= 22` full mod rows; Active `>= 14` full mod rows *with* `#`, Name, Author, and Version/Compat visible in-row.
- **Hard fail:** Inactive `< 18` full rows, or Active `< 13` full rows, or Version/Compat missing from Active rows.

### M4. Chrome-to-Content Area Ratio
- **Formula (`--tree`):**
  ```
  chrome_area = area(toolbar) + area(status) + sum(area(*-grip)) + (area(dock-frame) - sum(area(*-card)))
  chrome_ratio = chrome_area / (viewport[0] * viewport[1])
  ```
- **RimStack baseline:** **~10.2%** (top bar ~4.5%, status bar ~2.5%, hairline dividers ~0.2%, minimal pane header bars ~3.0% that carry real pane actions rather than empty drag handles).
- **Pass:** `<= 11.5%` in default (locked/normal) view; `0%` dock-gap/card-border waste on single-panel screens (`Logs`, `Settings`, `Downloads`).
- **Hard fail:** `>= 14.5%` chrome on default `Mods` or any single-panel screen.

### M5. Control-to-Target Spatial Distance
- **Formula (`--tree`):** Euclidean distance `hypot(cx_ctrl - cx_target, cy_ctrl - cy_target)` between load-order controls (`sort`, `save`, `undo`, `redo`, `filter`) and the top header bar of `panel-active` (`[ax, ay, aw, 36]`).
- **RimStack baseline:** `Sort`, `Save`, `Undo`, `Redo`, `Warnings` sit *inside* `Active`'s header (`distance = 0–180pt`); `Filter` sits directly below `Active`'s header (`distance ≈ 40pt`).
- **Pass:** `Sort`, `Save`, `Undo`, `Redo`, and `Filter` are inside or directly adjacent to the target list (`<= 220pt` from `panel-active` header center).
- **Hard fail:** `Sort` or `Save` `> 450pt` away from `panel-active` header.

### M6. Primary Action Clarity & Uniqueness
- **Formula (`--tree` + `--snap`):**
  - Check presence of global `play` button (`role="button"`, `key="play"`).
  - Count high-emphasis (`Submit` / primary accent fill) buttons per screen: must be `<= 2` (global `Play` + at most 1 contextual primary CTA like `Save` when dirty or `Download` when links staged).
  - On `--snap`, verify the highest-saturation/contrast interactive element is a primary CTA, not a decorative chart or non-interactive badge.
- **RimStack baseline:** `Play` (solid cobalt blue) always anchored top-right; contextual primary (`Activate` in Details, `Save` when dirty); zero decorative charts competing for focus.
- **Pass:** `Play` present on all screens; `1` clear focal action per screen.
- **Hard fail:** `Play` absent, or `0` visually elevated actions on the main screen.

### M7. Core Task Effort (Clicks / Keystrokes from Default `Mods` Screen)
Count minimum pointer clicks (and keyboard alternative) from a cold default state:

| # | Core Task | RimStack Baseline | Target Pass |
|---|---|---|---|
| T1 | **Activate an inactive mod** | 1 double-click / 1 drag / `Enter` | `<= 1` action (`Enter` or double-click/quick-btn) |
| T2 | **Find a mod across both lists** | 1 click (`Ctrl+F` or `Ctrl+K`) + type | `<= 1` action + type |
| T3 | **Isolate & act on a real warning** (amid 50+ version warnings) | 1 click (`Ignore for 1.7`) + 1 click (`Warnings` / `▼`) = **2 clicks** | `<= 2` clicks |
| T4 | **Reorder an active mod** | 1 drag or `Alt+↑/↓` | `<= 1` drag / 1 chord |
| T5 | **Save load order** | 1 click (`Save` in Active header) or `Ctrl+S` | `1` click (always visible, unclipped) or `Ctrl+S` |
| T6 | **Launch RimWorld (Play)** | 1 click (`Play` top-right) | `1` click (always reachable) |
| T7 | **Download a Workshop/Git mod** | 1 click (`Downloads`) + paste + 1 click (`Download`) = **2 clicks** | `<= 2` clicks + paste |
| T8 | **Read a log error & open culprit mod** | 1 click (`Logs`) + 1 click (error group) + 1 click (culprit mod link) = **3 clicks** | `<= 3` clicks |

### M8. Inspector Completeness & Problem Surface Above the Fold
- **Formula (`--tree`):**
  - Inside `panel-details`, verify `details-name`, `details-badges`, primary action button (`details-toggle`), and `details-need-0..N` all satisfy `rect[1] + rect[3] <= details_rect[1] + details_rect[3]` (zero sliced requirement rows) and `details-description` starts above the fold (`y < details_bottom`).
  - Verify real problem count is visible in `panel-active` header (not buried at the bottom of a secondary panel).
- **RimStack baseline:** Full-height Details with `About | Load order | Files` tabs (`0` sliced lines); problem count + `▲ ▼` steppers in Active header; version mismatch banner right above Active list.
- **Pass:** `0` sliced requirement rows; Details tabs or full height show Description/Requirements without clipping; problem count + stepper in Active header.
- **Hard fail:** Any `details-need-*` clipped vertically by `panel-details` bottom edge, or `details-description` 100% off-screen in default layout.

### M9. Text Truncation & Minimum Column Width
- **Formula (`--tree`):**
  - Check every panel title text element inside `*-grip`: `textSize[0] <= rect[2] + 0.5` (no `"Sort prev..."`).
  - Check column widths at `1440×880`: `panel-active.w >= 460`, `panel-inactive.w >= 240`, `panel-details.w >= 340`.
- **RimStack baseline:** `0` truncated panel titles; generous 3-column balance (`Inactive ~290pt`, `Active ~750pt`, `Details ~360pt`).
- **Pass:** `0` truncated panel titles; all 3 primary columns above minimums during normal and transient (`Sort`) states.
- **Hard fail:** Any truncated panel title, or `panel-active.w < 400pt` at `1440×880`.

### M10. Palette Disambiguation & Dead-End Prevention
- **Formula (`--describe` + `--tree`):**
  - Query `palette` with every screen name (`mods`, `downloads`, `lists`, `logs`, `settings`): zero duplicate destinations (e.g., `Open Logs` + `Go to Logs`).
  - Verify closing panels cannot produce `0` visible panels (`dock-empty`).
- **RimStack baseline:** Single unambiguous navigation target per screen; impossible to close all panels into an empty void.
- **Pass:** `0` duplicate screen-vs-panel pairs in `palette`; `0` reachable zero-panel states.
- **Hard fail:** Any screen name returns both `Open <X>` and `Go to <X>`, or empty void state is reachable via panel `×`.

---

## Part 2: Applied Audit — RimHub Today vs RimStack Baseline

All RimHub numbers below are directly measured from `--tree` JSON at `1440×880` logical resolution (`2880×1760` @2x) and verified visually against `rimhub/target/review/*.png`.

| Metric | RimStack Baseline | RimHub `classic` | RimHub `sorting` | RimHub `details-rich` / `lists` | RimHub `downloads` / `logs` / `settings` | Verdict |
|---|---|---|---|---|---|---|
| **M1. Clipped toolbar controls** | `0` (`0pt`) | **1 (`save` +2.5pt)** | **1 (`save` +39.8pt)** | **2 (`revert` +24–36pt, `save` +94–106pt OFF-SCREEN)** | `0` (only because presets hide) | **HARD FAIL** |
| **M2. Toolbar controls (distinct)** | `13` (8 tabs + 5 items) | **18** (`20` nodes) | **18** (`20` nodes) | **19** (`21` nodes; `24` in `empty`) | **13** (`15` nodes, **6 irrelevant**) | **HARD FAIL** |
| **M2b. Irrelevant toolbar controls** | `0` | `0` (but 6 are layout chrome) | `0` | `0` | **6** (`Filter mods`, `Undo`, `Redo`, `Sort`, `Revert`, `Save`) | **HARD FAIL** |
| **M3a. Inactive mods above fold** | **34** (~26.5 norm.) | **14 full** (+1 clipped) | **14 full** | **14 full** | N/A | **HARD FAIL** |
| **M3b. Active mods above fold** | **15** (table w/ ver+warn) | **12 full** (no ver/warn) | **11 full** (+7 headers!) | **12 full** | N/A | **HARD FAIL** |
| **M4. Chrome-to-content ratio** | **~10.2%** | **17.0%** | **17.4%** | **15.5% / 17.0%** | **15.2% / 14.8% / 14.8%** | **HARD FAIL** |
| **M5. `Sort`/`Save` dist to Active** | **0–180pt** (in header) | **592pt / 737pt** | **741pt / 898pt** | **683pt / 828pt** | N/A (wrong screen!) | **HARD FAIL** |
| **M6. Primary `Play` CTA** | Present (blue top-right) | **MISSING** | **MISSING** | **MISSING** | **MISSING** | **HARD FAIL** |
| **M7. Core tasks failing budget** | `0 / 8` | **T3 (fix warning), T5 (`save` clipped), T6 (`Play` missing), T8 (no jump from Logs)** | Same | Same | Same | **HARD FAIL** |
| **M8. Details clipping above fold** | `0` sliced lines | **`details-need-1` sliced (`y=544..572` in `557` box); `ABOUT` 100% hidden** | Same | `0` (only when Overview closed!) | `Details` hijacks 37.5% of `Downloads`! | **HARD FAIL** |
| **M9. Truncated titles / column min** | `0` / Active ~750pt | `0` / Active `586pt` | **1 (`"Sort prev..."`) / Active crushed to `336.4pt`** | `0` / Active `586pt` | `0` | **HARD FAIL** |
| **M10. Palette dupes / Empty void** | `0` / Impossible | **`Open Logs` vs `Go to Logs`, `Open Downloads` vs `Go to Downloads`** | Same | Same | **`empty.png` reachable via `×`** | **HARD FAIL** |

---

## Part 3: Concrete Failures — Ranked Worst-First

### F1. `Save` and `Revert` Physically Clip Off the Right Edge of the Window (`M1`, `M2`)
- **Evidence:** `--tree` at `1440×880` (`classic.png`, `sorting.png`, `details-rich.png`, `lists.png`, `empty.png`).
  - `classic`: `save` rect is `[1376.8, 14.0, 65.8, 20.0]` → right edge `1442.5pt` (**clipped by 2.5pt even in the default scene**).
  - `sorting`: `"Sort"` widens to `"Sorting…"` (`87pt`), shoving `save` to `1414.0..1479.8pt` (**60% clipped off-screen**).
  - `details-rich` & `lists`: Closing Overview adds one 85pt tray chip (`Overview`), shoving `revert` off-screen by **23.9–35.8pt** and **`save` 100% off-screen (`x = 1467.9..1545.5pt`)**.
  - `empty`: Five tray icons shove `save` **62.3pt off-screen**.
- **Root cause:** 18–24 controls (navigation + filter + command icon + dynamic tray + 4 layout preset buttons + lock + undo/redo + sort/revert/save) share one non-wrapping 48px horizontal bar.

### F2. No Way to Play RimWorld — Missing Global Primary CTA (`M6`, `M7-T6`)
- **Evidence:** Every RimHub screenshot vs RimStack's top-right blue `Play` button.
- **Impact:** The #1 reason a player opens a mod manager—saving and launching RimWorld—is completely absent. Meanwhile, on `classic.png`, the highest-contrast visual elements on the entire screen are a **non-interactive green bar** (`Content: 72`) in Overview and a small blue `1.4` tag in Details. The UI has zero focal hierarchy.

### F3. Half the Mod Density + Giant Alphabet Blocks + Missing Version/Warning Data (`M3`)
- **Evidence:** `classic.png`, `mirrored.png`, `theme-light.png` vs RimStack benchmark.
- **Numbers:** RimHub shows only **14 full inactive mods** and **12 full active mods** at `1440×880` (vs RimStack's **34 inactive** and **15 active**).
- **Why it looks objectively worse:**
  1. Every row is a bloated `48pt` two-line block (`ROW = 48.0`), and category headers (`LOADERS 21`) are *also* forced to `48pt`.
  2. When mods have no preview image, RimHub paints 28 massive `40×40` colored initials squares (`AF`, `AW`, `BF`, `EF`, `EW`…) down both lists—visual noise that obscures mod names.
  3. Even with `40×40` tiles, real Steam Workshop `Preview.png` files are **16:9 landscape**, not 1:1 squares, so square thumbnails crop mod banners.
  4. Active rows omit **version**, **compatibility status**, and **warning state** entirely, and stack Author beneath Name instead of aligning it in a scannable column.

### F4. Permanent Docking Chrome Tax & Closable Single-Screen Apps (`M4`, `M10`)
- **Evidence:** `classic.png` (17.0% chrome), `sorting.png` (17.4% chrome), `logs.png` (14.8% chrome), `settings.png` (14.8% chrome), `empty.png` (100% void).
- **What's wrong:**
  - Every panel wears a `36pt` drag title bar (`:: icon Title count ⤢ ×`), 6pt outer dock padding, 6pt gaps, and 10pt rounded card frames—even on `Logs` and `Settings`, where dragging, maximizing, or closing the sole panel makes zero sense.
  - Clicking `×` on panels drops the user into `empty.png` (`"Every panel is closed — Drag one from the tray above, or pick a layout"`) while the tray collapses to 5 cryptic unlabeled icons (`📦 ☰ ℹ ⧉ ⊞`).
  - Meanwhile, the toolbar permanently dedicates ~300pt to `Classic | Mirrored | Review | Focus | 🔒` and the closed-panel tray—controls most users touch once a month.

### F5. `Overview` Panel Slices `Details` in Half & Buries 61 Problems (`M8`, `M7-T3`)
- **Evidence:** `classic.png` & `classic.json` (`panel-details` = `503pt` tall, `panel-overview` = `283pt` tall).
- **What breaks:**
  - Inside `Details`, the critical red dependency error `brrainz.harmony — not installed` (`details-need-1`, `y = 544..572`) is **physically sliced in half** at `y = 557`, and the entire `ABOUT` description (`y = 586`) is **100% hidden below the fold**.
  - Inside `Overview`, a decorative horizontal bar chart (`Load order by category`) eats ~180pt of prime real estate to tell you nothing actionable, leaving only **2 lines** at the bottom for `"61 things to look at"`. Those 61 items are ungrouped (mixing harmless version mismatches with real load-order errors), non-clickable, and have no `[Show]`, `[Ignore for 1.x]`, or `▲ ▼` stepping.

### F6. `Sort` Spawns a 4th Column That Crushes the Load Order (`M9`)
- **Evidence:** `sorting.png` & `sorting.json`.
- **Numbers:** Clicking `Sort` inserts `panel-sort` (`243.6pt` wide) between `Load order` and `Details`, crushing `panel-active` from `585.9pt` down to **`336.4pt`** and truncating the new panel's own title to **`"Sort prev..."`**. Meanwhile `Load order` shows 7 category headers and only 11 full mods, and `Save` clips 39.8pt off-screen.

### F7. Irrelevant Mods Controls Pollute `Downloads`, `Logs`, and `Settings` (`M2`)
- **Evidence:** `downloads.png`, `logs.png`, `settings.png`.
- **What's wrong:** On every non-Mods screen, the global top bar still renders `Filter mods` (230pt!), `Undo`, `Redo`, `Sort`, `Revert`, and `Save`.
  - On `logs.png`, there are literally **two filter boxes visible simultaneously** (`Filter mods` in the top bar and `Filter the log` inside the panel).
  - On `downloads.png`, `Details` sits open on the right occupying **37.5% of the screen (`540.4pt`)** showing `Vanilla Furniture 1` (an active mod from the Mods tab completely unrelated to the downloads queue!).

### F8. Controls Detached From Their Target Panel (`M5`)
- **Evidence:** `classic.json` & `sorting.json`.
- **Numbers:** `Undo`, `Redo`, `Sort`, `Revert`, and `Save` sit **488pt to 737pt** away from the `Load order` header (up to **898pt** during Sort)—hovering over `Details` instead of `Load order`. Conversely, `Inactive` has zero pane-local controls (no Sort-by-Category/Name/Date, no Inactive Filter menu, no Hide-to-rail toggle as RimStack has).

### F9. Confusing "Tabs vs Panels" Identity Split (`M10`)
- **Evidence:** `palette.png` and `lists.png`.
- **What's wrong:**
  - In `palette.png`, typing `"lo"` returns **`Open Logs` (Panels)** directly above **`Go to Logs` (Tabs)**, and **`Open Downloads` (Panels)** directly above **`Go to Downloads` (Tabs)**. Users should never have to decode the difference between "opening a panel in my current tab's dock" vs "switching to that tab".
  - In `lists.png`, `Lists` is rendered as a cramped 283pt bottom-right box *on the Mods tab* where the `Import` field is cut off at the bottom—even though `Lists` is *also* a top-level tab in the toolbar!

### F10. Keyboard & Search Ergonomics Regressions (`M7`, `M8`)
- **Evidence:** `rimhub/src/ui/mod.rs` (`on_key`), `classic.png`, `palette.png`.
- **What's wrong:**
  - `Ctrl+1..4` switches **layout presets** instead of **tabs/screens** (RimStack uses `Ctrl+1..8` for screens, matching browsers/editors).
  - `Filter mods` and the `⌘` palette icon sit side-by-side in the toolbar with no `Ctrl+F` / `Ctrl+K` hints; there is no way to tell that `Filter mods` filters both lists while `⌘` opens the command palette.
  - `Details` lacks RimStack's `About | Load order | Files` tabs, forcing all metadata, rules, requirements, and long descriptions into one undifferentiated vertical scroll.

### F11. `Logs` Screen Is Fast & Strong — But Disconnected From `Mods` (`M7-T8`)
- **Evidence:** `logs.png`.
- **What's good:** Fast 200k-line virtualized viewer, clear error grouping on the left, wrapped stack trace detail strip on the bottom—genuinely better engine work than RimStack.
- **What's missing:** Clicking `→ Royal Cooking 381` in an error group does not visibly offer "Jump to mod" / "Disable mod" / "Copy stack trace" in the detail strip, and the whole screen is needlessly wrapped in a closable dock card beneath a Mods toolbar.

### F12. `Settings` Stretches Full-Width Without a Reading Measure (`M4`, visual calm)
- **Evidence:** `settings.png`.
- **What's wrong:** The `Text size` (4 segments) and `Interface size` (5 segments) controls stretch across the entire **1,400pt** window width, making each segment 280–350pt wide and hard to scan as a single control, while the top-right still displays `Lock`, `Undo`, `Redo`, `Sort`, `Revert`, `Save`. Constraining Settings to a centered or left-aligned `~720pt` column and stripping the dock frame makes it immediately calm and intentional.
