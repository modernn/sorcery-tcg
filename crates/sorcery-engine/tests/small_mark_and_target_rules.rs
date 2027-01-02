//! Wards from programs, targets of one type, boosts a minion gives itself, and a few more
//! one-step abilities. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, minion, pass, play_site, scenario, spell, state, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn kinds(session: &Session) -> Vec<Value> {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .map(|action| action.descriptor.clone())
        .collect()
}

fn site(session: &Session, cell: &str) -> Value {
    state(session)["realm"]["sites"][cell].clone()
}

#[test]
fn a_site_enters_with_its_ward() {
    let cards = json!({"well":{"cardType":"site","elements":["water"],"ward":true}});
    scenario(
        &cards,
        &["well", "well", "well", "land", "land", "land"],
        &["plain"; 6],
        |session| {
            play_site(session, "well", "C4")?;
            assert_eq!(site(session, "C4")["warded"], true);
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            assert_ne!(site(session, "C1")["warded"], true);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_minion_wards_the_site_it_enters() {
    let cards = json!({"watch":minion(&json!({
        "genesisProgram":{"effects":[{"op":"ward-source-site"}]}}))});
    scenario(
        &cards,
        &LAND,
        &["watch", "watch", "watch", "plain", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            summon(session, "watch", "C4", None)?;
            assert_eq!(site(session, "C4")["warded"], true);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_chosen_ally_is_warded_but_never_an_evil_one() {
    let cards = json!({
        "virgin":minion(&json!({"subtypes":["Mortal"],"genesisProgram":{"effects":[
            {"op":"choose-unit","kind":"minion","relation":"anywhere","alliedOnly":true},
            {"op":"give-ward","recipients":"chosen"}]}})),
        "ghoul":minion(&json!({"subtypes":["Undead"]})),
        "plain":minion(&json!({"subtypes":["Beast"]})),
    });
    for evil in [false, true] {
        scenario(
            &cards,
            &LAND,
            &["virgin", "ghoul", "virgin", "ghoul", "plain", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                let ghoul = summon(session, "ghoul", "C4", None)?;
                let virgin = summon(session, "virgin", "C4", None)?;
                let id = if evil { &ghoul } else { &virgin };
                checkpoint(session);
                act(session, |d| d["target"]["instanceId"] == *id)?;
                assert_eq!(unit(session, id)?["warded"] == true, !evil);
                Some(())
            },
        );
    }
}

#[test]
fn a_target_of_one_type_and_side() {
    let cards = json!({
        "ghoul":minion(&json!({"subtypes":["Undead"]})),
        "knight":minion(&json!({"subtypes":["Mortal"]})),
        "plain":minion(&json!({"subtypes":["Beast"]})),
        "surge":spell("magic", &json!({"effectProgram":{
            "selection":{"kind":"unit","unitKind":"minion","relation":"nearby",
                "controller":"allied","subtype":"Undead"},
            "effects":[{"op":"grant","modifier":"power","amount":3,
                "recipients":"target","duration":"this-turn"}]}})),
    });
    scenario(
        &cards,
        &LAND,
        &["ghoul", "knight", "surge", "ghoul", "knight", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let enemy = summon(session, "ghoul", "C4", None)?;
            pass(session, "atlas")?;
            let ghoul = summon(session, "ghoul", "C4", None)?;
            let knight = summon(session, "knight", "C4", None)?;
            let casts: Vec<_> = kinds(session)
                .into_iter()
                .filter(|d| d["cardId"] == "surge")
                .collect();
            casts.first()?;
            for cast in &casts {
                assert_eq!(cast["target"]["instanceId"], ghoul);
            }
            act(session, |d| d["cardId"] == "surge")?;
            checkpoint(session);
            for id in [&enemy, &ghoul, &knight] {
                assert!(unit(session, id).is_some());
            }
            Some(())
        },
    );
}

#[test]
fn a_target_type_needs_every_minion_to_list_its_types() {
    let cards = json!({"virgin":minion(&json!({"genesisProgram":{"effects":[
        {"op":"choose-unit","kind":"minion","relation":"anywhere","alliedOnly":true,
            "subtype":"Evil"},
        {"op":"give-stealth","recipients":"chosen"}]}}))});
    assert!(Session::new(&common::manifest(1, &cards, &LAND, &["virgin", "plain"])).is_err());
}

#[test]
fn a_minion_raises_its_own_power_as_often_as_it_is_paid() {
    let cards = json!({"revenant":minion(&json!({"attack":1,"defense":1,"activatedProgram":{
        "cost":[{"cost":"mana","amount":1}],
        "program":{"effects":[{"op":"grant","modifier":"power","amount":1,
            "recipients":"source","duration":"this-turn"}]}}}))});
    scenario(
        &cards,
        &LAND,
        &[
            "revenant", "revenant", "revenant", "plain", "plain", "plain",
        ],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            let id = summon(session, "revenant", "C4", None)?;
            for _ in 0..2 {
                act(session, |d| d["kind"] == "activate-program")?;
            }
            assert!(
                !kinds(session)
                    .iter()
                    .any(|d| d["kind"] == "activate-program")
            );
            let boosts = unit(session, &id)?.to_string().matches("\"power\"").count();
            assert!(boosts >= 1);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn tokens_enter_at_every_bordering_site_but_not_her_own() {
    let cards = json!({
        "bones":{"cardType":"minion","attack":1,"defense":1,"token":true,"manaCost":null,
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0}},
        "mistress":minion(&json!({"genesisProgram":{"effects":[{"op":"summon-token",
            "token":"bones","count":1,"destination":"each-bordering-source"}]}})),
    });
    scenario(
        &cards,
        &LAND,
        &[
            "mistress", "mistress", "mistress", "plain", "plain", "plain",
        ],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            summon(session, "mistress", "C4", None)?;
            let places: Vec<_> = state(session)["realm"]["units"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|unit| unit["cardId"] == "bones")
                .map(|unit| unit["location"].clone())
                .collect();
            assert_eq!(places, [json!("C3")]);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_site_hides_one_ally_nearby_if_its_player_likes() {
    let cards = json!({"hideout":{"cardType":"site","elements":["earth"],"genesisProgram":{
        "effects":[{"op":"choose-unit","kind":"minion","relation":"nearby","alliedOnly":true,
            "optional":true},{"op":"give-stealth","recipients":"chosen"}]}}});
    for hides in [false, true] {
        scenario(
            &cards,
            &["land", "hideout", "hideout", "land", "hideout", "land"],
            &["plain"; 6],
            |session| {
                play_site(session, "land", "C4")?;
                let ally = summon(session, "plain", "C4", None)?;
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                let enemy = summon(session, "plain", "C4", None)?;
                pass(session, "atlas")?;
                play_site(session, "hideout", "C3")?;
                checkpoint(session);
                let offers = kinds(session);
                assert_eq!(offers.len(), 2, "the ally, or nobody");
                assert!(offers.iter().all(|d| d["target"]["instanceId"] != enemy));
                act(session, |d| (d["target"]["instanceId"] == ally) == hides)?;
                assert_eq!(unit(session, &ally)?["stealthed"] == true, hides);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn an_area_that_holds_minions_lets_one_go() {
    for (free, name) in [(true, "ghost"), (false, "heavy")] {
        let cards = json!({
            "ghost":minion(&json!({"charge":true,"cannotBeImmobilized":true})),
            "heavy":minion(&json!({"charge":true})),
            "mire":{"cardType":"site","elements":["earth"],
                "genesisImmobilizeNearbyUntilNextTurn":true},
        });
        scenario(
            &cards,
            &["land", "mire", "mire", "land", "mire", "land"],
            &["ghost", "heavy", "plain", "ghost", "heavy", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                pass(session, "atlas")?;
                play_site(session, "mire", "C3")?;
                let id = summon(session, name, "C4", None)?;
                let moves = kinds(session).iter().any(|d| {
                    d["kind"].as_str().unwrap().starts_with("move")
                        && d.to_string().contains(id.as_str().unwrap())
                        && d.to_string().contains("C3")
                });
                assert_eq!(moves, free, "{name}");
                Some(())
            },
        );
    }
}
