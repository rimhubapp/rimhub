//! What the assistant is sent with each question, and the "What's sent" text that shows it.
//! The builder is pure: a [`Snapshot`] of the app in, redacted text out, held under a token
//! budget. What doesn't fit is left out and said so, and the model fetches it with a tool.

use super::redact::Redactor;
use crate::app::App;
use crate::model::Side;

/// The system text sent: `assets/assistant/system.md` with the skills index put in (the model
/// fetches bodies with `read_skill`). Built once.
pub fn system() -> String {
    static SYSTEM: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SYSTEM.get_or_init(super::skills::system_prompt).clone()
}

/// Tokens the context is held to when the caller sets none. About 4 characters a token.
pub const DEFAULT_BUDGET: usize = 6_000;
/// Problems listed, error groups summarised and log lines of a chosen group at most.
const PROBLEMS: usize = 30;
const GROUPS: usize = 10;
const GROUP_LINES: usize = 25;
const LINE_CHARS: usize = 300;

/// The app as far as the context needs it. Made apart from the text so the text is testable.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub game_version: Option<String>,
    pub dlc: Vec<String>,
    /// The active load order: package IDs (a name for a mod that has none).
    pub active: Vec<String>,
    pub inactive: usize,
    pub problems: Vec<String>,
    pub log: Log,
    /// What the player attached ("Ask about this").
    pub attached: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Log {
    #[default]
    None,
    /// The grouped summary: title, count, mods, one trace line.
    Summary(Vec<GroupLine>),
    /// The selected group's lines, when the question came from the Logs screen.
    Group(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct GroupLine {
    pub title: String,
    pub count: usize,
    pub mods: Vec<String>,
    pub trace: String,
}

impl Snapshot {
    /// `from_logs`: the question came from the Logs screen, so the selected group's lines go.
    pub fn of(app: &App, from_logs: bool) -> Snapshot {
        let active: Vec<String> = app
            .mods
            .list(Side::Active)
            .iter()
            .filter_map(|&u| app.mods.get(u))
            .map(|m| {
                if m.id.is_empty() {
                    m.name.clone()
                } else {
                    m.id.clone()
                }
            })
            .collect();
        let dlc = active
            .iter()
            .filter(|id| id.starts_with("ludeon.rimworld."))
            .cloned()
            .collect();
        let (errors, _) = app.issues();
        let log = match (&app.logs.loaded, app.logs.selected_group()) {
            _ if app.logs.record_shown().is_some() => Log::None,
            (Some(_), Some(g)) if from_logs => Log::Group(
                std::iter::once(g.head.clone())
                    .chain(g.trace.iter().cloned())
                    .collect(),
            ),
            (Some(l), _) => Log::Summary(
                l.groups
                    .iter()
                    .take(GROUPS)
                    .map(|g| GroupLine {
                        title: g.title_and_detail().0.to_owned(),
                        count: g.count,
                        mods: g.mods.clone(),
                        trace: g.trace.first().cloned().unwrap_or_default(),
                    })
                    .collect(),
            ),
            _ => Log::None,
        };
        Snapshot {
            game_version: app.game.as_ref().map(|g| g.library.game_version.clone()),
            dlc,
            inactive: app.mods.list(Side::Inactive).len(),
            active,
            problems: errors.iter().map(|p| app.with_mod_names(&p.text)).collect(),
            log,
            attached: Vec::new(),
        }
    }
}

/// A message ready to send, and what was left out of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Built {
    pub system: String,
    pub context: String,
    pub question: String,
    /// What was cut to stay under the budget, each in a sentence.
    pub trimmed: Vec<String>,
    pub tokens: usize,
}

/// A rough count: 4 characters to a token.
pub fn tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

fn cut(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_owned(),
    }
}

