//! Steps a card makes units take, and limits on who may cast, target or be cast where. Every
//! fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, event, manifest, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

const LAKE: &str = "lake";

fn lake() -> Value {
    json!({"cardType":"site","elements":["water"]})
}

fn activate(
    session: &mut Session,
    source: &Value,
    target: Option<&Value>,
) -> Option<common::Events> {
    act(session, |d| {
        d["kind"] == "activate-program"
            && d["sourceInstanceId"] == *source
            && target.is_none_or(|id| d["target"]["instanceId"] == *id)
    })
    .map(|(_, events)| events)
}

fn legal(session: &Session, predicate: impl Fn(&Value) -> bool) -> Vec<Value> {
    session
        .legal_actions()
        .unwrap()
        .into_iter()
        .map(|action| action.descriptor.clone())
        .filter(|descriptor| predicate(descriptor))
        .collect()
}

fn lure() -> Value {
    minion(
        &json!({"activatedProgram":{"limit":"once-per-turn","program":{
        "selection":{"kind":"unit","unitKind":null,"relation":"nearby","controller":"enemy"},
        "effects":[{"op":"step","recipients":"target","within":"closer-to-source","layer":"same"},
            {"op":"tap","recipients":"target"}]}}}),
    )
}

#[test]
fn a_nearby_enemy_steps_closer_and_is_tapped() {
    for held in [false, true] {
        scenario(
            &json!({"lure":lure(), "rock":minion(&json!({"immobile":true}))}),
            &["land"; 6],
            &["lure", "rock", "plain", "plain", "rock", "lure"],
            |session| {
                play_site(session, "land", "C4")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                let prey = summon(session, if held { "rock" } else { "plain" }, "C4", None)?;
                pass(session, "spellbook")?;
                play_site(session, "land", "C3")?;
                let friend = summon(session, "plain", "C3", None)?;
                let lure = summon(session, "lure", "C3", None)?;
                let uses = legal(session, |d| d["kind"] == "activate-program");
                assert_eq!(uses.len(), 1, "no ally and no far Avatar: {uses:?}");
                assert_ne!(uses[0]["target"]["instanceId"], friend);
                let events = activate(session, &lure, Some(&prey))?;
                assert_eq!(event(&events, "unit-stepped").is_some(), !held);
                let stood = unit(session, &prey)?;
                assert_eq!(stood["location"], if held { "C4" } else { "C3" });
                assert_eq!(stood["tapped"], true);
                assert!(legal(session, |d| d["kind"] == "activate-program").is_empty());
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_ship_steps_onto_neighbouring_water_once_a_turn() {
    let ship = minion(
        &json!({"activatedProgram":{"limit":"once-per-turn","program":{
            "effects":[{"op":"step","recipients":"source","within":"adjacent-water-site","layer":"any"}]
        }}}),
    );
    scenario(
        &json!({"lake":lake(), "ship":ship}),
        &["land", LAKE, "land", LAKE, "land", LAKE],
        &["ship", "plain", "plain", "ship", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let ship = summon(session, "ship", "C4", None)?;
            let events = activate(session, &ship, None)?;
            assert!(event(&events, "unit-stepped").is_none(), "no water yet");
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, LAKE, "C3")?;
            activate(session, &ship, None)?;
            let stood = unit(session, &ship)?;
            assert_eq!(
                (&stood["location"], &stood["region"], &stood["tapped"]),
                (&json!("C3"), &json!("surface"), &json!(false))
            );
            assert!(legal(session, |d| d["kind"] == "activate-program").is_empty());
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_call_gathers_minions_onto_water_and_then_sinks_them() {
    let call = spell(
        "magic",
        &json!({"effectProgram":{
        "selection":{"kind":"site","relation":"anywhere","terrain":"water"},
        "effects":[
            {"op":"step","within":"onto-target","layer":"same","recipients":{"query":
                {"area":"location","relation":"adjacent","kind":"minion"}}},
            {"op":"submerge","recipients":{"query":{"area":"location","kind":"minion"}}}]}}),
    );
    scenario(
        &json!({"lake":lake(), "call":call, "rock":minion(&json!({"immobile":true})),
            "eel":minion(&json!({"submerge":true}))}),
        &["land", LAKE, "land", LAKE, "land", LAKE],
        &["call", "rock", "eel", "plain", "plain", "call"],
        |session| {
            play_site(session, "land", "C4")?;
            let rock = summon(session, "rock", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let plain = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, LAKE, "C3")?;
            let eel = summon(session, "eel", "C4", None)?;
            let (_, events) = act(session, |d| {
                d["kind"] == "cast-magic" && d["cardId"] == "call"
            })?;
            assert_eq!(
                events
                    .iter()
                    .filter(|(kind, _)| kind == "unit-stepped")
                    .count(),
                2
            );
            assert_eq!(unit(session, &rock)?["location"], "C4");
            let eel = unit(session, &eel)?;
            assert_eq!(
                (&eel["location"], &eel["region"]),
                (&json!("C3"), &json!("underwater"))
            );
            assert!(
                unit(session, &plain).is_none(),
                "it cannot live under water"
            );
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn magic_can_neither_target_nor_hurt_it() {
    let bolt = spell(
        "magic",
        &json!({"effectProgram":{"selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
            "effects":[{"op":"damage","amount":1,"recipients":"target"}]}}),
    );
    let storm = spell(
        "magic",
        &json!({"effectProgram":{"effects":[{"op":"damage","amount":2,
            "recipients":{"query":{"area":{"realm":{}},"kind":"minion"}}}]}}),
    );
    let proof = minion(&json!({"cannotBeTargetedByMagic":true,"preventsDamageFrom":"magic"}));
    scenario(
        &json!({"bolt":bolt, "storm":storm, "proof":proof, "lure":lure()}),
        &["land"; 6],
        &["bolt", "storm", "proof", "plain", "lure", "proof"],
        |session| {
            play_site(session, "land", "C4")?;
            let proof = summon(session, "proof", "C4", None)?;
            let plain = summon(session, "plain", "C4", None)?;
            let aimed = legal(session, |d| d["cardId"] == "bolt");
            aimed.first()?;
            assert_eq!(aimed.len(), 1, "not even its own controller's Magic");
            assert_eq!(aimed[0]["target"]["instanceId"], plain);
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            act(session, |d| d["cardId"] == "storm")?;
            assert_eq!(unit(session, &plain)?["damage"], 2);
            assert_eq!(unit(session, &proof)?["damage"], 0);
            let lure = summon(session, "lure", "C4", None)?;
            activate(session, &lure, Some(&proof))?;
            assert_eq!(unit(session, &proof)?["tapped"], true, "an ability may");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_loner_is_cast_only_away_from_allies() {
    scenario(
        &json!({"loner":minion(&json!({"mustBeCastAwayFromAllies":true}))}),
        &["land"; 6],
        &["loner", "plain", "loner", "plain", "plain", "plain"],
        |session| {
            let places = |session: &Session| {
                legal(session, |d| {
                    d["kind"] == "summon-minion" && d["cardId"] == "loner"
                })
                .iter()
                .map(|d| d["cell"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
            };
            play_site(session, "land", "C4")?;
            assert!(places(session).is_empty(), "the Avatar is an ally");
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            (!places(session).is_empty()).then_some(())?;
            assert!(places(session).iter().all(|cell| cell == "C1"));
            summon(session, "plain", "C1", None)?;
            assert!(places(session).is_empty());
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_spell_names_who_else_may_cast_it() {
    let roar = spell(
        "magic",
        &json!({"alsoCastBy":["Beast","Spirit"],
            "effectProgram":{"effects":[{"op":"draw","zone":"atlas","count":1}]}}),
    );
    let kind = |names: Value| minion(&json!({"subtypes":names}));
    scenario(
        &json!({"roar":roar, "bear":kind(json!(["Beast"])), "man":kind(json!(["Mortal"])),
            "plain":kind(json!([]))}),
        &["land"; 6],
        &["roar", "bear", "man", "plain", "roar", "bear"],
        |session| {
            play_site(session, "land", "C4")?;
            let bear = summon(session, "bear", "C4", None)?;
            let man = summon(session, "man", "C4", None)?;
            let casters: Vec<_> = legal(session, |d| d["cardId"] == "roar")
                .iter()
                .map(|d| d["casterInstanceId"].clone())
                .collect();
            assert!(casters.contains(&bear) && !casters.contains(&man));
            act(session, |d| {
                d["cardId"] == "roar" && d["casterInstanceId"] == bear
            })?;
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn one_dead_minion_from_either_cemetery_pays() {
    let witch = minion(&json!({"charge":true,"activatedProgram":{
        "cost":[{"cost":"tap"},{"cost":"banish-one-dead","kind":"minion"}],
        "program":{"selection":{"kind":"location","relation":{"measured":3}},
            "effects":[{"op":"damage","amount":2,
                "recipients":{"query":{"area":"location"}}}]}}}));
    scenario(
        &json!({"witch":witch, "frail":minion(&json!({"defense":1})),
            "purge":spell("magic", &json!({"effectProgram":{"effects":[{"op":"damage","amount":1,
                "recipients":{"query":{"area":{"realm":{}},"kind":"minion"}}}]}}))}),
        &["land"; 6],
        &["witch", "frail", "purge", "plain", "frail", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let own = summon(session, "frail", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let foe = summon(session, "frail", "C4", None)?;
            pass(session, "atlas")?;
            let witch = summon(session, "witch", "C4", None)?;
            assert!(legal(session, |d| d["kind"] == "activate-program").is_empty());
            act(session, |d| d["cardId"] == "purge")?;
            let offers = legal(session, |d| d["kind"] == "activate-program");
            for dead in [&own, &foe] {
                assert!(offers.iter().any(|d| d["banishedInstanceId"] == *dead));
            }
            let (_, events) = act(session, |d| {
                d["kind"] == "activate-program"
                    && d["banishedInstanceId"] == foe
                    && d["targetLocation"]["cell"] == "C4"
            })?;
            assert_eq!(event(&events, "minion-banished")?["instanceId"], foe);
            assert!(unit(session, &witch).is_none(), "three damage in all");
            let after = state(session)["players"].clone();
            assert_eq!(after["south"]["cemetery"], json!([]));
            assert_eq!(after["north"]["cemetery"].as_array().unwrap().len(), 3);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn unsettled_shapes_are_refused() {
    let refused = |card: Value| {
        let encoded = manifest(1, &json!({"plain":card}), &["land"; 3], &["plain"; 3]);
        assert!(Game::from_manifest_json(&encoded).is_err(), "{encoded}");
    };
    let step = |recipients: &str, within: &str, layer: &str| json!({"op":"step","recipients":recipients,"within":within,"layer":layer});
    let ability = |effects: Value| {
        minion(&json!({"activatedProgram":{"limit":"once-per-turn","program":{"effects":effects}}}))
    };
    refused(ability(json!([step("source", "closer-to-source", "same")])));
    refused(ability(json!([step(
        "source",
        "adjacent-water-site",
        "same"
    )])));
    refused(ability(
        json!([step("source", "adjacent-water-site", "any"),
        {"op":"draw","zone":"atlas","count":1}]),
    ));
    refused(minion(&json!({"genesisProgram":{"effects":
        [step("source", "adjacent-water-site", "any")]}})));
    refused(minion(
        &json!({"mustBeCastAwayFromAllies":true,"submerge":true}),
    ));
    for names in [
        json!([]),
        json!(["Spirit", "Beast"]),
        json!("Beast"),
        json!([""]),
    ] {
        refused(spell(
            "magic",
            &json!({"alsoCastBy":names,
                "effectProgram":{"effects":[{"op":"draw","zone":"atlas","count":1}]}}),
        ));
    }
}

#[test]
fn a_start_of_turn_lure_is_ordered_with_another_program() {
    let siren = minion(&json!({"atStartOfControllerTurnProgram":{
        "selection":{"kind":"unit","unitKind":"minion","relation":"nearby","controller":"enemy"},
        "effects":[{"op":"step","recipients":"target","within":"closer-to-source",
            "layer":"same"}]}}));
    let monk = minion(&json!({"atStartOfControllerTurnProgram":{
        "effects":[{"op":"heal","who":"controller","amount":1}]}}));
    scenario(
        &json!({"siren":siren,"monk":monk}),
        &["land"; 6],
        &["siren", "monk", "plain", "siren", "monk", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let prey = summon(session, "plain", "C4", None)?;
            pass(session, "spellbook")?;
            play_site(session, "land", "C3")?;
            summon(session, "siren", "C3", None)?;
            summon(session, "monk", "C4", None)?;
            pass(session, "atlas")?;
            act(session, |d| d["kind"] == "end-turn")?;
            checkpoint(session);
            while act(session, |d| {
                d["kind"] != "draw" && d["kind"] != "end-turn" && d["kind"] != "draw-card"
            })
            .is_some()
                && unit(session, &prey)?["location"] == "C4"
            {}
            assert_eq!(unit(session, &prey)?["location"], "C3");
            Some(())
        },
    );
}
