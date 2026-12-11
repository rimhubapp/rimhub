//! The pieces Details is made of beyond the mod's identity: small cards (a heading, little
//! chrome), the facts grid, the version warning, the Latest changes card, and the extra
//! sections of the Load order and Files tabs. Calm on purpose: muted labels, one hairline.

use crate::app::{Action, App};
use crate::facts::Read;
use crate::info::{Info, date};
use crate::language::{put, tr};
use crate::model::{Claim, Level, Verdict};
use crate::tr;
use rimstack_core::mods::list::{Category, Mod};
use rune::{El, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit};

use super::panels::hue;
use super::{act, icons, lucide};

/// A card: a small heading (with something at its end, when there is), then its body.
pub fn card(key: &str, title: &str, end: Option<El>, body: El, k: &Kit) -> El {
    col()
        .key(key.to_owned())
        .role("group")
        .label(title.to_owned())
        .w_full()
        .padding(10.0)
        .gap(8.0)
        .radius(8.0)
        .border(1.0, k.c.border_weak)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(title.to_owned())
                        .font(k.ty.small_medium)
                        .color(k.c.text_muted)
                        .grow(1.0)
                        .truncate(),
                )
                .children(end),
        )
        .child(body)
}

/// A group title inside a tab.
pub fn group(title: &str, k: &Kit) -> El {
    text(title.to_owned())
        .font(k.ty.small_medium)
        .color(k.c.text_muted)
        .pt(4.0)
}

fn line(key: &str, label: &str, value: El, k: &Kit) -> El {
    labelled(key, label, value.shrink().min_w(0.0), k)
}

fn labelled(key: &str, label: &str, value: El, k: &Kit) -> El {
    row()
        .key(key.to_owned())
        .w_full()
        .gap(12.0)
        .child(
            text(label.to_owned())
                .font(k.ty.small)
                .color(k.c.text_muted)
                .w(84.0)
                .wrap(),
        )
        .child(value)
}

/// A fact, in its label's size so the two share a baseline.
fn value(said: String, k: &Kit) -> El {
    super::links::plain(said, k.ty.small, k.c.text_base, k)
}

/// Contains, Code, Load time and Filed under: a compact grid, what a mod has no value for left out.
pub fn facts(s: &App, uid: u32, m: &Mod, read: Option<&Read>, k: &Kit) -> El {
    let mut grid = col().key("details-facts-grid").w_full().gap(6.0);
    if let Some(read) = read {
        let contains = put(&read.contains);
        for (key, label, said) in [
            ("fact-contains", tr("Contains"), contains),
            (
                "fact-code",
                tr("Code"),
                read.code.iter().map(put).collect::<Vec<_>>().join("; "),
            ),
            ("fact-load-time", tr("Load time"), read.load_time.clone()),
        ] {
            if !said.is_empty() {
                grid = grid.child(line(key, label, value(said, k), k));
            }
        }
    }
    let chosen = s.mod_colour(m);
    let filed = chosen.unwrap_or(m.category);
    let c = hue(filed);
    let name = if chosen.is_some() {
        tr!("{} (chosen)", tr(filed.label()))
    } else {
        tr(filed.label()).to_owned()
    };
    let open = s.facts.filing;
    let change = Button::new(if open { tr("Done") } else { tr("Change") })
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut App| act(s, Action::DetailsFiling { open: !open }))
        .build(k)
        .key("fact-filed-change")
        .help(tr(
            "RimHub files a mod by how other mods relate to it, what its folders hold and what its code does. A category chosen here is used instead.",
        ));
    grid = grid.child(
        labelled(
            "fact-filed",
            tr("Filed under"),
            row()
                .grow(1.0)
                .min_w(140.0)
                .gap(6.0)
                .center_y()
                .child(icon(icons::category(filed), 13.0).color(c))
                .child(
                    text(name)
                        .font(k.ty.small)
                        .color(k.c.text_base)
                        .grow(1.0)
                        .truncate(),
                )
                .child(change),
            k,
        )
        // Beside a button, the label sits at its middle. In a narrow panel the name and the
        // button go under the label rather than being squeezed away.
        .center_y()
        .flex_wrap(),
    );
    if open {
        let target = format!("#{uid}");
        let mut choices = row()
            .key("fact-filed-choices")
            .role("group")
            .label(tr("Filed under"))
            .w_full()
            .gap(4.0)
            .flex_wrap();
        for category in Category::ALL.into_iter().filter(|c| *c != Category::Game) {
            let target = target.clone();
            choices = choices.child(
                Button::new(tr(category.label()))
                    .variant(if chosen == Some(category) {
                        ButtonVariant::Submit
                    } else {
                        ButtonVariant::Neutral
                    })
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::ModColour {
                                name: target.clone(),
                                colour: Some(category.key().into()),
                            },
                        )
                    })
                    .build(k)
                    .key(format!("fact-file-{}", category.key())),
            );
        }
        if chosen.is_some() {
            choices = choices.child(
                Button::new(tr("Choose for me"))
                    .variant(ButtonVariant::GhostMuted)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut App| {
                        act(
                            s,
                            Action::ModColour {
                                name: target.clone(),
                                colour: None,
                            },
                        )
                    })
                    .build(k)
                    .key("fact-file-automatic"),
            );
        }
        grid = grid.child(choices);
    }
    card("details-facts", tr("Facts"), None, grid, k)
}

