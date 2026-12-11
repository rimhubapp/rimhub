//! One save's facts, read with a streaming XML reader on the Stats worker thread.
//!
//! A save is tens to over a hundred megabytes, and what Stats wants sits in a few places:
//!
//! ```text
//! savegame/meta            gameVersion, modIds, modNames          (the first ~100 KB)
//! savegame/game/info       realPlayTimeInteracting, startingTile
//! savegame/game/scenario/playerFaction/factionDef
//! savegame/game/tickManager   ticksGame, gameStartAbsTick
//! savegame/game/storyteller   def, difficulty
//! savegame/game/world/info    name, seedString, persistentRandomValue
//! savegame/game/world/factionManager/allFactions/li   (the player's: def, name, loadID)
//! savegame/game/maps/li/things/thing[@Class=Pawn]     (colonists: faction + a `story`)
//! ```
//!
//! Everything else is skipped without being kept (`read_to_end_into` lexes it but builds nothing),
//! and reading stops at the end of `maps` (what follows is the camera). The map is the one big
//! part we read into, so it has a byte budget: past it the colonist count is given up (`None`)
//! rather than guessed, and reading stops there.
//!
//! **The world key.** Saves of one colony share `world/info/seedString` and
//! `persistentRandomValue` (both written when the world is generated and never changed), but two
//! colonies started on the same world share those too, and each is its own playthrough with its
//! own hours. `game/info/startingTile` (the tile the colony landed on) is set once at the start
//! and never changes, so seed + random value + starting tile names one colony in one world across
//! every autosave, quicksave and manual save of it. A save without them (old or modded formats)
//! falls back to its colony's name, and a save with nothing at all stands alone.
//! A player who reloads an old save and plays on a different branch still has one world here
//! (the same game, its newest save wins), and so does a restart on the same world and landing
//! tile; the colony's name isn't in the key because the player can rename it.

use std::io::{BufRead, BufReader};
use std::path::Path;

use quick_xml::Reader;
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};

/// What the maps may cost: at most this much of the `maps` element is read for colonists.
pub const MAPS_BUDGET: u64 = 96 * 1024 * 1024;

/// Reading limits; a test makes the budget small to see reading stop.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub maps: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { maps: MAPS_BUDGET }
    }
}

/// What one save says about its game. Kept in `stats.json`, so every field has a default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Facts {
    /// As the game writes it: `1.6.4871 rev600`.
    pub game_version: String,
    pub mod_ids: Vec<String>,
    /// One per id; old saves may have fewer.
    pub mod_names: Vec<String>,
    /// `realPlayTimeInteracting`: seconds the game was played with the player at the controls.
    pub play_seconds: Option<f64>,
    pub ticks_game: Option<u64>,
    pub start_abs_tick: Option<u64>,
    pub colony: Option<String>,
    pub storyteller: Option<String>,
    pub difficulty: Option<String>,
    pub world_name: Option<String>,
    pub seed: Option<String>,
    pub random_value: Option<String>,
    pub start_tile: Option<String>,
    /// Humanlike pawns of the player's faction on the maps (slaves included); `None` when the
    /// maps weren't read.
    pub colonists: Option<u32>,
}

impl Facts {
    /// Which colony in which world this save belongs to; see the module comment.
    pub fn world_key(&self) -> Option<String> {
        let part = |v: &Option<String>| v.as_deref().unwrap_or("").trim().to_owned();
        let (seed, random, tile) = (
            part(&self.seed),
            part(&self.random_value),
            part(&self.start_tile),
        );
        if !seed.is_empty() || !random.is_empty() {
            return Some(format!("{seed}|{random}|{tile}"));
        }
        self.colony
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(|c| format!("colony:{c}"))
    }

