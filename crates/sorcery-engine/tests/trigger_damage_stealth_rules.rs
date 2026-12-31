//! Damage from a triggered program ends its source's Stealth, before any Deathrite.
//! Every fixture definition is synthetic.

#[path = "common/turn_programs.rs"]
mod common;

use common::{
    act, checkpoint, damage_others_here, end_turn, minion, opened, position, summon, types, unit,
};
use serde_json::{Value, json};
use sorcery_engine::contract::Receipt;
use sorcery_engine::session::Session;

fn hidden(field: &str, effect: &Value) -> Value {
    minion(&json!({"stealth":true, field:{"effects":[effect]}}))
}

fn stealthed(session: &Session, id: &Value) -> bool {
    unit(session, id).expect("source survives")["stealthed"] == true
}

fn mourner() -> Value {
    minion(&json!({"defense":1,"deathriteProgram":{"effects":[
        {"op":"draw","zone":"atlas","count":1}]}}))
}

/// Damages other minions here, so North's own Avatar on C4 is never hit.
fn minions_here() -> Value {
    let mut effect = damage_others_here(1);
    effect["recipients"]["query"]["kind"] = json!("minion");
    effect
}

fn revealed_before_deathrite(receipt: &Receipt, damage: &str) {
    assert!(position(receipt, damage) < position(receipt, "stealth-lost"));
    assert!(position(receipt, "stealth-lost") < position(receipt, "site-drawn"));
}

#[test]
fn end_of_turn_damage_reveals_its_source_only_when_it_hits() {
    let cards = json!({"legion":hidden("atEndOfControllerTurnProgram", &minions_here()),
        "mourner":mourner()});
    for hits in [true, false] {
        let mut session = opened(&["legion", "mourner", "plain"], &cards);
        let legion = summon(&mut session, "legion");
        if hits {
            summon(&mut session, "mourner");
        }
        let receipt = end_turn(&mut session);
        if hits {
            revealed_before_deathrite(&receipt, "end-turn-damage-allocated");
        } else {
            assert!(!types(&receipt).contains(&"stealth-lost"));
        }
        assert_eq!(stealthed(&session, &legion), !hits);
        checkpoint(&mut session);
    }
}

#[test]
fn start_of_turn_damage_reveals_its_source() {
    let cards = json!({"legion":hidden("atStartOfControllerTurnProgram", &minions_here()),
        "mourner":mourner()});
    let mut session = opened(&["legion", "mourner", "plain"], &cards);
    let legion = summon(&mut session, "legion");
    summon(&mut session, "mourner");
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    act(&mut session, |d| {
        d["kind"] == "play-site" && d["cell"] == "C1"
    });
    assert!(stealthed(&session, &legion));
    let receipt = end_turn(&mut session);
    revealed_before_deathrite(&receipt, "start-turn-damage-allocated");
    assert!(!stealthed(&session, &legion));
    checkpoint(&mut session);
}

#[test]
fn genesis_damage_reveals_its_source_even_when_prevented() {
    let cards = json!({"legion":hidden("genesisProgram", &minions_here()),
        "warded":minion(&json!({"ward":true}))});
    for hits in [true, false] {
        let mut session = opened(&["legion", "warded", "plain"], &cards);
        if hits {
            summon(&mut session, "warded");
        }
        let legion = summon(&mut session, "legion");
        assert_eq!(stealthed(&session, &legion), !hits);
        checkpoint(&mut session);
    }
}

#[test]
fn triggered_damage_counts_as_interacting_without_stealth_too() {
    let cards = json!({"legion":minion(&json!({
        "genesisProgram":{"effects":[minions_here()]}}))});
    for hits in [true, false] {
        let mut session = opened(&["legion", "plain", "plain"], &cards);
        if hits {
            summon(&mut session, "plain");
        }
        let legion = summon(&mut session, "legion");
        let marked = unit(&session, &legion).unwrap()["lastInteractedTurn"].is_number();
        assert_eq!(marked, hits);
        checkpoint(&mut session);
    }
}
