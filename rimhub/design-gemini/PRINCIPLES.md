# RimHub Design Principles

This document defines the **design logic** for RimHub—not spacing tokens or hex palettes, but the rules that decide *where* every control lives, *how much* information fits on screen, *when* customization chrome appears, and *what* gets visual priority.

RimHub is a desktop power tool for managing **300 to 2,000 RimWorld mods**. Every pixel of permanent chrome costs vertical mod rows or horizontal legibility. Every principle below has a one-line **Why** and a one-line **Test** that a human or automated review can check.

---

## 1. The Placement Hierarchy (Where Any Element Goes)

Every control belongs to exactly **one** tier. Never promote a lower-tier control into the global bar just because it is important to one screen.

| Tier | Scope | What Belongs Here | Never Put Here |
|---|---|---|---|
| **1. Global Top Bar** | True across every screen | App mark, active profile/list pill, screen navigation, global `Ctrl+K` finder, **Play** (global primary CTA), Settings trigger, Customize trigger | Screen-specific filters (`Filter mods`), load-order actions (`Sort`, `Revert`, `Save`, `Undo`/`Redo`), layout preset strips, closed-panel trays |
| **2. Per-Screen Bar** | Applies to the whole active screen | Screen-level mode switches or bulk context banners (e.g., Logs file picker/summary bar, Downloads paste/queue status) | Global navigation, unrelated screens' controls |
| **3. Per-Panel Header** | Acts on one specific pane | Pane title + count, pane-scoped actions (`Sort`, `Save`, `Undo`/`Redo`, `Warnings` on Active; `Order`, `Filter`, `Hide` on Inactive; `Clear finished` on Downloads) | Drag grips/maximize/close icons during normal locked use |
| **4. Contextual / Inline / On-Hover** | Acts on one item or state | Row quick-toggle / hover actions, inline version-mismatch banner (`153 mods do not list 1.7 [Show] [Ignore]`), selected-mod action row inside Details | Always-visible duplicate buttons repeated on every row |
| **5. Context / Overflow Menu** | Secondary or infrequent actions | `Revert to saved`, column visibility (`View`), export/import, bulk actions, open workshop/folder alternatives, layout presets | Primary workflow actions (`Play`, `Save`, `Sort`, `Activate`) |
| **6. Command Palette (`Ctrl+K`)** | Everything + fuzzy jump | Every valid `Action` in current state + fuzzy jump to any mod, list, or setting — **one canonical command per intent** | Duplicate verbs for the same destination (`Open Logs` *and* `Go to Logs`) |

- **Why:** Putting screen-local controls in the global bar guarantees overflow, dead buttons on other tabs, and long pointer travel away from the data they affect.
- **Test:** Switch to `Downloads`, `Logs`, and `Settings`; zero disabled or irrelevant controls from `Mods` remain visible in the top bar.

---

## 2. One Primary Action per Screen

Every screen has **one unmistakable primary CTA** visually elevated above all other controls, plus **one global goal** (`Play`) anchored top-right.

| Screen | Global Anchor (Top-Right) | Screen Primary Action | Secondary Actions (Quiet / Ghost) |
|---|---|---|---|
| **Mods** | **Play** (with blocker badge if errors exist) | **Save** (elevated *only* when unsaved changes > 0; otherwise neutral/quiet) | Sort, Undo/Redo, Revert (menu), Mod Swipe |
| **Downloads** | **Play** | **Download** (when valid links are queued in paste box) | Retry, Cancel, Clear finished |
| **Lists** | **Play** | **Save current list** / **Load selected list** | Rename, Export, Import, Delete |
| **Logs** | **Play** | **Open game log** (when empty) / **Jump to culprit mod** (when an error group is selected) | Filter, Copy trace, Sample log |
| **Saves** | **Play** | **Match load order to save** | Open save folder, Compare |
| **Settings** | **Play** | None (instant-apply preferences need no primary submit button) | Reset to defaults |

- **Why:** When everything is flat monochrome (or when a decorative chart has more contrast than the main action), the eye stalls and users hunt for what to click next.
- **Test:** Blur any screenshot to 8px Gaussian—the single highest-contrast interactive element on screen is either `Play` or that screen's active primary CTA, never a chart bar or metadata badge.

