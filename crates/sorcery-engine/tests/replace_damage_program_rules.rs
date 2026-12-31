//! `replace-damage` as a continuous effect in whole games: spells, shots, strikes and the end of
//! the turn. Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, avatar, checkpoint, event, minion, pass, play_site, scenario, spell, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn phoenix() -> Value {
    minion(
        &json!({"attack":4,"defense":4,"elements":["fire"],"charge":true,
        "staticProgram":{"effects":[{"op":"replace-damage","recipients":"self",
            "from":{"element":"fire"},
            "with":{"gain":"power","amount":1,"duration":"this-turn"}}]}}),
    )
}

fn plain() -> Value {
    minion(&json!({"elements":[]}))
}

fn bolt(elements: &Value, times: usize) -> Value {
    let hit = json!({"op":"damage","recipients":"target","amount":3});
    spell(
        "magic",
        &json!({"elements":elements,"effectProgram":{
            "selection":{"kind":"unit","unitKind":"minion","relation":"nearby"},
            "effects":vec![hit; times]}}),
    )
}

fn cast(session: &mut Session, card: &str, id: &Value) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card && d["target"]["instanceId"] == *id
    })
    .map(|(_, events)| events)
}

fn damage(session: &Session, id: &Value) -> Option<u64> {
    unit(session, id)?["damage"].as_u64()
}

/// The power events of the minion, so far as the events show them.
fn gained(events: &Events) -> usize {
    let count = |kind| events.iter().filter(|(event, _)| event == kind).count();
    assert_eq!(count("damage-replaced"), count("power-granted"));
    count("power-granted")
}

#[test]
fn a_fire_spell_gives_power_for_each_hit_until_the_turn_ends() {
    let cards = json!({"phoenix":phoenix(),"plain":plain(),
        "ember":bolt(&json!(["fire"]), 3),"stone":bolt(&json!(["earth"]), 2)});
    let spells = ["phoenix", "ember", "stone", "plain"];
    scenario(&cards, &LAND, &spells, |session| {
        play_site(session, "land", "C4")?;
        let id = summon(session, "phoenix", "C4", None)?;
        let events = cast(session, "ember", &id)?;
        assert_eq!(gained(&events), 3);
        assert!(event(&events, "damage-dealt").is_none());
        assert_eq!(damage(session, &id), Some(0));
        checkpoint(session);
        cast(session, "stone", &id)?;
        assert_eq!(damage(session, &id), Some(6), "it has seven power now");
        checkpoint(session);
        let events = pass(session, "atlas")?;
        assert_eq!(
            events.iter().filter(|(e, _)| e == "power-expired").count(),
            3
        );
        assert_eq!(
            damage(session, &id),
            Some(0),
            "healed before the power ended"
        );
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_shot_that_names_fire_counts_although_its_avatar_has_no_element() {
    for (element, expected) in [("fire", 0), ("air", 2)] {
        let shooter = avatar(
            &json!({"activatedProgram":{"cost":[{"cost":"tap"}],"program":{
            "effects":[{"op":"choose-direction"},
                {"op":"projectile","amount":2,"element":element}]}}}),
        );
        let cards = json!({"avatar":shooter,"phoenix":phoenix(),"plain":plain()});
        scenario(&cards, &LAND, &["phoenix", "plain", "plain"], |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            let id = summon(session, "phoenix", "C3", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C2")?;
            pass(session, "atlas")?;
            act(session, |d| d["kind"] == "activate-program")?;
            let (_, events) = act(session, |d| {
                d["kind"] == "choose-ability-direction" && d["shotDirection"] == "south"
            })?;
            assert_eq!(gained(&events), usize::from(element == "fire"));
            assert_eq!(damage(session, &id), Some(expected), "{element}");
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn a_lethal_fire_striker_gives_power_too_late_for_the_strike_already_being_made() {
    for (elements, survives) in [(json!(["fire"]), true), (json!(["water"]), false)] {
        let burner = minion(&json!({"attack":1,"defense":5,"lethal":true,"elements":elements}));
        let cards = json!({"phoenix":phoenix(),"burner":burner,"plain":plain()});
        scenario(&cards, &LAND, &["phoenix", "burner", "plain"], |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let burner = summon(session, "burner", "C4", None)?;
            pass(session, "atlas")?;
            let id = summon(session, "phoenix", "C4", None)?;
            act(session, |d| {
                d["kind"] == "move-and-attack"
                    && d["unitInstanceId"] == id
                    && d["to"]["cell"] == "C4"
            })?;
            act(session, |d| {
                d["kind"] == "declare-attack" && d["target"]["instanceId"] == burner
            })?;
            let events = act(session, |d| {
                d["kind"] == "close-defend" && d["originalTargetParticipates"] == true
            })?
            .1;
            assert_eq!(gained(&events), usize::from(survives));
            assert_eq!(unit(session, &id).is_some(), survives, "{elements}");
            assert_eq!(
                damage(session, &burner),
                Some(4),
                "struck with four, not five"
            );
            checkpoint(session);
            Some(())
        });
    }
}