    /// The game's date now: (year, quadrum 0..4, day 1..=15). The longitude's few hours of
    /// offset aren't known without the map, so the day can be a few hours off at a boundary.
    pub fn date(&self) -> Option<(i64, usize, i64)> {
        let ticks = self.ticks_game? as i64 + self.start_abs_tick.unwrap_or(0) as i64;
        const YEAR: i64 = 3_600_000;
        const DAY: i64 = 60_000;
        let year = 5500 + ticks.div_euclid(YEAR);
        let day = ticks.rem_euclid(YEAR) / DAY;
        Some((year, (day / 15) as usize, day % 15 + 1))
    }
}

/// What a read gives back, besides the facts: how far it got, for the early-stop test.
#[derive(Debug)]
#[cfg_attr(not(test), allow(dead_code))]
pub struct Parsed {
    pub facts: Facts,
    /// Bytes of XML consumed.
    pub consumed: u64,
    /// Reading stopped inside the maps because the budget ran out.
    pub gave_up: bool,
}

/// The facts of the save at `path`, whether plain or compressed by a mod.
pub fn read_save(path: &Path, limits: Limits) -> Result<Facts, String> {
    let file = rimstack_core::rimworld::saves::opened(path).map_err(|e| e.to_string())?;
    parse(BufReader::with_capacity(256 * 1024, file), limits).map(|p| p.facts)
}

/// Where the reader is, from the root: each element it descends into is one of these, and the
/// rest are skipped. No allocation per element: the stack holds `Copy` values.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Ctx {
    Root,
    Savegame,
    Meta,
    ModIds,
    ModNames,
    Game,
    GameInfo,
    Scenario,
    PlayerFaction,
    Tick,
    Story,
    World,
    WorldInfo,
    FactionManager,
    AllFactions,
    Faction,
    Maps,
    Map,
    Things,
    Pawn,
    Leaf(Field),
}

/// The leaf elements whose text is kept.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Field {
    GameVersion,
    ModId,
    ModName,
    PlaySeconds,
    StartTile,
    PlayerDef,
    Ticks,
    StartAbs,
    StoryDef,
    Difficulty,
    WorldName,
    Seed,
    Random,
    FactionDef,
    FactionName,
    FactionId,
    PawnFaction,
}

fn child(parent: Ctx, name: &[u8]) -> Option<Ctx> {
    use Field::*;
    Some(match (parent, name) {
        (Ctx::Root, b"savegame") => Ctx::Savegame,
        (Ctx::Savegame, b"meta") => Ctx::Meta,
        (Ctx::Savegame, b"game") => Ctx::Game,
        (Ctx::Meta, b"gameVersion") => Ctx::Leaf(GameVersion),
        (Ctx::Meta, b"modIds") => Ctx::ModIds,
        (Ctx::Meta, b"modNames") => Ctx::ModNames,
        (Ctx::ModIds, b"li") => Ctx::Leaf(ModId),
        (Ctx::ModNames, b"li") => Ctx::Leaf(ModName),
        (Ctx::Game, b"info") => Ctx::GameInfo,
        (Ctx::Game, b"scenario") => Ctx::Scenario,
        (Ctx::Scenario, b"playerFaction") => Ctx::PlayerFaction,
        (Ctx::Game, b"tickManager") => Ctx::Tick,
        (Ctx::Game, b"storyteller") => Ctx::Story,
        (Ctx::Game, b"world") => Ctx::World,
        (Ctx::Game, b"maps") => Ctx::Maps,
        (Ctx::GameInfo, b"realPlayTimeInteracting") => Ctx::Leaf(PlaySeconds),
        (Ctx::GameInfo, b"startingTile") => Ctx::Leaf(StartTile),
        (Ctx::PlayerFaction, b"factionDef") => Ctx::Leaf(PlayerDef),
        (Ctx::Tick, b"ticksGame") => Ctx::Leaf(Ticks),
        (Ctx::Tick, b"gameStartAbsTick") => Ctx::Leaf(StartAbs),
        // 1.5 writes the difficulty's name here; 1.4 wrote `difficultyDef`.
        (Ctx::Story, b"def") => Ctx::Leaf(StoryDef),
        (Ctx::Story, b"difficulty" | b"difficultyDef") => Ctx::Leaf(Difficulty),
        (Ctx::World, b"info") => Ctx::WorldInfo,
        (Ctx::World, b"factionManager") => Ctx::FactionManager,
        (Ctx::WorldInfo, b"name") => Ctx::Leaf(WorldName),
        (Ctx::WorldInfo, b"seedString") => Ctx::Leaf(Seed),
        (Ctx::WorldInfo, b"persistentRandomValue") => Ctx::Leaf(Random),
        (Ctx::FactionManager, b"allFactions") => Ctx::AllFactions,
        (Ctx::AllFactions, b"li") => Ctx::Faction,
        (Ctx::Faction, b"def") => Ctx::Leaf(FactionDef),
        (Ctx::Faction, b"name") => Ctx::Leaf(FactionName),
        (Ctx::Faction, b"loadID") => Ctx::Leaf(FactionId),
        (Ctx::Maps, b"li") => Ctx::Map,
        (Ctx::Map, b"things") => Ctx::Things,
        (Ctx::Pawn, b"faction") => Ctx::Leaf(PawnFaction),
        _ => return None,
    })
}

