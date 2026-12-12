---
name: triage
when: The player reports a general problem (crash, freeze, red errors, slow, "something is broken") and you need a step-by-step method.
---
# Triage method

Goal: find the smallest change that fixes the problem, with the player in control.

## 1. Get facts
- Call `state`, `problems` and `log_errors` before asking questions. Only ask for what they
  cannot give you.
- If there is no log yet: ask the player to start the game with the current mod list, reproduce
  the problem, quit, and open RimHub's **Logs** screen. The log is replaced each launch.
- Ask: what exactly happens, when (start, load, a specific action), what changed recently
  (new mod, update, new save), game version, and which DLCs.

## 2. Read the log
- Use `reading-player-log` to separate noise from real errors.
- Find the first real error, not the loudest. Cascades follow the first.
- Identify the probable mod from traces, def paths and namespaces. State your confidence.

## 3. Reproduce
- Does it happen on startup, on a new map, or only in one save? A new game with the same mods
  separates mod problems from save problems.
- Does it happen every time? Intermittent errors are hard; prefer a hunt over guessing.

## 4. Decide
- Clear cause (missing dependency, wrong order, duplicate): fix that one thing.
  - Order: `propose_sort`, or `propose_order` for a single justified move.
  - Missing or extra mods: `propose_activation`.
  - A def-level fix: `propose_patch` (read `xml-patching`); the player approves it and can undo it.
- Unclear cause or several suspects: `propose_hunt` (a bisect of the active mods). Explain that
  it takes several restarts and the player does the testing.

## 5. One change at a time
- Propose one change, wait for the result, then continue. Several simultaneous changes hide
  which one worked.
- Do not disable many mods "to be safe"; keep the player's list as intact as possible.
- Respect dependencies: a change may pull in or drop other mods; say which.

## 6. Finish with an action the player controls
After the player approves a proposal, tell them to **Save** in RimHub (it keeps a backup and a
take-back), then launch the game and check. If the same error remains, go back to step 2 with
the new log. Do not claim the problem is fixed until the player reports it.

## Good habits
- Say what you looked at (for example "I checked the log errors and the load order").
- Lead with the answer, then the evidence, then the next step.
- Admit uncertainty. "I can't tell from this log; a hunt will find it" is a good answer.
- Removing a mod from an existing save can cause errors on load; suggest backing up the save
  first when the advice involves removing a mod.
- Do not recommend reinstalling the game or deleting config folders unless evidence points there.
- If the problem is outside mods (graphics driver, disk full, Steam), say so and stop.
