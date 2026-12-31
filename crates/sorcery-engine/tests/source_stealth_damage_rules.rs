//! A minion whose own ability deals damage loses its Stealth there and then: before any Deathrite,
//! even when the damage is prevented, but not when nobody is hit.

#[path = "common/turn_programs.rs"]
mod turn_programs;

use serde_json::{Value, json};
use turn_programs::{act, checkpoint, end_turn, minion, opened, state, unit};

const GENESIS: &str = "genesisProgram";
const START: &str = "atStartOfControllerTurnProgram";
const END: &str = "atEndOfControllerTurnProgram";

/// North's stealthed source acts at `when`, beside its own minion `other` if there is one. Returns
/// the event types of that action and whether the source still has Stealth.
fn source_acts(source: &Value, when: &str, other: Option<&Value>) -> (Vec<String>, bool) {
    let mut facts = minion(&json!({"stealth":true}));
    for (key, value) in source.as_object().unwrap() {
        facts[key] = value.clone();
    }
    let mut session = opened(
        &["source", "other", "other"],
        &json!({"source":facts,"other":minion(other.unwrap_or(&json!({})))}),
    );
    if other.is_some() {
        act(&mut session, |d| {
            d["kind"] == "summon-minion" && d["cardId"] == "other"
        });
    }
    let (summoned, mut receipt) = act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == "source"
    });
    let id = summoned["cardInstanceId"].clone();
    if when != GENESIS {
        assert_eq!(unit(&session, &id).unwrap()["stealthed"], true);
        receipt = end_turn(&mut session);
    }
    if when == START {
        act(&mut session, |d| {
            d["kind"] == "draw" && d["zone"] == "atlas"
        });
        act(&mut session, |d| d["kind"] == "play-site");
        receipt = end_turn(&mut session);
        if state(&session)["phase"] == "start-turn" {
            receipt = act(&mut session, |d| d["kind"] == "resolve-start-turn-trigger").1;
        }
    }
    checkpoint(&mut session);
    let stealthed = unit(&session, &id).unwrap()["stealthed"] == true;
    let kinds = receipt.events.iter().map(|event| event.event_type.clone());
    (kinds.collect(), stealthed)
}

fn at(kinds: &[String], kind: &str) -> usize {
    kinds
        .iter()
        .position(|found| found == kind)
        .unwrap_or_else(|| panic!("missing {kind} in {kinds:?}"))
}

/// Damages the other minions here, then draws a site.
fn program(when: &str) -> Value {
    json!({when:{"effects":[
        {"op":"damage","amount":1,"recipients":{"query":{
            "area":"source","kind":"minion","excludeSource":true}}},
        {"op":"draw","zone":"atlas","count":1}]}})
}

#[test]
fn stealth_ends_at_the_damage_before_a_deathrite() {
    let heir = json!({"defense":1,"deathriteDrawSpells":true});
    for when in [GENESIS, START, END] {
        let (kinds, stealthed) = source_acts(&program(when), when, Some(&heir));
        assert!(!stealthed);
        assert!(at(&kinds, "damage-dealt") < at(&kinds, "stealth-lost"));
        assert!(at(&kinds, "stealth-lost") < at(&kinds, "spell-drawn"));
        assert!(at(&kinds, "spell-drawn") < at(&kinds, "site-drawn"));
    }
}

#[test]
fn prevented_damage_ends_stealth_and_damage_to_nobody_does_not() {
    for when in [GENESIS, START, END] {
        let (kinds, stealthed) = source_acts(&program(when), when, Some(&json!({"ward":true})));
        assert!(!stealthed);
        assert!(at(&kinds, "ward-broken") < at(&kinds, "stealth-lost"));
        assert!(at(&kinds, "stealth-lost") < at(&kinds, "site-drawn"));

        let (kinds, stealthed) = source_acts(&program(when), when, None);
        assert!(stealthed);
        at(&kinds, "site-drawn");
    }
}

#[test]
fn the_older_damage_facts_end_stealth_too() {
    let heir = json!({"defense":1,"deathriteDrawSpells":true});
    for (fact, when) in [
        ("genesisDamageEachOtherUnitHere", GENESIS),
        ("atStartOfControllerTurnDamageEachOtherUnitHere", START),
        ("atEndOfControllerTurnDamageEachOtherUnitHere", END),
    ] {
        let (kinds, stealthed) = source_acts(&json!({fact:1}), when, Some(&heir));
        assert!(!stealthed);
        assert!(at(&kinds, "damage-dealt") < at(&kinds, "stealth-lost"));
        assert!(at(&kinds, "stealth-lost") < at(&kinds, "spell-drawn"));
    }
}