/// The colour a player figure's verdict has.
pub fn verdict_tone(v: Verdict, k: &Kit) -> rune::Color {
    match v {
        Verdict::Good => k.c.success.fg,
        Verdict::Mixed => k.c.warning.fg,
        Verdict::Bad => k.c.danger.fg,
    }
}

fn players_summary(claim: &Claim<'_>, game: &str) -> Option<String> {
    let figure = claim.figure?.figure;
    let percent = figure.percent();
    Some(match claim.level {
        Level::Lists if percent < crate::model::LISTED_BUT_LOW => tr!(
            "Only {}% of players ({}/{}) say it works on RimWorld {}",
            percent,
            figure.yes,
            figure.total,
            game
        ),
        Level::Players if Verdict::of(figure) == Verdict::Bad => tr!(
            "Broken for {}% of players ({}/{}) on RimWorld {}",
            100 - percent,
            figure.total - figure.yes,
            figure.total,
            game
        ),
        _ => tr!(
            "Considered working by {}% of players ({}/{}) on RimWorld {}",
            percent,
            figure.yes,
            figure.total,
            game
        ),
    })
}

fn players_basis(selected: crate::players::Selected<'_>) -> String {
    use crate::players::Basis;
    let date = selected.date;
    match selected.basis {
        Basis::Version(version) => tr!("Mod version {}, as of {}", version, date),
        Basis::Recent(days) => tr!("Recent answers ({}-day window), as of {}", days, date),
        Basis::Overall => tr!("Before its latest update, as of {}", date),
    }
}

/// The row's pill for what players say: the share, coloured by the figure, with the figure in
/// its help text. Nothing when players have no say for this mod.
pub fn players_pill(uid: u32, claim: &Claim<'_>, game: &str, k: &Kit) -> Option<El> {
    let (figure, verdict) = claim.pill()?;
    let tone = verdict_tone(verdict, k);
    Some(
        el().key(format!("mod-{uid}-players"))
            .px(5.0)
            .py(1.0)
            .radius(4.0)
            .fill(tone.alpha(0.15))
            .border(1.0, tone.alpha(0.32))
            .child(
                text(format!("{}%", figure.percent()))
                    .font(k.ty.text_xsmall_medium)
                    .color(tone),
            )
            .help(players_summary(claim, game)?)
            .help_row(players_basis(claim.figure?)),
    )
}

/// Details' account of whether the mod works on this game version: one line per source, shown
/// when any source has something to say.
pub fn players_card(s: &App, m: &Mod, k: &Kit) -> Option<El> {
    let game = s.mods.current_game();
    let claim = s.mods.version_claim(m);
    let heard = s.mods.has_players();
    if claim.figure.is_none() && !heard && !claim.on_list && !claim.marked {
        return None;
    }
    let line =
        |text_: String, tone: rune::Color| text(text_).font(k.ty.ui).color(tone).wrap().w_full();
    let mut body = col().w_full().gap(6.0);
    if heard || claim.figure.is_some() {
        if let (Some(selected), Some(summary)) = (claim.figure, players_summary(&claim, &game)) {
            body = body
                .child(line(summary, verdict_tone(Verdict::of(selected.figure), k)))
                .child(line(players_basis(selected), k.c.text_muted).key("details-players-basis"));
        } else {
            body = body.child(line(
                tr("Players: not enough answers yet").into(),
                k.c.text_muted,
            ));
        }
    }
    if claim.on_list {
        body = body.child(line(
            tr("Works-on list: says it works").into(),
            k.c.text_base,
        ));
    }
    if claim.marked {
        body = body.child(line(tr("You: marked as working").into(), k.c.text_base));
    }
    Some(card(
        "details-players",
        &tr!("Works on RimWorld {}?", game),
        None,
        body,
        k,
    ))
}

