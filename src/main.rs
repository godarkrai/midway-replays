//! Reads one Midway of Madness replay (an unpacked .dem file) and prints what each player ended the
//! run with, as JSON: souvenirs, items with their Augments, and lives bought.
//!
//! Valve's names for things: a souvenir is a "relic", an Augment is an "affix", the mode is "DarkCarnival".

use serde_json::{json, Value};
use source2_demo::prelude::*;
use std::{fs::File, io::BufReader};

/// Curses an Eldritch souvenir can carry, by m_unEldritchModifierID.
const CURSES: [(u32, &str); 11] = [
    (85, "move_speed"), (86, "attack_damage"), (87, "spell_amplification"), (88, "attack_speed"),
    (89, "max_health"), (90, "max_mana"), (91, "item_gold_cost"), (99, "strength"),
    (100, "agility"), (101, "intellect"), (102, "all_stats"),
];
/// The same curses on an Augment, by ability ID. The replay stores that ID doubled.
const AUGMENT_CURSES: [(u32, &str); 11] = [
    (12993, "move_speed"), (12994, "attack_damage"), (12995, "spell_amplification"), (13004, "attack_speed"),
    (13006, "max_health"), (13007, "max_mana"), (13008, "item_gold_cost"), (13049, "strength"),
    (13050, "agility"), (13051, "intellect"), (13052, "all_stats"),
];
const NO_ENTITY: u32 = 0xFF_FFFF;

