//! Spells that wait outside the decks until a card reaches them. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, event, manifest_with_collection, minion, pass, play_site,
    scenario_with_collection, spell, state, summon, unit, with,
};
use serde_json::{Value, json};
use sorcery_engine::contract::Seat;
use sorcery_engine::session::Session;

const PLAIN: [&str; 6] = ["plain"; 6];

fn offers(session: &Session) -> Vec<Value> {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .map(|action| action.descriptor.clone())
        .collect()
}

fn refuse(session: &mut Session) -> Option<()> {
    act(session, |d| {
        d["kind"] == "choose-ability-may" && d["accept"] == false
    })
    .map(|_| ())
}

fn left(session: &Session) -> usize {
    state(session)["players"]["north"]["collection"]
        .as_array()
        .map_or(0, Vec::len)
}

fn kit_cards() -> Value {
    json!({
        "kit":spell("artifact", &json!({"sacrificeToCastOrdinaryFromCollection":true})),
        "helper":minion(&json!({"ordinary":true})),
        "noble":minion(&json!({})),
        "dear":minion(&json!({"ordinary":true,"manaCost":9})),
        "balm":spell("magic", &json!({"ordinary":true,
            "effectProgram":{"effects":[{"op":"heal","who":"controller","amount":1}]}})),
    })
}

fn equip(session: &mut Session) -> Option<(Value, Value)> {
    play_site(session, "land", "C4")?;
    let bearer = summon(session, "plain", "C4", None)?;
    let (cast, _) = act(session, |d| {
        d["kind"] == "cast-artifact" && d["bearer"]["instanceId"] == bearer
    })?;
    Some((bearer, cast["cardInstanceId"].clone()))
}

