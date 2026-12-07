# Working on RimHub

This is for anyone changing RimHub: people, coding agents and subagents. Read it before your
first change. [ARCHITECTURE.md](ARCHITECTURE.md) explains how the code fits together;
[ROADMAP.md](ROADMAP.md) lists the work, packaged so it can be picked up independently.

## Setup

```sh
cd rimhub            # its own Cargo workspace; run cargo from here, not the repo root
cargo build          # first build ~2 min (Rune + wgpu); after that ~10 s
cargo test
cargo clippy --all-targets
cargo fmt
```

Rust stable. Windows uses the MSVC toolchain (rustup's default). RimHub never needs network
access at runtime.

## The verify loop: do this for every change

You can see and drive the whole app without a display. Debug builds always have these flags;
release builds need `--features tooling`.

```sh
B=target/debug/rimhub                                   # rimhub.exe on Windows
$B --describe                                           # state + every action, as JSON
$B --snap out.png --scene classic --settle              # PNG of a named scene (see SCENES)
$B --tree tree.json --scene sorting --settle            # every element's rect, style, a11y node
$B --actions '[{"do":"sort"}]' --snap out.png --settle  # render the result of an intent
$B --actions @examples/review-session.json --describe
```

1. **Before:** run `--describe`, and `--snap` the scene you're touching, so you know the start.
2. **Change** the code.
3. **Reproduce** with `--actions` or a scene. Add a scene to `SCENES` in `src/main.rs` for any new
   state worth seeing.
4. **Look:** open the PNG. Check text isn't clipped, nothing overlaps, and it reads in RimHub's
   dark palette (for colour changes, in the `theme-light` and `theme-contrast` scenes too). For
   layout claims, assert on `--tree` rects by key.
5. **Test:** behaviour goes in `src/app.rs` tests (through `Action`), list logic in
   `src/model.rs`, anything pointer-driven in `src/ui_tests.rs`.
6. **Gate:** `cargo fmt && cargo clippy --all-targets && cargo test`, all clean.

Don't report a UI change as done without step 4. Don't report anything as done without step 6.

## Rules

**State and actions**
- Every state change is an `Action` handled in `App::run`. To add a feature, add the variant,
  handle it, wire the UI to `act(s, Action::…)`, add an example to `--describe`'s `actions`
  list, and test it through `App::apply`.
- Actions name mods by shown name, package ID or `#uid`. Inside the app, carry `uid`s.
- A failed action returns `Err` with a sentence a player would understand. It ends up in the
  status bar.

**UI**
- Every interactive element has a stable `.key(…)`, a `.role(…)`, and a `.label(…)` or visible
  text. Follow the scheme `panel-<p>`, `panel-<p>-grip|close|maximize`, `tray-<p>`, `mod-<uid>`,
  `<panel>-<thing>`. Tests, `--tree`, scripts and screen readers all rely on them.
- Colours come from `ui::kit()` tokens and `panels::hue(category)`. Don't hard-code colours in
  panels.
- `.wrap()` wraps *text*; a row of chips or buttons that should flow onto a second line needs
  `.flex_wrap()`. Check narrow panels in your snaps: clipped badges are the usual sign.
- Long lists use `virtual_rows` and change `virtual_rows_version` when their rows change.
- New panels: add a `Panel` variant (title, key, blurb), a body in `ui/panels.rs`, and a place in
  at least one `Preset` or the tray.

**Safety**
- RimHub writes only `ModsConfig.xml` (through `game::Saving`, i.e. `modsconfig::write`, which keeps
  backups and refuses outside changes) and its own files under `brand::FOLDER`. Anything else
  that writes into the game's or the user's folders needs its own reviewed package and an undo.
- Tests never touch the real game. Saving tests use a throwaway `ModsConfig.xml` in the temp dir
  (see `saveable` in `src/app.rs`).
- Headless runs never read or write the user's saved layout.
- Never put a user's real mod list, paths or names in screenshots, tests or commits. Use the
  made-up mods (the default) for anything that's kept.

**Performance**
- No file or network I/O on the UI thread: use a thread plus `App::waker` (see `App::save` and
  `App::poll`), or `rune::task`. Layout writes go through `layout::save_in_background`.
- Bound every cache by count and bytes.

**Dependencies**
- Rune is pinned to one `dev` rev in `Cargo.toml`, and every `[patch.crates-io]` line uses that
  same rev. Bump them all together, rebuild, run the verify loop, and note the rev in the commit.
- `rimstack-core` is shared with the gpui app. Prefer using it as-is. If it must change, keep the
  change small and in its style, and run `cargo test -p rimstack-core` from the repo root too.
- The app's name lives only in `src/brand.rs`.

**Upstream (RimStack)**
- `crates/core` comes from [RimStack](https://github.com/TheForgotten69/RimStack). Pull its
  engine fixes with `git fetch upstream && git merge upstream/main` (remote `upstream` =
  `https://github.com/TheForgotten69/RimStack`). Then run `cargo test -p rimstack-core` from the
  root and the full gate in `rimhub/`.
- RimStack's release, website and package workflows aren't in this repo, so a merge that brings
  them back needs them deleted again. Keep `RIMSTACK.md`, not upstream's `README.md`.
- A core fix that's good for RimStack too is worth offering upstream as a pull request.

**Style**
- Rust 2024, `cargo fmt`, clippy clean, `#![forbid(unsafe_code)]`.
- Comments say *why*, in plain sentences, as the existing code does. Keep files under about 800
  lines: split a panel's body into its own module under `src/ui/` before it grows past that.
- Commit messages: imperative summary line, then the why.

## Subagents

Project subagents live in `.claude/agents/` (Claude Code picks them up when started in
`rimhub/`):

| Agent | Use it to |
|---|---|
| `rimhub-builder` | Implement one ROADMAP package or a well-defined change, end to end, including the verify loop. |
| `rimhub-verifier` | Independently check a change: gates, scenes, screenshots, against the rules here. Read-only. |
| `rimhub-reviewer` | Review a diff for bugs and rule breaks before it merges. Read-only. |
| `rimhub-porter` | Study a gpui screen in `crates/app` and write a port plan (behaviour, core APIs, actions, keys). |

Parallel work: give each `rimhub-builder` its own ROADMAP package and its own worktree. Packages
1–5 touch separate panels. They share `app.rs` (`Action`), `layout.rs` (`Panel`) and
`ui/panels.rs` (the panel match), so keep additions there to new variants and arms, and expect
small merges. Run `rimhub-verifier` on each result before merging.