/// The reader's loose ends while it walks.
#[derive(Default)]
struct Walk {
    facts: Facts,
    text: String,
    seen_save: bool,
    player_def: String,
    player_id: Option<String>,
    faction: (String, String, String),
    pawn_faction: String,
    pawn_story: bool,
    colonists: u32,
}

impl Walk {
    fn keep(&mut self, field: Field) {
        let text = std::mem::take(&mut self.text);
        let text = text.trim();
        let some = || (!text.is_empty()).then(|| text.to_owned());
        let f = &mut self.facts;
        match field {
            Field::GameVersion => f.game_version = text.to_owned(),
            Field::ModId => f.mod_ids.push(text.to_owned()),
            Field::ModName => f.mod_names.push(text.to_owned()),
            Field::PlaySeconds => f.play_seconds = text.parse().ok(),
            Field::StartTile => f.start_tile = some(),
            Field::PlayerDef => self.player_def = text.to_owned(),
            Field::Ticks => f.ticks_game = text.parse().ok(),
            Field::StartAbs => f.start_abs_tick = text.parse().ok(),
            Field::StoryDef => f.storyteller = some(),
            Field::Difficulty => f.difficulty = some(),
            Field::WorldName => f.world_name = some(),
            Field::Seed => f.seed = some(),
            Field::Random => f.random_value = some(),
            Field::FactionDef => self.faction.0 = text.to_owned(),
            Field::FactionName => self.faction.1 = text.to_owned(),
            Field::FactionId => self.faction.2 = text.to_owned(),
            Field::PawnFaction => self.pawn_faction = text.to_owned(),
        }
    }

    /// A faction in the list has been read: the player's gives the colony's name and the id its
    /// pawns carry (`Faction_<loadID>`).
    fn faction_done(&mut self) {
        let (def, name, id) = std::mem::take(&mut self.faction);
        if self.player_id.is_none() && !self.player_def.is_empty() && def == self.player_def {
            self.facts.colony = (!name.is_empty()).then_some(name);
            self.player_id = Some(format!("Faction_{id}"));
        }
    }
}

/// Text inside a leaf: what `Text` gives, plus the five predefined entities and character
/// references (quick-xml reports those apart from the text around them).
fn append(walk: &mut Walk, event: &Event<'_>) {
    match event {
        Event::Text(t) => {
            if let Ok(s) = t.decode() {
                walk.text.push_str(&s);
            }
        }
        Event::CData(c) => {
            if let Ok(s) = c.decode() {
                walk.text.push_str(&s);
            }
        }
        Event::GeneralRef(r) => {
            if let Ok(Some(c)) = r.resolve_char_ref() {
                walk.text.push(c);
            } else if let Ok(name) = r.decode() {
                walk.text.push(match name.as_ref() {
                    "amp" => '&',
                    "lt" => '<',
                    "gt" => '>',
                    "quot" => '"',
                    "apos" => '\'',
                    _ => '?',
                });
            }
        }
        _ => {}
    }
}

