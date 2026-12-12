---
name: performance
when: The player complains about lag, low FPS, slow game speed (TPS), long load times, stutter, or asks which mods slow the game.
---
# Performance

First work out which kind of slowness it is. The causes differ.

## Which kind?
- **Low FPS** (the picture is choppy, the game speed is fine) - the cost is drawing: many things
  on screen, large textures, heavy UI or overlay mods, graphics settings.
- **Low TPS / slow game** (the clock crawls at fast speeds, even if the picture is smooth) - the
  cost is simulation: pawns, pathing, things that tick, mods that patch tick code.
- **Slow loading** (the start of the game or loading a save takes minutes) - the cost is reading
  and building: textures, defs, XML patches, mod assemblies.
- **Stutters at intervals** - garbage collection, autosaves, or one mod doing periodic work.
- **Gets worse over a long play** - a growing colony, many items on the map, or a leak. Compare
  with a fresh map.

Ask which one, whether it began with a change, and how big the colony is. Check `log_errors`
first: an error repeating every tick is a common cause of a slow game (see `debugging-errors`).

## Usual causes
- Errors repeating every tick or frame: each exception costs time and spams the log.
- Many mods that patch tick or draw code. Each is small; together they add up.
- Large colonies: pawn count, animals, and thousands of items, plants and filth on the map.
- Pathing: big maps, many pawns, and mods that add many doors or regions.
- Heavy UI or overlay mods that redraw every frame.
- Many large textures and content mods (mostly loading time and memory).
- Not enough memory: stutter or crashes when the system starts swapping.
- A high game speed on a large colony.

## Load time
- Load time comes from how many defs, patches, textures and assemblies the game builds. More
  mods means a longer start. A big list taking minutes is normal.
- RimHub's **Load order** can show a **Load** column when it knows load times. They come from
  the Loading Progress mod, which wrote them at the game's last start. An inactive mod has none,
  and with no data at all there is no column. Sorting by it starts with the slowest. If the
  column is missing, say so; the player would need that mod active for one start to measure.
- Use the column to point at the few slowest mods. A slow mod is not a broken one; it may just
  be big.
- The **Textures** screen shows textures two mods both ship, and each mod's DDS files. DDS loads
  faster and uses less memory than PNG. Do not tell the player to convert files unless asked.

## Finding the cause
1. Look at the log for repeating errors first.
2. Compare with a fresh colony with the same mods: slow there too means mods; slow only in the
   big save means colony size.
3. If the player has a performance analyzer mod, ask them to read its report (it ranks mods by
   time spent). Do not recommend a specific one unless you saw it in their list.
4. RimWorld's dev mode has performance and tick tools; the player can enable dev mode in the
   options. Ask which methods use the most time.
5. If nothing stands out, a hunt (`propose_hunt`) finds the culprit by bisecting. Say it takes
   several restarts.

## What to suggest
- Fix errors first; then reduce big colony sources (items, animals) if relevant.
- Disable one suspect at a time (`propose_activation`) and have the player compare.
- Be honest: some slowness is just the size of the list, and the only fix is a smaller list.
- Do not promise a number. Do not call any mod "bad" without evidence from their own log or
  profiler.
