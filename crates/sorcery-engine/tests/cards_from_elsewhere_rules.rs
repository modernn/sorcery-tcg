//! Cards brought in or cast from a collection or a cemetery. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, event, minion, pass, play_site, scenario, scenario_with_collection, spell,
    state, summon, with,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn on_realm(session: &Session, card: &str) -> Vec<Value> {
    state(session)["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|unit| unit["cardId"] == card)
        .cloned()
        .collect()
}

fn kinds(session: &Session, kind: &str) -> usize {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .filter(|action| action.descriptor["kind"] == kind)
        .count()
}

#[test]
fn a_dying_minion_lets_one_in_from_the_collection() {
    let cards = json!({
        "loner":minion(&json!({"deathriteProgram":{"effects":[
            {"op":"choose-card","from":"collection","cards":{"card":"hybrid","kind":"minion"},"optional":true},
            {"op":"bring-in-card","at":"source"}]}})),
        "hybrid":minion(&json!({})),
        "bolt":spell("magic", &json!({"effectProgram":{
            "selection":{"kind":"unit","relation":"anywhere"},
            "effects":[{"op":"damage","amount":3,"recipients":"target"}]}}))});
    for accept in [true, false] {
        scenario_with_collection(
            &cards,
            &LAND,
            &["loner", "bolt", "loner", "bolt", "plain", "plain"],
            &["hybrid"],
            |session| {
                play_site(session, "land", "C4")?;
                let loner = summon(session, "loner", "C4", None)?;
                act(session, |d| {
                    d["kind"] == "cast-magic" && d["target"]["instanceId"] == loner
                })?;
                checkpoint(session);
                assert_eq!(kinds(session, "choose-ability-card"), 2);
                let (_, events) = act(session, |d| {
                    d["kind"] == "choose-ability-card"
                        && d.get("cardInstanceId").is_some() == accept
                })?;
                checkpoint(session);
                let hybrids = on_realm(session, "hybrid");
                assert_eq!(hybrids.len(), usize::from(accept));
                assert!(on_realm(session, "loner").is_empty());
                if accept {
                    assert_eq!(hybrids[0]["location"], "C4");
                    assert_eq!(event(&events, "minion-summoned")?["token"], false);
                }
                Some(())
            },
        );
    }
}

#[test]
fn a_dead_minion_comes_back_nearby() {
    let cards = json!({
        "plain":minion(&json!({"subtypes":["Beast"]})),
        "thrall":minion(&json!({"subtypes":["Undead"]})),
        "call":spell("magic", &json!({"effectProgram":{"effects":[
            {"op":"choose-card","from":"any-cemetery","cards":{"kind":"minion","subtypes":["Undead"]}},
            {"op":"bring-in-card","at":"near-source"}]}})),
        "bolt":spell("magic", &json!({"effectProgram":{
            "selection":{"kind":"unit","relation":"anywhere"},
            "effects":[{"op":"damage","amount":3,"recipients":"target"}]}}))});
    scenario(
        &cards,
        &LAND,
        &["thrall", "bolt", "call", "call", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            let thrall = summon(session, "thrall", "C4", None)?;
            act(session, |d| {
                d["kind"] == "cast-magic" && d["target"]["instanceId"] == thrall
            })?;
            assert!(on_realm(session, "thrall").is_empty());
            act(session, |d| {
                d["kind"] == "cast-magic" && d["cardId"] == "call"
            })?;
            checkpoint(session);
            assert_eq!(common::offered(session), ["C3", "C4"]);
            common::choose(session, "C3")?;
            checkpoint(session);
            assert_eq!(on_realm(session, "thrall")[0]["location"], "C3");
            Some(())
        },
    );
}

#[test]
fn a_site_brings_back_a_weapon() {
    let cards = json!({
        "field":{"cardType":"site","elements":["earth"],"genesisProgram":{"effects":[
            {"op":"choose-card","from":"any-cemetery","cards":{"kind":"artifact","subtypes":["Weapon"]}},
            {"op":"bring-in-card","at":"source"}]}},
        "sword":spell("artifact", &json!({"subtypes":["Weapon"],"bearerPowerBonus":1})),
        "smash":spell("magic", &json!({"destroyTargetArtifact":true}))});
    scenario(
        &cards,
        &["field", "land", "field", "land", "land", "land"],
        &["sword", "smash", "sword", "smash", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            act(session, |d| d["kind"] == "cast-artifact")?;
            act(session, |d| {
                d["kind"] == "cast-magic" && d["cardId"] == "smash"
            })?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            let events = play_site(session, "field", "C3")?;
            checkpoint(session);
            let brought = event(&events, "artifact-brought-in").unwrap();
            assert_eq!(brought["location"], json!({"cell":"C3","region":"surface"}));
            Some(())
        },
    );
}

#[test]
fn a_spell_cast_from_the_cemetery_is_banished() {
    let ghost = spell(
        "magic",
        &json!({"castFromCemeteryThenBanished":true,"effectProgram":{"effects":[
            {"op":"heal","amount":1,"who":"controller"}]}}),
    );
    let cards = json!({"ghost":ghost});
    scenario(
        &cards,
        &LAND,
        &["ghost", "ghost", "plain", "plain", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            act(session, |d| {
                d["kind"] == "cast-magic" && d["cardId"] == "ghost"
            })?;
            let held = kinds(session, "cast-magic");
            assert!(held >= 1);
            let dead = state(session)["players"]["north"]["cemetery"][0]["instanceId"].clone();
            act(session, |d| {
                d["kind"] == "cast-magic" && d["cardInstanceId"] == dead
            })?;
            checkpoint(session);
            assert!(
                state(session)["players"]["north"]["cemetery"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(kinds(session, "cast-magic"), held - 1);
            Some(())
        },
    );
}

#[test]
fn a_mage_casts_a_dead_spell_once() {
    let cards = json!({
        "mage":minion(&json!({"spellcaster":true,"genesisProgram":{"effects":[
            {"op":"cast-card","from":"any-cemetery","cards":{"kind":"magic","rarity":"ordinary"},
             "bySource":true,"thenBanished":true}]}})),
        "heal":spell("magic", &with(json!({"rarity":"ordinary","ordinary":true}), &json!({"effectProgram":{"effects":[
            {"op":"heal","amount":1,"who":"controller"}]}})))});
    for accept in [true, false] {
        scenario(
            &cards,
            &LAND,
            &["mage", "heal", "mage", "plain", "plain", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                act(session, |d| {
                    d["kind"] == "cast-magic" && d["cardId"] == "heal"
                })?;
                let mage = summon(session, "mage", "C4", None)?;
                checkpoint(session);
                assert_eq!(kinds(session, "cast-magic"), 1);
                assert_eq!(kinds(session, "end-turn"), 0);
                if accept {
                    act(session, |d| {
                        d["kind"] == "cast-magic" && d["casterInstanceId"] == mage
                    })?;
                } else {
                    act(session, |d| d["kind"] == "choose-ability-may")?;
                }
                checkpoint(session);
                let left = state(session)["players"]["north"]["cemetery"]
                    .as_array()
                    .unwrap()
                    .len();
                assert_eq!(left, usize::from(!accept));
                assert_eq!(kinds(session, "end-turn"), 1);
                Some(())
            },
        );
    }
}

#[test]
fn a_haunt_rises_burrowed() {
    let cards = json!({
        "haunt":minion(&json!({"burrowing":true,"castPlace":"burrowed",
            "castFromCemetery":true,"summonToAnySite":false})),
        "quake":minion(&json!({"genesisProgram":{"effects":[
            {"op":"destroy","recipients":{"query":{"area":{"realm":{}},"kind":"minion","excludeSource":true}}}]}}))});
    scenario(
        &cards,
        &LAND,
        &["haunt", "quake", "haunt", "quake", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let below = |d: &Value| {
                d["kind"] == "summon-minion"
                    && d["cardId"] == "haunt"
                    && d["region"] == "underground"
            };
            assert!(session.legal_actions().unwrap().iter().all(|action| {
                action.descriptor["kind"] != "summon-minion"
                    || action.descriptor["cardId"] != "haunt"
                    || action.descriptor["region"] == "underground"
            }));
            let (first, _) = act(session, below)?;
            summon(session, "quake", "C4", None)?;
            assert!(on_realm(session, "haunt").is_empty());
            act(session, |d| {
                below(d) && d["cardInstanceId"] == first["cardInstanceId"]
            })?;
            checkpoint(session);
            assert_eq!(on_realm(session, "haunt")[0]["region"], "underground");
            Some(())
        },
    );
}

#[test]
fn a_mortal_is_joined_by_a_knight_from_the_hand() {
    let cards = json!({
        "mortal":minion(&json!({"subtypes":["Mortal"],"ordinary":true})),
        "plain":minion(&json!({"subtypes":["Beast"]})),
        "sir":minion(&json!({"subtypes":["Mortal"],"nameWords":["Sir"]})),
        "rite":spell("magic", &json!({"alsoCastBy":["*"],"effectProgram":{"effects":[
            {"op":"choose-unit","relation":"anywhere","kind":"minion","alliedOnly":true,
             "ordinary":true,"subtype":"Mortal"},
            {"op":"choose-card","from":"hand","optional":true,
             "cards":{"kind":"minion","subtypes":["Knight"],"orNameWords":["Dame","Sir"]}},
            {"op":"bring-in-card","at":"chosen"}]}}))});
    scenario(
        &cards,
        &LAND,
        &["mortal", "sir", "rite", "sir", "plain", "rite"],
        |session| {
            play_site(session, "land", "C4")?;
            let mortal = summon(session, "mortal", "C4", None)?;
            summon(session, "sir", "C4", None)?;
            pass(session, "spellbook")?;
            play_site(session, "land", "C1")?;
            pass(session, "spellbook")?;
            if kinds(session, "summon-minion") == 0 {
                return None;
            }
            let (_, _) = act(session, |d| {
                d["kind"] == "cast-magic"
                    && d["cardId"] == "rite"
                    && d["casterInstanceId"] == mortal
            })?;
            act(session, |d| d["kind"] == "choose-ability")?;
            act(session, |d| {
                d["kind"] == "choose-ability-card" && d.get("cardInstanceId").is_some()
            })?;
            checkpoint(session);
            let sirs = on_realm(session, "sir");
            assert_eq!(sirs.len(), 2);
            assert!(sirs.iter().all(|sir| sir["location"] == "C4"));
            Some(())
        },
    );
}

#[test]
fn a_thief_takes_what_another_carries() {
    let cards = json!({
        "thief":minion(&json!({"picksUpCarriedArtifactsCosting":1})),
        "ring":spell("artifact", &json!({"manaCost":1,"bearerPowerBonus":1})),
        "crown":spell("artifact", &json!({"manaCost":2,"bearerPowerBonus":1}))});
    scenario(
        &cards,
        &LAND,
        &["thief", "ring", "crown", "plain", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "spellbook")?;
            play_site(session, "land", "C3")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C2")?;
            pass(session, "atlas")?;
            play_site(session, "land", "B4")?;
            let plain = summon(session, "plain", "C4", None)?;
            let carried = |card: &'static str| {
                let plain = plain.clone();
                move |d: &Value| {
                    d["kind"] == "cast-artifact"
                        && d["cardId"] == card
                        && d["bearer"]["instanceId"] == plain
                }
            };
            let (ring, _) = act(session, carried("ring"))?;
            act(session, carried("crown"))?;
            let thief = summon(session, "thief", "C4", None)?;
            act(session, |d| {
                d["kind"] == "pick-up-artifacts" && d["unit"]["instanceId"] == thief
            })?;
            checkpoint(session);
            let artifacts = state(session)["realm"]["artifacts"].clone();
            for artifact in artifacts.as_array()? {
                let bearer = if artifact["instanceId"] == ring["cardInstanceId"] {
                    &thief
                } else {
                    &plain
                };
                assert!(
                    artifact.to_string().contains(bearer.as_str()?),
                    "{artifact}"
                );
            }
            Some(())
        },
    );
}
