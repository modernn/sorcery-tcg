//! A minion that draws a spell only it may cast, and an artifact minion that nothing disables or
//! moves. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, event, manifest, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn scribe() -> Value {
    minion(&json!({"spellcaster":true,"genesisProgram":{"effects":[{"op":"draw-held-spell"}]}}))
}

fn casters(session: &Session, card: &Value) -> Vec<Value> {
    let mut casters: Vec<_> = session
        .legal_actions()
        .unwrap()
        .iter()
        .filter(|action| action.descriptor["cardInstanceId"] == *card)
        .map(|action| action.descriptor["casterInstanceId"].clone())
        .collect();
    casters.dedup();
    casters
}

#[test]
fn a_held_spell_is_cast_by_its_minion_alone() {
    let scrap = spell(
        "magic",
        &json!({"effectProgram":{"effects":[{"op":"draw","zone":"spellbook","count":1}]}}),
    );
    for card in ["plain", "scrap"] {
        scenario(
            &json!({"scribe":scribe(),"scrap":scrap}),
            &LAND,
            &["scribe", "plain", "scrap", "scribe", "plain", "scrap"],
            |session| {
                play_site(session, "land", "C4")?;
                let before = state(session);
                let (_, events) = act(session, |d| {
                    d["kind"] == "summon-minion" && d["cardId"] == "scribe"
                })?;
                let after = state(session);
                let held = after["heldSpells"][0].clone();
                (held["card"]["cardId"] == card).then_some(())?;
                let id = held["card"]["instanceId"].clone();
                assert_eq!(event(&events, "spell-drawn").unwrap()["heldBySource"], true);
                let size = |state: &Value, at: &str| {
                    state["players"]["north"][at].as_array().unwrap().len()
                };
                assert_eq!(size(&after, "spellbook") + 1, size(&before, "spellbook"));
                let hand = after["players"]["north"]["hand"]["spellbook"]
                    .as_array()
                    .unwrap()
                    .clone();
                assert!(hand.iter().all(|card| card["instanceId"] != id));
                assert_eq!(
                    casters(session, &id),
                    [held["holder"]["instanceId"].clone()]
                );
                checkpoint(session);
                act(session, |d| d["cardInstanceId"] == id)?;
                let done = state(session);
                assert!(done.get("heldSpells").is_none());
                if card == "plain" {
                    assert!(unit(session, &id).is_some());
                } else {
                    assert!(
                        done["players"]["north"]["cemetery"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|card| card["instanceId"] == id)
                    );
                }
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_held_spell_is_buried_once_its_minion_has_left() {
    let kill = spell(
        "magic",
        &json!({"effectProgram":{
        "selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
        "effects":[{"op":"destroy","recipients":"target"}]}}),
    );
    scenario(
        &json!({"scribe":scribe(),"kill":kill}),
        &LAND,
        &["scribe", "kill", "plain", "scribe", "kill", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let scribe = summon(session, "scribe", "C4", None)?;
            let held = state(session)["heldSpells"][0]["card"]["instanceId"].clone();
            act(session, |d| {
                d["kind"] == "cast-magic"
                    && d["cardInstanceId"] != held
                    && d["target"]["instanceId"] == scribe
            })?;
            let after = state(session);
            assert!(after.get("heldSpells").is_none());
            assert!(
                after["players"]["north"]["cemetery"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|card| card["instanceId"] == held)
            );
            assert!(casters(session, &held).is_empty());
            checkpoint(session);
            Some(())
        },
    );
}

fn steadfast() -> Value {
    minion(&json!({"alsoArtifact":true,"cannotBeDisabled":true,"cannotBeForciblyMoved":true}))
}

#[test]
fn nothing_disables_or_moves_it_but_what_hits_artifacts_hits_it() {
    let magic = |effect: Value, selection: Value| {
        spell(
            "magic",
            &json!({"effectProgram":{"selection":selection,"effects":[effect]}}),
        )
    };
    let target = json!({"kind":"unit","unitKind":"minion","relation":"anywhere"});
    let cards = json!({
        "rock": steadfast(),
        "freeze": magic(json!({"op":"disable","recipients":"target","duration":"until-your-next-turn"}), target),
        "burrow": spell("magic", &json!({"burrowTargetMinionOrArtifact":true})),
        "smash": magic(json!({"op":"destroy-cards","recipients":"target"}),
            json!({"kind":"minion-or-artifact","relation":"anywhere","disabled":true})),
    });
    for other in ["rock", "plain"] {
        scenario(
            &cards,
            &LAND,
            &["rock", "plain", "freeze", "burrow", "smash", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                let id = summon(session, other, "C4", None)?;
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                pass(session, "spellbook")?;
                let mut cast = |card: &str| {
                    let done = act(session, |d| {
                        d["kind"] == "cast-magic"
                            && d["cardId"] == card
                            && d["target"]["instanceId"] == id
                    });
                    (done, unit(session, &id))
                };
                let steady = other == "rock";
                let (_, events) = cast("freeze").0?;
                assert_eq!(event(&events, "minion-disabled").is_none(), steady);
                let (done, now) = cast("burrow");
                done?;
                // A minion that cannot live below dies there.
                assert_eq!(now.is_some(), steady);
                if steady {
                    cast("smash").0?;
                    assert!(unit(session, &id).is_none());
                }
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn what_looks_at_artifacts_alone_refuses_an_artifact_minion() {
    let old =
        json!({"rock":steadfast(),"old":spell("magic", &json!({"destroyTargetArtifact":true}))});
    let encoded = manifest(1, &old, &LAND, &["rock", "old", "plain"]);
    assert!(Session::new(&encoded).is_err());
    let loose = json!({"rock":minion(&json!({"alsoArtifact":true}))});
    assert!(Session::new(&manifest(1, &loose, &LAND, &["rock", "plain", "plain"])).is_err());
}

#[test]
fn what_destroys_every_artifact_at_a_place_destroys_an_artifact_minion_there() {
    for (field, spares) in [
        ("destroyArtifactsAndAurasAtLocationWithinTwoSteps", "plain"),
        (
            "destroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps",
            "plain",
        ),
    ] {
        let cards = json!({"rock":steadfast(),"blast":spell("magic", &json!({field:true}))});
        scenario(
            &cards,
            &LAND,
            &["rock", "plain", "blast", "rock", "plain", "blast"],
            |session| {
                play_site(session, "land", "C4")?;
                let rock = summon(session, "rock", "C4", None)?;
                let other = summon(session, spares, "C4", None)?;
                act(session, |d| {
                    d["kind"] == "cast-magic" && d.to_string().contains("\"C4\"")
                })?;
                assert!(unit(session, &rock).is_none());
                assert!(unit(session, &other).is_some());
                checkpoint(session);
                Some(())
            },
        );
    }
}
