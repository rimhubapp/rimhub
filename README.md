<h1 align="center">RimHub</h1>

<p align="center">
  <b>Your RimWorld mods, in one place.</b><br>
  A fast, native mod manager with a workspace you arrange yourself.
</p>

<p align="center">
  <img src="rimhub/screenshots/classic.png" alt="RimHub's Classic layout: inactive mods, the load order, details and an overview" width="860">
</p>

**RimHub lives in [`rimhub/`](rimhub/).** Start with its [README](rimhub/README.md): what it
does, how to try it, and how it keeps your `ModsConfig.xml` safe.

## This repository

| Path | What it is |
|---|---|
| [`rimhub/`](rimhub/) | **RimHub**: the app, in a Cargo workspace of its own. |
| [`crates/core/`](crates/core/) | The engine RimHub runs on: reading mods and their rules, sorting, saving. It comes from [RimStack](https://github.com/TheForgotten69/RimStack) and is kept in step with it. |
| [`crates/app/`](crates/app/) | RimStack's original app, kept as the reference for screens RimHub hasn't ported yet. It goes once RimHub catches up. |
| [`RIMSTACK.md`](RIMSTACK.md) | RimStack's own README, for the engine's background. |

## Contributing

RimHub is set up for people and coding agents alike. Read
[`rimhub/AGENTS.md`](rimhub/AGENTS.md) first, then pick a package from
[`rimhub/ROADMAP.md`](rimhub/ROADMAP.md).

## Credits and licence

RimHub is a fork of [RimStack](https://github.com/TheForgotten69/RimStack) by TheForgotten69,
and keeps its full history. Licensed under the [GPL-3.0](LICENSE), like RimStack. RimWorld is a
trademark of Ludeon Studios; RimHub is not affiliated with Ludeon.