/// The game version warning of the mod, with what to do about it; nothing when it has none.
pub fn version_card(s: &App, uid: u32, m: &Mod, k: &Kit) -> Option<El> {
    let game = s.mods.current_game();
    let hidden = s.settings.prefs.hides_advisories(&game);
    let warned = s.mods.is_advisory(m) && !hidden;
    let set_aside = s.version_ok(uid);
    if !warned && !set_aside {
        return None;
    }
    let target = format!("#{uid}");
    let mut body = col().w_full().gap(8.0);
    let mut actions = row().w_full().gap(6.0).flex_wrap();
    if warned {
        body = body.child(
            text(tr!(
                "Lists RimWorld {} at most: not confirmed on {}",
                m.latest_game.clone(),
                game.clone()
            ))
            .font(k.ty.ui)
            .color(k.c.text_base)
            .wrap(),
        );
        let one = target.clone();
        actions = actions.child(
            Button::new(tr("Ignore"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::ModVersionIgnore {
                            mods: vec![one.clone()],
                            on: true,
                        },
                    )
                })
                .build(k)
                .key("details-version-ignore")
                .help(tr("No warning about the game version for this mod")),
        );
        let (_, advisories) = s.issues();
        if advisories.len() > 1 {
            actions = actions.child(
                Button::new(tr!(
                    "Ignore all {} for RimWorld {}",
                    advisories.len(),
                    game.clone()
                ))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| act(s, Action::IgnoreAdvisories { on: true }))
                .build(k)
                .shrink()
                .min_w(0.0)
                .key("details-version-ignore-all")
                .help(tr(
                    "No warning about the game version while RimWorld stays on this version.",
                )),
            );
        }
    }
    if set_aside {
        body = body.child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(icon(&lucide::EYE_OFF, 13.0).color(k.c.text_muted))
                .child(
                    text(tr!(
                        "Made for RimWorld {}; the warning is ignored.",
                        m.latest_game.clone()
                    ))
                    .font(k.ty.ui)
                    .color(k.c.text_muted)
                    .shrink()
                    .wrap(),
                ),
        );
        actions = actions.child(
            Button::new(tr("Warn again"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| {
                    act(
                        s,
                        Action::ModVersionIgnore {
                            mods: vec![target.clone()],
                            on: false,
                        },
                    )
                })
                .build(k)
                .key("details-version-warn-again"),
        );
    }
    Some(card(
        "details-version",
        tr("Before you play"),
        None,
        body.child(actions),
        k,
    ))
}

/// The four newest Hub items for the selected mod.
pub fn latest_card(s: &App, uid: u32, info: &Info, k: &Kit) -> Option<El> {
    let notes: Vec<_> = crate::latest::notes(s, uid).collect();
    let workshop = info.workshop.is_some() || crate::hub::steam::workshop_mod(s, uid);
    if notes.is_empty() && !workshop {
        return None;
    }
    let fetch = Button::new(if s.hub.view.fetching {
        tr("Fetching…")
    } else {
        tr("Fetch")
    })
    .icon(&lucide::DOWNLOAD)
    .variant(ButtonVariant::Neutral)
    .control_size(ControlSize::Small)
    .disabled(s.hub.view.fetching)
    .on_press(move |s: &mut App| {
        act(
            s,
            Action::LatestFetch {
                name: format!("#{uid}"),
            },
        )
    })
    .build(k)
    .key("details-latest-fetch")
    .help(tr(
        "Reads this mod's change notes from its Workshop page. Only its Workshop id is sent.",
    ));
    let mut body = col().w_full().gap(8.0);
    if notes.is_empty() {
        let said = match info.updated {
            Some(at) => tr!("Last updated {}; its notes are not fetched", date(at)),
            None => tr("Not fetched").to_owned(),
        };
        body = body.child(text(said).font(k.ty.ui).color(k.c.text_muted).wrap());
    }
    for (at, note) in notes.into_iter().enumerate() {
        let text_body = note.body();
        let said = if text_body.trim().is_empty() {
            let title = note.title();
            if title.is_empty() {
                tr("No note written").to_owned()
            } else {
                title
            }
        } else {
            text_body.chars().take(700).collect()
        };
        body = body.child(
            col()
                .key(format!("details-latest-{at}"))
                .w_full()
                .gap(2.0)
                .child(text(date(note.time)).font(k.ty.small).color(k.c.text_faint))
                .child(value(said, k)),
        );
    }
    body = body.child(
        Button::new(tr("See all in Hub"))
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut App| {
                super::hub::show(
                    s,
                    crate::hub::view::Scope::Mod {
                        name: format!("#{uid}"),
                    },
                    crate::hub::view::Since::All,
                )
            })
            .build(k)
            .key("details-latest-hub"),
    );
    Some(card(
        "details-latest",
        tr("Latest changes"),
        workshop.then_some(fetch),
        body,
        k,
    ))
}

