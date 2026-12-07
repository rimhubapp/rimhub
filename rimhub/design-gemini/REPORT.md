# RimHub Design Review — Final Report

**Bottom line:** RimHub's engine work (Rune GPU rendering, 200k-line virtualized `Logs`, structured `Downloads`, `Ctrl+K` palette, `--tree`/`--actions` testability) is genuinely impressive—but its UI currently feels and functions worse than RimStack because **the docking framework has become the UI**. Permanent panel chrome, a 20-item overflowing toolbar, bloated 48px letter-tile rows, a Details-slicing Overview chart, and a missing `Play` button make simple daily workflows harder and noisier than RimStack.

Fixing RimHub does **not** require dropping docking or cloning RimStack pixel-for-pixel. It requires enforcing strict placement logic (`PRINCIPLES.md`), validating every screen against automated `--tree` thresholds (`AUDIT.md`), and adopting a calm, frameless default layout (`LAYOUTS.md`).

---

## Top 10 Changes Ranked by Impact

1. **Declutter the global top bar & fix right-edge clipping** *(Eliminates F1, F7, F8)*
   - Move `Filter mods`, `Undo`, `Redo`, `Sort`, `Revert`, and `Save` out of the global toolbar and onto the `Mods` screen (`Load Order` pane header).
   - Remove the layout preset strip (`Classic | Mirrored | Review | Focus`), `Lock`, and closed-panel tray from the permanent toolbar into a single `⊞` Layout menu / `Customize` mode.
   - **Payoff:** Zero clipped buttons (`save` currently clips `+2.5pt` in `classic` and `+105.5pt` off-screen in `lists`); zero irrelevant Mods buttons on `Downloads`, `Logs`, and `Settings`; cuts `Sort`/`Save` pointer travel from `592–898pt` to `< 180pt`.

2. **Add the global `▶ Play` primary CTA top-right** *(Eliminates F2)*
   - Anchor one unmistakably styled `Play` button top-right across all screens, with a compact blocker count badge when active load-order errors exist.
   - **Payoff:** Restores the app's #1 purpose and creates clear visual hierarchy on every screen.

3. **Make docking an explicit `Customize` mode — locked & frameless by default** *(Eliminates F4, F10)*
   - Hide panel drag grips (`::`), maximize (`⤢`), close (`×`), closed-panel tray, and 6px rounded card gutters in normal use; replace with crisp `1px` hairlines.
   - Strip dock cards completely from single-task screens (`Logs`, `Settings`, `Downloads`), and forbid closing the last panel into `empty.png`.
   - **Payoff:** Cuts chrome ratio from `17.0–17.4%` down to `~10%`, immediately removing the "unconfigured IDE" feel while keeping 100% of RimHub's docking power one click away (`⊞ Customize` / `Ctrl+Shift+L`).

4. **Redesign list rows for mod-manager density & kill the alphabet blocks** *(Eliminates F3)*
   - `Inactive`: Single-line `26–28pt` rows with tiny category glyph, name, and compact version pill (**26+ mods visible** vs `14` today).
   - `Active`: `36–38pt` structured table rows (`#`, 16:9 preview *only when a real image exists*, Name, Author column, Version/Compat badge, inline warning tint). Slim `24–28pt` category headers instead of `48pt` blocks.
   - **Payoff:** Roughly doubles scannable mods above the fold, eliminates the wall of fake `AF`/`AW`/`BF` letter tiles, and surfaces version & compatibility data right where decisions happen.

5. **Replace the permanent `Overview` split with a full-height polymorphic `Inspector`** *(Eliminates F5, F6)*
   - Give `Details` the full right column height with `About | Load Order | Files` tabs so `NEEDS` (`brrainz.harmony`) is never sliced in half and `ABOUT` is immediately readable.
   - Route **Overview**, **Sort Preview**, **Problems List**, and **Bulk Selection** into that same Inspector slot (with a crisp header + `Back` / `Keep sort · Cancel`) instead of permanently splitting Details or spawning a 4th column (`"Sort prev..."` crushing `Load Order` to `336pt`).
   - **Payoff:** Zero sliced requirements, zero 4-column crushes during Sort, and `Overview`'s rainbow category chart stops stealing visual focus.

6. **Triage warnings like RimStack: collapse version noise, surface blockers inline** *(Eliminates F5, T3)*
   - Collapse ≥3 version-only warnings into one dismissible inline banner above `Load Order`: `⚠ N mods do not list RimWorld 1.x [Show] [Ignore for 1.x]`.
   - Put real error/warning count + `▲ ▼` steppers directly in the `Load Order` header, paired with inline row accents and direct fix buttons in the Inspector.
   - **Payoff:** Players isolate real crash-causing dependency/order errors in `<= 2` clicks instead of hunting through `"61 things to look at"`.