---

## 3. Information Density for a Mod Manager

A mod manager is an **operational table**, not a card gallery. Density is asymmetric by intent:

- **Inactive list = high-speed catalog:** Single-line rows (26–30pt height), tiny category glyph, name, and compact version/compatibility pill. No 40×40 thumbnails or letter blocks. Goal: **25–35 mods visible at once**.
- **Active load order = structured inspection table:** Compact rows (34–40pt height) with aligned columns (`#`, optional 16:9 preview thumbnail *only when an image exists*, Name, Author, Version/Compat, inline warning accent). Never render 2-letter placeholder squares (`AF`, `AW`, `BF`) as fake artwork.
- **Category headers stay slim:** A category divider should be visually lighter and shorter (24–28pt) than a data row, never a 48pt band that eats a full mod slot.
- **Details = readable editorial column:** Full column height, 16:9 hero preview (collapsed/omitted cleanly when no preview image exists rather than a giant colored initials box), metadata chips, action row, and tabbed sections (`About | Load order | Files`) so critical dependencies are never buried below the fold.

- **Why:** RimWorld players scan hundreds of mods per session; bloated two-line rows with fake letter tiles cut visible mods in half while hiding version and warning data needed to make decisions.
- **Test:** At 1440×880, at least **24 inactive mods** and **14 active mods** are fully visible above the fold, and active rows display `#`, Name, Author, and Version/Compat without opening Details.

---

## 4. Customisation (Docking) Coexists with a Calm Default

Docking is a **power feature**, not the permanent aesthetic of the app.

- **Locked and frameless by default:** Out of the box, RimHub looks like a cohesive, purpose-built app—hairline dividers, zero 6-dot drag grips, zero panel maximize/close buttons, zero closed-panel trays, zero preset strips in the top bar.
- **Layout editing is an explicit mode:** Clicking `Customize` (in the layout menu or `Ctrl+Shift+L`) enters **Layout Edit Mode**: a slim contextual bar appears (`Editing layout · [Classic] [Mirrored] [Review] [Focus] [Reset] · [Done]`), panel drag handles/close buttons/tray appear, and exiting (`Done` or `Esc`) locks the result and hides all layout chrome again.
- **Single-purpose screens don't wear dock chrome:** `Settings`, `Logs`, and `Downloads` render as clean full-canvas screens by default; they are never wrapped in closable/maximizable floating cards unless the user explicitly enters Customize mode to split them.
- **No dead-end empty voids:** The last remaining panel on a screen cannot be closed into an empty black canvas; closing it either resets to the default panel or keeps one anchor pane open.

- **Why:** Permanent docking chrome steals ~8–10% of screen area, clips the toolbar, and makes the app feel like an unconfigured developer sandbox instead of a finished tool.
- **Test:** In default unlocked/normal viewing, grep `--tree` for `-grip`, `-close`, `-maximize`, `tray-*`, and `preset-*`: count equals **0**.

---

## 5. Polymorphic Inspector Instead of Column Sprawl

Transient workflows (**Sort Preview**, **Problems List**, **Multi-Mod Bulk Actions**, **List Comparison**, **Load Order Overview**) share the **right-hand Inspector slot** (with a clear header + `Back / Close` breadcrumb) instead of spawning a 4th or 5th dock column or permanently slicing Details in half.

- Nothing selected → **Load Order Overview** (playable verdict, grouped health summary, quick actions).
- One mod selected → **Mod Details** (full height).
- Multiple mods selected → **Bulk Selection** (activate/deactivate/category/remove).
- `Sort` clicked → **Sort Preview** replaces the Inspector (keeping `Load Order` wide and readable, with inline move arrows `→ 14` on active rows and `Keep sort / Cancel` pinned at the top of the Inspector).
- `Warnings` clicked → **Problems List** replaces the Inspector (grouped, filterable, clickable to jump & fix).

- **Why:** Permanently stacking `Overview` under `Details` truncates Details mid-requirements, and spawning a 4th column for `Sort Preview` crushes `Load Order` to 336pt and truncates panel titles (`"Sort prev..."`).
- **Test:** Triggering `Sort` or inspecting `Warnings` keeps the visible column count `<= 3` and `panel-active` width `>= 460pt` at 1440×880.