/// The context for `question`, redacted, within `budget` tokens. The load order takes what the
/// rest leaves; the rest is capped by count, so it can't crowd it out.
pub fn build(
    snap: &Snapshot,
    question: &str,
    redactor: &mut Redactor,
    budget: usize,
    include_order: bool,
) -> Built {
    let mut head = String::new();
    head.push_str(&format!(
        "Game: RimWorld {}\n",
        snap.game_version.as_deref().unwrap_or("(unknown version)")
    ));
    head.push_str(&format!(
        "Mods: {} active, {} inactive\n",
        snap.active.len(),
        snap.inactive
    ));
    if !snap.dlc.is_empty() {
        head.push_str(&format!("DLC: {}\n", snap.dlc.join(", ")));
    }
    let mut trimmed = Vec::new();
    head.push_str("\nProblems:\n");
    if snap.problems.is_empty() {
        head.push_str("  none\n");
    }
    for p in snap.problems.iter().take(PROBLEMS) {
        head.push_str(&format!("  - {}\n", cut(p, LINE_CHARS)));
    }
    if snap.problems.len() > PROBLEMS {
        let more = snap.problems.len() - PROBLEMS;
        head.push_str(&format!("  [{more} more: call the problems tool]\n"));
        trimmed.push(format!("{more} problems not shown"));
    }
    match &snap.log {
        Log::None => {}
        Log::Summary(groups) => {
            head.push_str("\nLog errors (top groups):\n");
            for g in groups.iter().take(GROUPS) {
                let mods = if g.mods.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", g.mods.join(", "))
                };
                head.push_str(&format!(
                    "  - {} x{}{mods}\n",
                    cut(&g.title, LINE_CHARS),
                    g.count
                ));
                if !g.trace.is_empty() {
                    head.push_str(&format!("      {}\n", cut(&g.trace, LINE_CHARS)));
                }
            }
        }
        Log::Group(lines) => {
            head.push_str("\nThe selected log group:\n");
            for l in lines.iter().take(GROUP_LINES) {
                head.push_str(&format!("  {}\n", cut(l, LINE_CHARS)));
            }
            if lines.len() > GROUP_LINES {
                head.push_str("  [trace cut: call log_errors with the group]\n");
                trimmed.push("the selected group's trace was cut".into());
            }
        }
    }
    if !snap.attached.is_empty() {
        head.push_str("\nAttached by the player:\n");
        for a in &snap.attached {
            head.push_str(&format!("  - {}\n", cut(a, LINE_CHARS)));
        }
    }

    // The load order gets the room that is left, a mod to a line's worth of tokens.
    let fixed = tokens(&system()) + tokens(&head) + tokens(question) + 40;
    let room = budget.saturating_sub(fixed);
    let mut order = String::from("\nActive load order (package IDs, first loads first):\n");
    let mut shown = 0;
    let mut used = 0;
    for id in snap
        .active
        .iter()
        .take(if include_order { usize::MAX } else { 0 })
    {
        let cost = tokens(id) + 1;
        if used + cost > room {
            break;
        }
        used += cost;
        shown += 1;
        order.push_str(id);
        order.push('\n');
    }
    if include_order && shown < snap.active.len() {
        let hidden = snap.active.len() - shown;
        order.push_str(&format!(
            "[trimmed: {hidden} of {} mods not shown; call load_order with from={shown}]\n",
            snap.active.len()
        ));
        trimmed.push(format!(
            "{hidden} of {} mods in the load order not shown",
            snap.active.len()
        ));
    }

    if !include_order {
        order.clear();

        head.push_str(
            "\nLoad order withheld. Request only relevant entries with load_order if needed.\n",
        );
    }
    let context = redactor.redact(&format!("{head}{order}"));
    let question = redactor.redact(question);
    Built {
        tokens: tokens(&system()) + tokens(&context) + tokens(&question),
        system: system(),
        context,
        question,
        trimmed,
    }
}