/// "Detected from files", for the Load order tab.
pub fn detected(s: &App, uid: u32, k: &Kit) -> Option<El> {
    let found = s.facts.detected(uid).filter(|f| !f.is_empty())?;
    let mut list = col().key("details-detected").w_full().gap(8.0);
    for (at, f) in found.iter().enumerate() {
        let why = if f.code {
            put(&f.why)
        } else {
            tr!(
                "{}  (a hint; the game does not need this order)",
                put(&f.why)
            )
        };
        list = list.child(
            col()
                .key(format!("details-detected-{at}"))
                .w_full()
                .gap(1.0)
                .child(
                    text(tr!("After {}", f.name.clone()))
                        .font(k.ty.ui)
                        .color(k.c.text_base)
                        .wrap(),
                )
                .child(text(why).font(k.ty.small).color(k.c.text_muted).wrap()),
        );
    }
    Some(
        col()
            .w_full()
            .gap(6.0)
            .child(group(tr("Detected from files"), k))
            .child(list),
    )
}

/// The Files tab's folder line: the path, and Copy path.
pub fn folder_line(uid: u32, info: &Info, k: &Kit) -> El {
    let path = info
        .folder
        .as_ref()
        .map_or("—".to_owned(), |p| p.display().to_string());
    let copy = IconButton::new(&lucide::COPY)
        .variant(IconButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .label(tr("Copy path"))
        .disabled(info.folder.is_none())
        .on_press(move |s: &mut App| {
            act(
                s,
                Action::ModCopy {
                    name: format!("#{uid}"),
                    what: crate::mod_menu::Copied::Folder,
                },
            )
        })
        .build(k)
        .key("details-copy-path");
    line(
        "details-folder-line",
        tr("Folder"),
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .child(
                text(path)
                    .key("details-folder-path")
                    .font(k.ty.mono)
                    .color(k.c.text_base)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
            .child(copy),
        k,
    )
}

/// Patched methods, the folders it holds, the folders the game loads from, and Contents.
pub fn file_sections(s: &App, read: Option<&Read>, k: &Kit) -> El {
    let mut sections = col().key("details-file-sections").w_full().gap(12.0);
    let Some(read) = read else {
        return sections;
    };
    if !read.patches.is_empty() {
        let mut list = col().key("details-patches").w_full().gap(6.0);
        for (at, (method, note)) in read.patches.iter().enumerate() {
            let note = put(note);
            list = list.child(
                col()
                    .key(format!("details-patch-{at}"))
                    .w_full()
                    .gap(1.0)
                    .child(
                        text(put(method))
                            .font(k.ty.mono)
                            .color(k.c.text_base)
                            .wrap(),
                    )
                    .children(
                        (!note.is_empty())
                            .then(|| text(note).font(k.ty.small).color(k.c.text_muted).wrap()),
                    ),
            );
        }
        sections = sections.child(
            col()
                .w_full()
                .gap(6.0)
                .child(group(tr("Patched methods"), k))
                .child(list),
        );
    }
    if !read.tree.is_empty() {
        let mut list = col().key("details-tree").w_full().gap(3.0);
        for (folder, files) in &read.tree {
            list = list.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .child(
                        text(folder.clone())
                            .font(k.ty.mono)
                            .color(k.c.text_base)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    )
                    .child(
                        text(crate::tr_n!(*files, "{} file", "{} files"))
                            .font(k.ty.small)
                            .color(k.c.text_muted),
                    ),
            );
        }
        sections = sections.child(
            col()
                .w_full()
                .gap(6.0)
                .child(group(tr("Folders in the mod"), k))
                .child(list),
        );
    }
    let mut loaded = col().key("details-load-folders").w_full().gap(2.0);
    if read.load_folders.is_empty() {
        loaded = loaded.child(text(tr("None")).font(k.ty.ui).color(k.c.text_muted));
    }
    for folder in &read.load_folders {
        loaded = loaded.child(
            text(put(folder))
                .font(k.ty.mono)
                .color(k.c.text_base)
                .wrap(),
        );
    }
    sections = sections.child(
        col()
            .w_full()
            .gap(6.0)
            .child(group(tr("Folders the game loads from"), k))
            .child(loaded)
            .child(
                text(tr!(
                    "For RimWorld {} and the active mods",
                    s.mods.current_game()
                ))
                .font(k.ty.small)
                .color(k.c.text_muted)
                .wrap(),
            ),
    );
    let contains = put(&read.contains);
    let mut contents = col().key("details-contents").w_full().gap(6.0);
    let mut any = false;
    for (label, said) in [
        (tr("Kinds of content"), contains),
        (tr("Assemblies"), read.assemblies.join(", ")),
    ] {
        if !said.is_empty() {
            any = true;
            contents = contents.child(line(
                &format!(
                    "details-contents-{}",
                    label.to_lowercase().replace(' ', "-")
                ),
                label,
                value(said, k),
                k,
            ));
        }
    }
    if any {
        sections = sections.child(
            col()
                .w_full()
                .gap(6.0)
                .child(group(tr("Contents"), k))
                .child(contents),
        );
    }
    sections
}