7. **Decouple `Downloads`, `Lists`, `Logs`, and `Settings` from Mods clutter** *(Eliminates F7, F9, F12)*
   - Remove the unrelated `Details` pane (`Vanilla Furniture 1`) from `Downloads` by default; give `Downloads` a clean Paste + Queue layout with `Download N new` as its sole primary CTA.
   - Make `Lists` a quick top-bar `List: <name> ▾` profile popover *plus* a proper full-canvas `Lists` screen (never a cramped 283pt box under `Details`).
   - Give `Settings` a `720pt` max-width reading measure so segmented controls stop stretching across `1,400pt`.

8. **Fix `Ctrl+K` palette disambiguation and restore standard keyboard shortcuts** *(Eliminates F9, F10)*
   - Eliminate duplicate `Open Logs` (Panel) vs `Go to Logs` (Tab) entries in `Ctrl+K`—one canonical verb per screen; keep split-panel actions secondary (`Split Logs beside current view`).
   - Bind `Ctrl+1..N` to **screens** (matching RimStack, browsers, and editors) instead of layout presets; bind `Ctrl+F` to the current screen's filter.

9. **Bridge `Logs` directly back to `Mods`** *(Eliminates F11)*
   - RimHub's 200k-line `Logs` viewer is already its standout technical feature. Add **`Show in Mods`** and **`Copy trace`** actions directly on the selected error group's detail strip so finding a crashing mod closes the loop in 1 click.

10. **Gate UI changes in CI with the automated `--tree` rubric** *(Prevents regressions)*
    - Turn `AUDIT.md`'s top hard checks (`M1` zero toolbar overflow at `1280×720` and `1440×880`, `M2` zero screen-irrelevant toolbar items, `M3` `>= 22` inactive / `>= 14` active rows, `M4` `<= 11.5%` chrome, `M8` zero sliced `details-need-*`, `M9` zero truncated panel titles) into headless assertions inside `src/ui_tests.rs`.

---

## Recommended Default

- **Layout:** **Option A — "Refined Workbench"** (3 frameless hairline columns: compact `Inactive` w/ collapse-to-rail | table-structured `Load Order` w/ inline controls & warning triage | full-height polymorphic `Inspector`), with **Option C** as the built-in `Focus` preset, and **docking hidden behind `⊞ Customize` mode**.
  - *Caveat:* If RimHub plans to port all 8 RimStack tabs + a News/Hub feed soon, switch the shell navigation immediately to **Option B's 52pt left icon rail** so the top bar never crowds again.
- **Visual Direction:** **Direction 1 — "Warm Obsidian / Linear Precision"** — preserve RimHub's distinctive warm charcoal/paper tone (its biggest aesthetic advantage over RimStack's colder blue-slate), drop the floating rounded dock cards for edge-to-edge `1px` hairlines, drop the 2-letter placeholder blocks, and reserve saturated accent color strictly for `Play`, active primary CTAs, and real warnings.

---

## Decisions the Owner Must Make

1. **Top Tabs vs Left Rail (Option A vs Option B)?**
   - Will RimHub stay at ~4–5 core screens (pick **Option A** top tabs), or port all 8 RimStack screens + a Hub/News feed (pick **Option B** 52pt left rail)?
2. **How visible should docking be?**
   - **Recommended:** Hidden behind explicit `⊞ Customize` mode (calm by default, zero grips/close buttons until editing).
   - **Alternative:** Always-unlocked dock (requires keeping minimal hover-only grips, at the cost of higher visual complexity).
3. **Where do transient views (`Sort Preview`, `Problems`) live?**
   - **Option A (Recommended):** Replace the right-hand `Inspector` (keeps 3 columns and full list height; `Details` returns when done).
   - **Option D:** Collapsible bottom drawer (keeps `Details` visible alongside `Sort Preview` / `Problems`, at the cost of 4–5 fewer visible rows while open).
4. **Where does `Lists` (Profiles) live?**
   - **Recommended:** Top-left `List: <name> ▾` popover for instant switching + full `Lists` screen for import/export/diff (removes the `Lists` split-panel clutter).
   - **Alternative:** Keep `Lists` as a top-level tab only (no top-bar profile indicator).
5. **Visual identity: Warm RimHub vs Cool RimStack continuity?**
   - **Direction 1 (Recommended):** Keep RimHub's warm obsidian/paper palette with edge-to-edge hairlines and one vivid `Play` accent.
   - **Direction 2:** Default to cool slate-navy (RimStack Midnight) for zero-friction familiarity.
6. **Active-row preview thumbnails:**
   - **Recommended:** Compact `16:9` real Workshop thumbnails (matching Steam's actual `Preview.png` aspect ratio) with a clean `16px` glyph fallback when absent—never `40×40` colored initials squares.
   - **Alternative:** Text-only table rows by default with previews optional via `View ▾` (maximizes vertical density to 20+ active rows).