fn curse(table: &[(u32, &'static str)], id: u32) -> Option<&'static str> {
    table.iter().find(|(i, _)| *i == id).map(|(_, name)| *name)
}
fn uint(e: &Entity, field: &str) -> Option<u32> {
    match e.get_property(field).ok()? {
        FieldValue::Unsigned32(v) => Some(*v),
        FieldValue::Signed32(v) => u32::try_from(*v).ok(),
        FieldValue::Unsigned8(v) => Some(u32::from(*v)),
        _ => None,
    }
}
fn int(e: &Entity, field: &str) -> Option<i32> {
    match e.get_property(field).ok()? {
        FieldValue::Signed32(v) => Some(*v),
        FieldValue::Unsigned32(v) => i32::try_from(*v).ok(),
        _ => None,
    }
}
fn entity(ctx: &Context, handle: Option<u32>) -> Option<&Entity> {
    let handle = handle.filter(|h| *h != NO_ENTITY)?;
    ctx.entities().get_by_handle(handle as usize).ok()
}
/// An item's internal name without `prefix`, such as "lifeline_chain".
fn name(ctx: &Context, e: &Entity, prefix: &str) -> Option<String> {
    let row = uint(e, "m_pEntity.m_nameStringTableIndex")?;
    let table = ctx.string_tables().get_by_name("EntityNames").ok()?;
    let key = table.get_row(row as usize).ok()?.key();
    Some(key.strip_prefix(prefix).unwrap_or(key).to_string())
}

fn read(ctx: &Context) -> Option<Value> {
    let entities = ctx.entities();
    let mode = entities.get_by_class_name("CDOTA_DarkCarnival_GameMode").ok()?;
    let augments = entities.get_by_class_name("CDOTA_DarkCarnival_AffixManager").ok()?;
    let rules = entities.get_by_class_name("CDOTAGamerulesProxy").ok()?;
    let resource = entities.get_by_class_name("CDOTA_PlayerResource").ok()?;

    // Illusions are hero entities too, but they point at the hero they copy.
    let mut heroes: Vec<(u32, &Entity)> = entities
        .iter()
        .filter(|e| e.class().name().starts_with("CDOTA_Unit_Hero_"))
        .filter(|e| uint(e, "m_hReplicatingOtherHeroModel").is_none_or(|h| h == NO_ENTITY))
        .filter_map(|e| Some((uint(e, "m_iPlayerID")? / 2, e))) // player IDs are stored doubled
        .collect();
    heroes.sort_by_key(|(slot, _)| *slot);
    heroes.dedup_by_key(|(slot, _)| *slot);

    let players: Vec<Value> = heroes
        .iter()
        .filter_map(|(slot, hero)| {
            let data = format!("m_vecPlayerData.{slot:04}");
            // A list keeps its old entries when it shrinks, so always stop at its real length.
            let souvenirs: Vec<Value> = (0..uint(mode, &format!("{data}.m_vecRelics")).unwrap_or(0))
                .filter_map(|i| {
                    let at = format!("{data}.m_vecRelics.{i:04}");
                    let relic = entity(ctx, uint(mode, &format!("{at}.m_hRelic")))?;
                    let id = uint(mode, &format!("{at}.m_unEldritchModifierID")).unwrap_or(0);
                    Some(json!([name(ctx, relic, "item_dark_carnival_relic_")?, curse(&CURSES, id)]))
                })
                .collect();
            let items: Vec<Value> = (0..9)
                .filter_map(|i| {
                    let handle = uint(hero, &format!("m_hItems.{i:04}"));
                    let item = entity(ctx, handle)?;
                    Some(json!([name(ctx, item, "item_")?, sockets(ctx, augments, handle?)]))
                })
                .collect();
            Some(json!({
                "hero": int(resource, &format!("m_vecPlayerTeamData.{slot:04}.m_nSelectedHeroID"))?,
                "souvenirs": souvenirs,
                "items": items,
                "lives": int(mode, &format!("{data}.m_nLivesPuchased")),
                "livesLeft": int(mode, &format!("{data}.m_nRespawnsLeft")),
                "rerolls": int(mode, &format!("{data}.m_nRerollsPurchased")),
                "tomes": int(mode, &format!("{data}.m_nTomesPuchased")),
                "tickets": int(mode, &format!("{data}.m_nCarnivalTickets")),
            }))
        })
        .collect();

    let mut stars = (0, 0);
    for i in 0..uint(mode, "m_vecRoundProgress").unwrap_or(0) {
        let at = format!("m_vecRoundProgress.{i:04}");
        let earned = int(mode, &format!("{at}.m_nStarsEarned")).unwrap_or(-1);
        if earned >= 0 {
            stars.0 += earned;
            stars.1 += int(mode, &format!("{at}.m_nMaxStars")).unwrap_or(0);
        }
    }
    Some(json!({
        "difficulty": int(rules, "m_pGameRules.m_nCustomGameDifficulty"),
        "round": int(mode, "m_nCurrentRoundNumber"),
        "stars": [stars.0, stars.1],
        "players": players,
    }))
}

/// The Augments in one item: [name, rarity from 1 (Common) to 4 (Legendary), curse or null].
fn sockets(ctx: &Context, manager: &Entity, item: u32) -> Vec<Value> {
    let Some(at) = (0..uint(manager, "m_vecItemState").unwrap_or(0))
        .map(|i| format!("m_vecItemState.{i:04}"))
        .find(|at| uint(manager, &format!("{at}.m_hItem")) == Some(item))
    else {
        return vec![];
    };
    (0..uint(manager, &format!("{at}.m_vecSocketState")).unwrap_or(0))
        .filter_map(|i| {
            let augment = entity(ctx, uint(manager, &format!("{at}.m_vecSocketState.{i:04}.m_hAffix")))?;
            let id = uint(augment, "m_nEldritchAffixID").unwrap_or(0) / 2;
            Some(json!([name(ctx, augment, "item_dark_carnival_affix_")?, int(augment, "m_iLevel"), curse(&AUGMENT_CURSES, id)]))
        })
        .collect()
}

#[derive(Default)]
struct Reader;

#[observer]
#[uses_all]
impl Reader {
    #[on_stop]
    fn stop(&mut self, ctx: &Context) -> ObserverResult {
        println!("{}", read(ctx).unwrap_or(Value::Null));
        Ok(())
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: midway-replays <replay.dem>")?;
    let mut parser = Parser::from_reader(BufReader::new(File::open(path)?))?;
    parser.register_observer::<Reader>();
    parser.run_to_end()?;
    Ok(())
}