---

## 6. How Warnings and Problems Surface

Treat player attention as finite. Never dump 61 ungrouped warnings into a 2-line footnote.

1. **Collapse systemic noise into one actionable banner:** If ≥3 active mods fail only the game-version check, collapse them into one dismissible inline banner above the load order: `⚠ 153 mods do not list RimWorld 1.7 [Show] [Ignore for 1.7]`.
2. **Separate blockers from advisories:** Missing dependencies, circular rules, duplicates, and wrong load order (red/amber) appear as a clickable pill in the Active header (`3 errors · 4 warnings`) paired with `▲ ▼` steppers that jump directly to each offending row.
3. **Inline row indicators:** Offending rows carry a quiet left accent stripe + compact pill (`1.6`, `Missing Harmony`) right in the list—so you see problems while scrolling, not only in a distant panel.
4. **Always pair a warning with a fix:** Clicking a problem selects the mod and offers the direct resolution (`Activate Harmony`, `Download from Workshop`, `Sort`, `Ignore for 1.7`).

- **Why:** Mixing 58 harmless version mismatches with 3 crash-causing missing dependencies causes alert fatigue and hides the real blockers.
- **Test:** With 50+ version mismatches and 2 missing dependencies active, a user can isolate and act on the 2 missing dependencies in **<= 2 clicks** without scrolling an Overview panel.

---

## 7. Empty, Loading, and Error States

Every non-happy-path state answers three questions in plain language: **What happened**, **Why**, and **What to click next**.

- **Empty states** always include a direct primary action (`Open game log`, `Paste links to download`, `Clear filter`, `Restore default layout`)—never passive instructions pointing to unlabeled icons (`"Drag one from the tray above"`).
- **Disabled controls** explain why in a tooltip or inline caption, and **mode-unavailable controls** (e.g., `Save` in demo/made-up mode) either show a subtle demo banner once instead of repeating `(made-up mods are never saved)` in the status bar, or stay visibly distinct from broken states.
- **Loading / background work** never blocks input and surfaces locally (inline spinner on the saving/sorting button or download row) plus one quiet global activity indicator in the status bar for long jobs.
- **Errors** appear inline at the source of failure (e.g., failed download row with `Retry`, missing mods banner on loaded list with `Download missing`), never only as an ephemeral status-bar string that disappears on the next click.

- **Why:** Passive empty states and transient status-bar notices leave users guessing whether an action failed or what to do next.
- **Test:** Every empty or error scene in `--tree` contains at least one enabled `role="button"` recovery action within the affected region.

---

## 8. Keyboard Reach & Command Clarity

A RimWorld modder should be able to find, toggle, sort, save, and launch without lifting their hands off the keyboard.

- **Global chords stay sacred:** `Ctrl+K` (Command Palette / global find), `Ctrl+S` (Save), `Ctrl+Z` / `Ctrl+Shift+Z` (Undo/Redo), `Ctrl+F` (focus current screen's filter), `Ctrl+1..6` (switch screens—*not* layout presets!), `F1` or `?` (shortcuts sheet).
- **Scoped list navigation:** `↑`/`↓` move selection, `Enter` or `Space` toggles active/inactive, `Alt+↑`/`Alt+↓` nudges load order position, `←`/`→` switches between Inactive and Active lists (or skips/adds when Mod Swipe is active), `Esc` clears filter or closes overlays/transient inspector modes.
- **One intent = one command in `Ctrl+K`:** Typing `"logs"` shows `Go to Logs` (switches screen) and—only if Customize mode or split-view is explicitly requested—`Split Logs beside current view`, never two confusingly named peers (`Open Logs` vs `Go to Logs`).

- **Why:** Reassigning `Ctrl+1..4` to layout presets breaks universal desktop tab-switching muscle memory, and ambiguous palette verbs force users to guess internal architecture.
- **Test:** Complete all 8 core workflows (activate, find, fix warning, reorder, save, play, download, read log error) using keyboard only, with zero duplicate top-5 matches in `Ctrl+K` for screen names.
