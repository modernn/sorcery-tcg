//! An Artifact whose cast has it enter underwater, at a water site its caster controls and the
//! opponent picks. Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, avatar, checkpoint, event, manifest, minion, pass, play_site, scenario, spell, state,
    summon, unit, with,
};
use serde_json::{Value, json};
use sorcery_engine::contract::Seat;
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

fn entry() -> Value {
    json!({"region":"underwater","site":"controlled-water","chosenBy":"opponent"})
}

fn cards(cost: u8) -> Value {
    json!({
        "chest":with(spell("artifact", &json!({"castEntry":entry()})), &json!({"manaCost":cost})),
        "lake":{"cardType":"site","elements":["water"]},
    })
}

fn castable(session: &Session) -> Vec<Value> {
    session
        .legal_actions()
        .unwrap()
        .into_iter()
        .filter(|action| action.descriptor["kind"] == "cast-artifact")
        .map(|action| action.descriptor)
        .collect()
}

/// The sites offered to the opponent, who must have nothing else to do.
fn sites(session: &Session) -> Vec<Value> {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .map(|action| {
            assert_eq!(action.descriptor["kind"], "choose-artifact-entry");
            assert_eq!(action.seat, Seat::South);
            action.descriptor["cell"].clone()
        })
        .collect()
}

fn cast(session: &mut Session) -> Option<Value> {
    let offered = castable(session);
    if offered.is_empty() {
        return None;
    }
    // One offer for the one caster, on nobody and nowhere.
    assert_eq!(offered.len(), 1);
    assert!(offered[0].get("cell").is_none() && offered[0].get("bearer").is_none());
    act(session, |d| d["kind"] == "cast-artifact").map(|(action, _)| action)
}