/// Reads `source` once, front to back, and stops as early as it can.
pub fn parse<R: BufRead>(source: R, limits: Limits) -> Result<Parsed, String> {
    let mut reader = Reader::from_reader(source);
    reader.config_mut().check_end_names = false;
    let (mut buf, mut skip) = (Vec::new(), Vec::new());
    let mut stack = vec![Ctx::Root];
    let mut walk = Walk::default();
    let mut maps_from: Option<u64> = None;
    let mut gave_up = false;
    loop {
        buf.clear();
        let event = reader
            .read_event_into(&mut buf)
            .map_err(|e| format!("not readable as XML: {e}"))?;
        match &event {
            Event::Eof => break,
            Event::Start(e) => {
                let parent = *stack.last().expect("the root stays");
                let name = e.local_name();
                let mut next = child(parent, name.as_ref());
                match (parent, name.as_ref(), next) {
                    (Ctx::Savegame, b"meta", _) => walk.seen_save = true,
                    (Ctx::Things, b"thing", _) => {
                        let pawn = matches!(
                            e.try_get_attribute("Class"),
                            Ok(Some(a)) if a.value.as_ref() == b"Pawn"
                        );
                        if pawn {
                            walk.pawn_faction.clear();
                            walk.pawn_story = false;
                            next = Some(Ctx::Pawn);
                        }
                    }
                    (Ctx::Pawn, b"story", _) => walk.pawn_story = true,
                    // Without the player's faction there is nobody to count on the maps.
                    (Ctx::Game, b"maps", _) if walk.player_id.is_none() => next = None,
                    (Ctx::Game, b"maps", _) => maps_from = Some(reader.buffer_position()),
                    _ => {}
                }
                match next {
                    Some(ctx) => {
                        if ctx == Ctx::Faction {
                            walk.faction = Default::default();
                        }
                        if matches!(ctx, Ctx::Leaf(_)) {
                            walk.text.clear();
                        }
                        stack.push(ctx);
                    }
                    None => {
                        // The player's faction never turned up, so the maps are not worth a
                        // read: that ends it.
                        if parent == Ctx::Game && name.as_ref() == b"maps" {
                            break;
                        }
                        skip.clear();
                        reader
                            .read_to_end_into(e.name(), &mut skip)
                            .map_err(|e| format!("not readable as XML: {e}"))?;
                    }
                }
            }
            Event::End(_) => {
                let ctx = stack.pop().unwrap_or(Ctx::Root);
                if stack.is_empty() {
                    stack.push(Ctx::Root);
                }
                match ctx {
                    Ctx::Leaf(field) => walk.keep(field),
                    Ctx::Faction => walk.faction_done(),
                    Ctx::Pawn => {
                        if walk.pawn_story
                            && walk.player_id.as_deref() == Some(walk.pawn_faction.as_str())
                        {
                            walk.colonists += 1;
                        }
                    }
                    Ctx::Maps => {
                        walk.facts.colonists = Some(walk.colonists);
                        break;
                    }
                    _ => {}
                }
            }
            other => {
                if matches!(stack.last(), Some(Ctx::Leaf(_))) {
                    append(&mut walk, other);
                }
            }
        }
        if let Some(from) = maps_from
            && reader.buffer_position().saturating_sub(from) > limits.maps
        {
            gave_up = true;
            walk.facts.colonists = None;
            break;
        }
    }
    if !walk.seen_save {
        return Err("not a RimWorld save".to_owned());
    }
    // Reading may have stopped before the maps (a save without them): nobody counted.
    Ok(Parsed {
        consumed: reader.buffer_position(),
        gave_up,
        facts: walk.facts,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A small made-up save with the parts Stats reads, in the order the game writes them.
    pub fn canned(seed: &str, ticks: u64, play: f64, colonists: usize) -> String {
        let mut pawns = String::new();
        for n in 0..colonists {
            pawns += &format!(
                "<thing Class=\"Pawn\"><def>Human</def><id>Human{n}</id><faction>Faction_7</faction><story><name>x</name></story></thing>\n"
            );
        }
        // A tame animal of the colony, an enemy and a table: none of them colonists.
        pawns += "<thing Class=\"Pawn\"><def>Muffalo</def><faction>Faction_7</faction></thing>\n";
        pawns +=
            "<thing Class=\"Pawn\"><def>Human</def><faction>Faction_9</faction><story/></thing>\n";
        pawns += "<thing Class=\"Table\"><def>Table</def><faction>Faction_7</faction></thing>\n";
        format!(
            "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<savegame>\n<meta>\n<gameVersion>1.5.4409 rev1118</gameVersion>\n\
<modIds><li>ludeon.rimworld</li><li>madeup.alpha</li><li>madeup.beta</li></modIds>\n\
<modSteamIds><li>0</li><li>1</li><li>2</li></modSteamIds>\n\
<modNames><li>Core</li><li>Alpha &amp; Co</li><li>Beta</li></modNames>\n</meta>\n\
<game>\n<info><realPlayTimeInteracting>{play}</realPlayTimeInteracting><startingTile>12,0</startingTile></info>\n\
<scenario><name>Made-up</name><playerFaction><def>PlayerFaction</def><factionDef>PlayerColony</factionDef></playerFaction></scenario>\n\
<tickManager><ticksGame>{ticks}</ticksGame><gameStartAbsTick>615000</gameStartAbsTick><startingYear>5500</startingYear></tickManager>\n\
<storyteller><def>Cassandra</def><difficulty>Rough</difficulty><customDifficulty><threatScale>1</threatScale></customDifficulty></storyteller>\n\
<world><info><name>Madeup-I</name><seedString>{seed}</seedString><persistentRandomValue>42</persistentRandomValue></info>\n\
<factionManager><allFactions>\n<li><def>Pirate</def><name>Raiders</name><loadID>9</loadID><relations><li><other>Faction_7</other></li></relations></li>\n\
<li><def>PlayerColony</def><name>Hollow Creek</name><loadID>7</loadID></li>\n</allFactions></factionManager></world>\n\
<maps><li><things>\n{pawns}</things></li></maps>\n<cameraMap><camRootPos>1</camRootPos></cameraMap>\n</game>\n</savegame>"
        )
    }

    fn read(text: &str, limits: Limits) -> Parsed {
        parse(text.as_bytes(), limits).unwrap()
    }

    #[test]
    fn a_canned_save_is_read() {
        let p = read(
            &canned("viscera", 5_163_358, 22_314.5, 3),
            Limits::default(),
        );
        let f = p.facts;
        assert_eq!(f.game_version, "1.5.4409 rev1118");
        assert_eq!(
            f.mod_ids,
            ["ludeon.rimworld", "madeup.alpha", "madeup.beta"]
        );
        assert_eq!(f.mod_names[1], "Alpha & Co");
        assert_eq!(f.play_seconds, Some(22_314.5));
        assert_eq!(f.colony.as_deref(), Some("Hollow Creek"));
        assert_eq!(f.storyteller.as_deref(), Some("Cassandra"));
        assert_eq!(f.difficulty.as_deref(), Some("Rough"));
        assert_eq!(f.world_name.as_deref(), Some("Madeup-I"));
        assert_eq!(f.world_key().unwrap(), "viscera|42|12,0");
        // Three colonists; the muffalo, the raider and the table aren't.
        assert_eq!(f.colonists, Some(3));
        assert!(!p.gave_up);
        // 5163358 + 615000 ticks: year 5501 (3.6M a year), day 2_178_358 / 60_000 = 36.
        assert_eq!(f.date(), Some((5501, 2, 7)));
    }

    #[test]
    fn what_is_not_a_save_is_refused() {
        assert!(parse("<other><a/></other>".as_bytes(), Limits::default()).is_err());
        assert!(parse("not xml at all <<<".as_bytes(), Limits::default()).is_err());
    }

    /// A reader that counts what it hands out.
    struct Counting<'a> {
        inner: &'a [u8],
        read: std::rc::Rc<std::cell::Cell<usize>>,
    }

    impl std::io::Read for Counting<'_> {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let n = std::io::Read::read(&mut self.inner, out)?;
            self.read.set(self.read.get() + n);
            Ok(n)
        }
    }

    #[test]
    fn a_big_save_is_read_only_as_far_as_needed() {
        // 20 MB of map after the facts. Within the budget it is read to count colonists (the
        // count stops at the end of `maps`, leaving the tail unread); over it, reading stops
        // inside the maps and the count is given up, with every other fact kept.
        let mut text = canned("viscera", 1_000, 60.0, 2);
        let filler =
            "<thing Class=\"Plant\"><def>Grass</def><pos>(1, 0, 2)</pos></thing>\n".repeat(300_000);
        text = text.replace("</things>", &format!("{filler}</things>"));
        text += &"<tail/>".repeat(500_000);
        let total = text.len();
        assert!(total > 20_000_000);

        let seen = std::rc::Rc::new(std::cell::Cell::new(0));
        let source = BufReader::with_capacity(
            64 * 1024,
            Counting {
                inner: text.as_bytes(),
                read: seen.clone(),
            },
        );
        let p = parse(source, Limits { maps: 1024 * 1024 }).unwrap();
        assert!(p.gave_up);
        assert_eq!(p.facts.colonists, None);
        assert_eq!(p.facts.colony.as_deref(), Some("Hollow Creek"));
        assert_eq!(p.facts.play_seconds, Some(60.0));
        assert!(
            seen.get() < total / 10,
            "read {} of {total} bytes",
            seen.get()
        );
        assert!(p.consumed < 4 * 1024 * 1024);

        // With room, the tail after `</maps>` is still left alone.
        let seen = std::rc::Rc::new(std::cell::Cell::new(0));
        let source = BufReader::with_capacity(
            64 * 1024,
            Counting {
                inner: text.as_bytes(),
                read: seen.clone(),
            },
        );
        let p = parse(source, Limits::default()).unwrap();
        assert!(!p.gave_up);
        assert_eq!(p.facts.colonists, Some(2));
        assert!(
            seen.get() < total - 2_000_000,
            "the tail was read: {} of {total}",
            seen.get()
        );
    }

    #[test]
    fn a_save_without_a_player_faction_skips_the_maps() {
        let text = canned("viscera", 1, 1.0, 2)
            .replace("PlayerColony</factionDef>", "Nobody</factionDef>");
        let p = read(&text, Limits::default());
        assert_eq!(p.facts.colonists, None);
        assert_eq!(p.facts.colony, None);
        assert_eq!(p.facts.world_name.as_deref(), Some("Madeup-I"));
    }

    #[test]
    fn world_keys_tell_colonies_apart_and_fall_back() {
        let a = read(&canned("viscera", 1, 1.0, 1), Limits::default()).facts;
        let mut b = a.clone();
        b.start_tile = Some("99,0".into());
        assert_ne!(a.world_key(), b.world_key());
        let old = Facts {
            colony: Some("Hollow Creek".into()),
            ..Facts::default()
        };
        assert_eq!(old.world_key().as_deref(), Some("colony:Hollow Creek"));
        assert_eq!(Facts::default().world_key(), None);
    }
}