#[test]
fn a_carried_artifact_is_given_up_for_one_ordinary_spell_its_bearer_casts() {
    scenario_with_collection(
        &kit_cards(),
        &["land"; 6],
        &["kit", "plain", "plain", "plain", "kit", "plain"],
        &["helper", "noble", "dear", "balm"],
        |session| {
            let (bearer, kit) = equip(session)?;
            let seen =
                |seat| session.public_view(seat).unwrap()["players"]["north"]["collection"].clone();
            assert_eq!(seen(Seat::South), json!(4));
            assert_eq!(seen(Seat::North).as_array().unwrap().len(), 4);
            act(session, |d| {
                d["kind"] == "activate-program" && d["sourceInstanceId"] == kit
            })?;
            assert!(
                state(session)["realm"]["artifacts"]
                    .as_array()
                    .is_none_or(Vec::is_empty)
            );
            checkpoint(session);
            let offered = offers(session);
            for offer in &offered {
                if offer["kind"] == "choose-ability-may" {
                    continue;
                }
                assert_eq!(offer["casterInstanceId"], bearer);
                assert!(
                    offer["cardId"] == "helper" || offer["cardId"] == "balm",
                    "{offer}"
                );
            }
            assert!(offered.iter().any(|offer| offer["cardId"] == "balm"));
            let helper = summon(session, "helper", "C4", None)?;
            assert!(unit(session, &helper).is_some());
            assert_eq!(left(session), 3);
            assert!(
                offers(session)
                    .iter()
                    .any(|offer| offer["kind"] == "end-turn")
            );
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_magic_from_the_collection_ends_the_offer_and_so_does_a_refusal() {
    for refusal in [false, true] {
        scenario_with_collection(
            &kit_cards(),
            &["land"; 6],
            &["kit", "plain", "plain", "plain", "kit", "plain"],
            &["helper", "noble", "dear", "balm"],
            |session| {
                let (_, kit) = equip(session)?;
                act(session, |d| {
                    d["kind"] == "activate-program" && d["sourceInstanceId"] == kit
                })?;
                if refusal {
                    refuse(session)?;
                } else {
                    act(session, |d| {
                        d["kind"] == "cast-magic" && d["cardId"] == "balm"
                    })?;
                }
                assert_eq!(left(session), if refusal { 4 } else { 3 });
                assert!(
                    offers(session)
                        .iter()
                        .any(|offer| offer["kind"] == "end-turn")
                );
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn nothing_to_cast_means_nothing_to_give_up() {
    scenario_with_collection(
        &kit_cards(),
        &["land"; 6],
        &["kit", "plain", "helper", "balm", "kit", "plain"],
        &["noble", "dear"],
        |session| {
            equip(session)?;
            assert!(
                !offers(session)
                    .iter()
                    .any(|offer| offer["kind"] == "activate-program")
            );
            Some(())
        },
    );
}

#[test]
fn a_site_with_enough_affinity_calls_one_named_minion_onto_itself() {
    let pit = json!({"cardType":"site","elements":["fire"],"genesisProgram":{"effects":[
        {"op":"cast-from-collection","card":"hound","requires":{"affinity":"fire","atLeast":2}}]}});
    scenario_with_collection(
        &json!({"pit":pit,"hound":minion(&json!({})),"noble":minion(&json!({}))}),
        &["pit", "pit", "pit", "land", "land", "pit"],
        &PLAIN,
        &["hound", "hound", "noble"],
        |session| {
            play_site(session, "pit", "C4")?;
            assert!(
                offers(session)
                    .iter()
                    .any(|offer| offer["kind"] == "end-turn")
            );
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "pit", "C3")?;
            checkpoint(session);
            for offer in offers(session) {
                assert!(
                    offer["kind"] == "choose-ability-may"
                        || offer["cardId"] == "hound" && offer["cell"] == "C3",
                    "{offer}"
                );
            }
            summon(session, "hound", "C3", None)?;
            assert_eq!(left(session), 2);
            assert!(
                offers(session)
                    .iter()
                    .any(|offer| offer["kind"] == "end-turn")
            );
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_trap_rolls_an_artifact_out_of_the_collection() {
    let maw = json!({"cardType":"site","elements":["earth"],"trap":true,"activatedProgram":{
        "limit":"once-per-game","program":{"effects":[
            {"op":"choose-direction"},{"op":"roll-from-collection","card":"ball"}]}}});
    let ball = with(
        spell("artifact", &json!({})),
        &json!({"cannotBeCarried":true,
            "tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath":4}),
    );
    scenario_with_collection(
        &json!({"maw":maw,"ball":ball}),
        &["maw", "land", "maw", "land", "maw", "land"],
        &PLAIN,
        &["ball"],
        |session| {
            play_site(session, "maw", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            let here = summon(session, "plain", "C4", None)?;
            let there = summon(session, "plain", "C3", None)?;
            act(session, |d| d["kind"] == "activate-program")?;
            let (_, events) = act(session, |d| d["shotDirection"] == "south")?;
            assert!(event(&events, "artifact-rolled-from-collection").is_some());
            assert!(unit(session, &here).is_none() && unit(session, &there).is_none());
            let now = state(session);
            assert_eq!(now["realm"]["artifacts"].as_array()?.len(), 1);
            assert_eq!(now["players"]["north"]["avatar"]["life"], 16);
            assert_eq!(left(session), 0);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_collection_holds_at_most_ten_spells() {
    let cards = json!({"helper":minion(&json!({}))});
    let build = |collection: &[&str]| {
        Session::new(&manifest_with_collection(
            1,
            &cards,
            &["land"; 6],
            &PLAIN,
            collection,
        ))
    };
    assert!(build(&["helper"; 10]).is_ok());
    assert!(build(&["helper"; 11]).is_err());
    assert!(build(&["helper", "land"]).is_err());
}

#[test]
fn a_site_thaws_one_marked_minion_that_arrives_disabled() {
    let thaw = json!({"cardType":"site","elements":[],"genesisProgram":{"effects":[
        {"op":"cast-marked-from-collection","subtype":"Beast"}]}});
    let beast = |marked: bool, subtype: &str| {
        let mut card = minion(&json!({"subtypes":[subtype],"genesisDrawSpells":1,"charge":true}));
        if marked {
            card["collectionMark"] = json!(true);
        }
        card
    };
    scenario_with_collection(
        &json!({"thaw":thaw,"old":beast(true, "Beast"),"young":beast(false, "Beast"),
            "knight":beast(true, "Mortal")}),
        &["land", "thaw", "land", "thaw", "land", "thaw"],
        &PLAIN,
        &["old", "young", "knight"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "thaw", "C3")?;
            checkpoint(session);
            for offer in offers(session) {
                assert!(
                    offer["kind"] == "choose-ability-may"
                        || offer["cardId"] == "old" && offer["cell"] == "C3",
                    "{offer}"
                );
            }
            let hand = |session: &Session| {
                session.public_view(Seat::North).unwrap()["players"]["north"]["hand"].clone()
            };
            let before = hand(session);
            let old = summon(session, "old", "C3", None)?;
            assert_eq!(hand(session), before, "its Genesis doesn't happen");
            assert_eq!(left(session), 2);
            let disabled = |session: &Session| {
                session.public_view(Seat::North).unwrap()["realm"]["units"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|unit| unit["instanceId"] == old)
                    .unwrap()["disabled"]
                    == true
            };
            assert!(disabled(session));
            checkpoint(session);
            pass(session, "atlas")?;
            assert!(disabled(session));
            pass(session, "atlas")?;
            assert!(!disabled(session));
            Some(())
        },
    );
}