/// The text of "What's sent": exactly what the next message holds, already redacted.
pub fn whats_sent(built: &Built) -> String {
    let mut out = String::from(
        "What RimHub sends with your question. Your name, folders, Steam id and save names are replaced.\n",
    );
    out.push_str(&format!("\n== System ==\n{}\n", built.system));
    out.push_str(&format!("\n== Context ==\n{}", built.context));
    out.push_str(&format!("\n== Your question ==\n{}\n", built.question));
    out.push_str(&format!("\n~{} tokens", built.tokens));
    if !built.trimmed.is_empty() {
        out.push_str(&format!(" (trimmed: {})", built.trimmed.join("; ")));
    }
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::redact::Env;

    fn redactor() -> Redactor {
        Redactor::new(&Env {
            home: Some(r"C:\Users\madeup_user".into()),
            user: Some("madeup_user".into()),
            saves: vec!["Colony Foxglove".into()],
            ..Env::default()
        })
    }

    fn small() -> Snapshot {
        Snapshot {
            game_version: Some("1.6.4000".into()),
            dlc: vec!["ludeon.rimworld.royalty".into()],
            active: [
                "ludeon.rimworld",
                "ludeon.rimworld.royalty",
                "brrainz.harmony",
                "madeup.tools",
            ]
            .map(String::from)
            .to_vec(),
            inactive: 2,
            problems: vec!["Made-up Tools needs Harmony".into()],
            log: Log::Summary(vec![GroupLine {
                title: "Exception in C:\\Users\\madeup_user\\Mods\\x".into(),
                count: 3,
                mods: vec!["Made-up Tools".into()],
                trace: "at MadeUp.Tools.Patch.Run()".into(),
            }]),
            attached: vec!["Colony Foxglove crashed".into()],
        }
    }

    #[test]
    fn what_is_sent_is_this_text_and_nothing_else() {
        let built = build(
            &small(),
            "Why does madeup_user's game crash?",
            &mut redactor(),
            6_000,
            true,
        );
        let golden = "What RimHub sends with your question. Your name, folders, Steam id and save names are replaced.

== System ==
SYSTEM

== Context ==
Game: RimWorld 1.6.4000
Mods: 4 active, 2 inactive
DLC: ludeon.rimworld.royalty

Problems:
  - Made-up Tools needs Harmony

Log errors (top groups):
  - Exception in ~\\Mods\\x x3 [Made-up Tools]
      at MadeUp.Tools.Patch.Run()

Attached by the player:
  - <save> crashed

Active load order (package IDs, first loads first):
ludeon.rimworld
ludeon.rimworld.royalty
brrainz.harmony
madeup.tools

== Your question ==
Why does <user>'s game crash?

~TOKENS tokens
";
        let shown = whats_sent(&built)
            .replace(&system(), "SYSTEM")
            .replace(&format!("~{} tokens", built.tokens), "~TOKENS tokens");
        assert_eq!(shown, golden);
        assert!(built.trimmed.is_empty());
        assert!(
            built.context.contains("brrainz.harmony"),
            "package IDs are kept"
        );
    }

    #[test]
    fn the_context_stays_under_budget_for_2300_mods_and_marks_the_trimming() {
        let mut snap = small();
        snap.active = (0..2300).map(|i| format!("madeup.mod{i:04}")).collect();
        let built = build(
            &snap,
            "What is wrong?",
            &mut redactor(),
            DEFAULT_BUDGET,
            true,
        );
        assert!(built.tokens <= DEFAULT_BUDGET, "{} tokens", built.tokens);
        assert!(!built.trimmed.is_empty());
        assert!(
            built.context.contains("[trimmed: "),
            "the cut is said in the text"
        );
        assert!(built.context.contains("call load_order with from="));
        assert!(whats_sent(&built).contains("(trimmed: "));
        // A roomy budget sends the whole order.
        let all = build(&snap, "What is wrong?", &mut redactor(), 100_000, true);
        assert!(all.trimmed.is_empty() && all.context.contains("madeup.mod2299"));
    }

    #[test]
    fn a_record_without_a_log_never_shares_the_previous_log() {
        let mut app = App::demo();
        app.apply(&crate::app::Action::LogsGenerate { lines: 1000 })
            .unwrap();
        app.apply(&crate::app::Action::LogsSelectGroup { at: 0 })
            .unwrap();
        app.logs.show_record(1).unwrap();
        assert!(matches!(Snapshot::of(&app, true).log, Log::None));
        assert!(matches!(Snapshot::of(&app, false).log, Log::None));
    }

    #[test]
    fn the_snapshot_of_an_app_lists_its_load_order() {
        let app = App::demo();
        let snap = Snapshot::of(&app, false);
        assert_eq!(snap.active.len(), app.mods.list(Side::Active).len());
        assert!(snap.problems.len() < snap.active.len());
    }
}