#[test]
fn the_opponent_picks_one_of_the_casters_water_sites_before_anything_is_paid() {
    scenario(
        &cards(2),
        &["lake", "lake", "lake", "land", "land", "land"],
        &["chest", "plain", "plain", "plain", "plain", "plain"],
        |session| {
            play_site(session, "lake", "C4")?;
            // One mana is not enough for it yet.
            assert!(castable(session).is_empty());
            pass(session, "atlas")?;
            play_site(session, "lake", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "B4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "B1")?;
            pass(session, "atlas")?;
            play_site(session, "lake", "D4")?;
            // An occupied site can be picked.
            summon(session, "plain", "C4", None)?;
            let action = cast(session)?;
            let north = state(session)["players"]["north"].clone();
            checkpoint(session);
            assert_eq!(state(session)["phase"], "artifact-entry");
            // Both players are told what is being cast, and from whom.
            for seat in [Seat::North, Seat::South] {
                let view = session.public_view(seat).unwrap();
                assert_eq!(view["pendingArtifactEntry"]["cast"]["cardId"], "chest");
                assert_eq!(view["pendingArtifactEntry"]["seat"], "north");
            }
            // Neither the land nor the opponent's own lake.
            assert_eq!(sites(session), ["C4", "D4"]);
            let (_, events) = act(session, |d| d["cell"] == "C4")?;
            checkpoint(session);
            let after = state(session);
            let artifact = &after["realm"]["artifacts"][0];
            assert_eq!(artifact["instanceId"], action["cardInstanceId"]);
            assert_eq!(artifact["location"], "C4");
            assert_eq!(artifact["region"], "underwater");
            assert_eq!(after["phase"], "main");
            assert_eq!(after["decisionSeat"], "north");
            assert_eq!(
                after["players"]["north"]["mana"].as_u64().unwrap() + 2,
                north["mana"].as_u64().unwrap()
            );
            let conjured = event(&events, "artifact-conjured").expect("it is cast");
            assert_eq!(conjured["cell"], "C4");
            assert_eq!(conjured["region"], "underwater");
            Some(())
        },
    );
}

#[test]
fn without_a_controlled_water_site_it_cannot_be_cast_until_one_is_flooded() {
    scenario(
        &with(
            json!({"avatar":avatar(&json!({"activatedProgram":{"limit":"once-per-turn",
                "program":{"effects":[{"op":"choose-site","area":"adjacent-to-source"},
                    {"op":"flood-site","site":"chosen","duration":"this-turn"}]}}}))}),
            &json!({"chest":cards(0)["chest"]}),
        ),
        &["land"; 6],
        &["chest", "plain", "plain", "plain", "plain", "plain"],
        |session| {
            assert!(castable(session).is_empty());
            play_site(session, "land", "C4")?;
            assert!(castable(session).is_empty());
            act(session, |d| d["kind"] == "activate-program")?;
            if state(session)["phase"] == "ability-choice" {
                act(session, |_| true)?;
            }
            cast(session)?;
            // A single site is still the opponent's to confirm.
            assert_eq!(sites(session), ["C4"]);
            act(session, |d| d["cell"] == "C4")?;
            assert_eq!(
                state(session)["realm"]["artifacts"][0]["region"],
                "underwater"
            );
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn only_the_exact_words_on_a_castable_artifact_are_accepted() {
    let load = |chest: Value| {
        Game::from_manifest_json(&manifest(
            1,
            &json!({"chest":chest}),
            &["land"; 6],
            &["chest", "plain", "plain", "plain", "plain", "plain"],
        ))
    };
    let artifact = |value: Value| spell("artifact", &json!({"castEntry":value}));
    assert!(load(artifact(entry())).is_ok());
    for (field, value) in [
        ("region", json!("surface")),
        ("region", json!({"underwater":null})),
        ("site", json!("controlled")),
        ("chosenBy", json!("caster")),
        ("count", json!(1)),
    ] {
        assert!(load(artifact(with(entry(), &json!({field:value})))).is_err());
    }
    assert!(
        load(artifact(
            json!({"region":"underwater","chosenBy":"opponent"})
        ))
        .is_err()
    );
    assert!(load(artifact(Value::Null)).is_err());
    assert!(
        load(spell(
            "minion",
            &json!({"attack":1,"defense":1,"castEntry":entry()})
        ))
        .is_err()
    );
    assert!(
        load(with(
            artifact(entry()),
            &json!({"token":true,"manaCost":null})
        ))
        .is_err()
    );
}

#[test]
fn a_hidden_caster_waits_with_the_opponent_and_each_caster_is_offered() {
    let cards = with(
        cards(0),
        &json!({"mage":minion(&json!({"spellcaster":true,"stealth":true}))}),
    );
    let deck = ["chest", "mage", "plain", "plain"];
    scenario(
        &cards,
        &["lake", "lake", "lake", "lake", "lake", "land"],
        &deck,
        |session| {
            play_site(session, "lake", "C4")?;
            let mage = summon(session, "mage", "C4", None)?;
            let offered = castable(session).len();
            if offered == 0 {
                return None;
            }
            assert_eq!(offered, 2);
            act(session, |d| {
                d["kind"] == "cast-artifact" && d["casterInstanceId"] == mage
            })?;
            assert_eq!(unit(session, &mage)?["stealthed"], true);
            checkpoint(session);
            let (_, events) = act(session, |d| d["cell"] == "C4")?;
            assert_eq!(
                event(&events, "artifact-conjured")?["casterInstanceId"],
                mage
            );
            assert!(event(&events, "stealth-lost").is_some());
            assert_eq!(unit(session, &mage)?["stealthed"], false);
            Some(())
        },
    );
}

#[test]
fn carried_up_to_the_surface_it_is_given_up_for_cards_before_the_attack() {
    let mut definitions = cards(0);
    definitions["chest"]["surfacedSacrificeToDraw"] = json!(2);
    definitions["diver"] = minion(&json!({"submerge":true}));
    scenario(
        &definitions,
        &["lake", "lake", "lake", "land", "land", "land"],
        &["chest", "diver", "plain", "diver", "plain", "plain"],
        |session| {
            play_site(session, "lake", "C4")?;
            pass(session, "spellbook")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "lake", "C3")?;
            let chest = cast(session)?["cardInstanceId"].clone();
            act(session, |d| d["cell"] == "C3")?;
            let diver = summon(session, "diver", "C3", Some("underwater"))?;
            act(session, |d| {
                d["kind"] == "pick-up-artifacts" && d["artifactInstanceIds"] == json!([chest])
            })?;
            pass(session, "atlas")?;
            play_site(session, "land", "C2")?;
            let enemy = summon(session, "plain", "C3", None)?;
            pass(session, "spellbook")?;
            act(session, |d| {
                d["kind"] == "move-and-attack"
                    && d["unitInstanceId"] == diver
                    && d["to"] == json!({"cell":"C3","region":"surface"})
            })?;
            checkpoint(session);
            let now = state(session);
            assert!(
                now["realm"]["artifacts"]
                    .as_array()
                    .is_none_or(Vec::is_empty)
            );
            let hand = |session: &Session| {
                let hand = state(session)["players"]["north"]["hand"].clone();
                hand["atlas"].as_array().unwrap().len()
                    + hand["spellbook"].as_array().unwrap().len()
            };
            let before = hand(session);
            act(session, |d| d["kind"] == "choose-ability-draw-split")?;
            assert_eq!(hand(session), before + 2);
            act(session, |d| d["kind"] == "continue-basic-movement")?;
            assert!(
                act(session, |d| {
                    d["kind"] == "declare-attack" && d["target"]["instanceId"] == enemy
                })
                .is_some()
            );
            Some(())
        },
    );
}
