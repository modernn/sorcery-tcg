//! An Aura that submerges a minion entering one of its water sites and then returns to hand.
//! Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, event, manifest, minion, pass, play_site, scenario, spell, state, summon,
    unit, with,
};
use serde_json::{Value, json};
use sorcery_engine::contract::ActionRequest;
use sorcery_engine::session::Session;

fn curse() -> Value {
    spell(
        "aura",
        &json!({"atEntersPlaceProgram":{
            "who":"minion","place":"affected-water-site","limit":"every-time","program":{"effects":[
                {"op":"submerge","recipients":"entered"},{"op":"return-source-to-hand"}]}}}),
    )
}

fn cards(swimmer: bool) -> Value {
    json!({
        "curse":curse(),
        "walker":minion(&json!({"charge":true,"movementBonus":1,"submerge":swimmer})),
        "lake":{"cardType":"site","elements":["water"]},
    })
}

const ATLAS: [&str; 6] = ["land", "land", "land", "lake", "lake", "lake"];
const SPELLS: [&str; 6] = ["curse", "curse", "walker", "walker", "plain", "plain"];

fn cast(session: &mut Session) -> Option<Value> {
    act(session, |d| {
        d["kind"] == "cast-aura"
            && d["cardId"] == "curse"
            && ["C3", "C4", "B3", "B4"]
                .iter()
                .all(|cell| d["cells"].as_array().unwrap().contains(&json!(cell)))
    })
    .map(|(descriptor, _)| descriptor["cardInstanceId"].clone())
}

fn in_hand(session: &Session, id: &Value) -> bool {
    let state = state(session);
    state["players"]["north"]["hand"]["spellbook"]
        .as_array()
        .unwrap()
        .iter()
        .any(|card| card["instanceId"] == *id)
}

/// North owns land at C4 and a lake at C3, both under the Aura.
fn board(session: &mut Session) -> Option<()> {
    play_site(session, "land", "C4")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C1")?;
    pass(session, "spellbook")?;
    play_site(session, "lake", "C3").map(|_| ())
}

#[test]
fn a_minion_summoned_onto_affected_water_goes_under_and_the_aura_goes_home() {
    for swimmer in [true, false] {
        scenario(&cards(swimmer), &ATLAS, &SPELLS, |session| {
            board(session)?;
            let aura = cast(session)?;
            // Land under the Aura is not affected water.
            let ashore = summon(session, "plain", "C4", None)?;
            assert_eq!(unit(session, &ashore).unwrap()["region"], "surface");
            assert!(!in_hand(session, &aura));
            let walker = summon(session, "walker", "C3", None)?;
            match unit(session, &walker) {
                Some(unit) => assert!(swimmer && unit["region"] == "underwater"),
                None => assert!(!swimmer, "it drowns"),
            }
            assert!(in_hand(session, &aura));
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn the_aura_resolves_before_the_next_step_of_a_walk() {
    scenario(&cards(true), &ATLAS, &SPELLS, |session| {
        board(session)?;
        let aura = cast(session)?;
        let walker = summon(session, "walker", "C4", None)?;
        let (_, events) = act(session, |d| {
            let path = d["path"].as_array();
            d["kind"] == "move-and-attack"
                && d["unitInstanceId"] == walker
                && path.is_some_and(|path| path.len() == 3 && path[1]["cell"] == "C3")
        })
        .expect("a walk through the lake");
        assert!(event(&events, "aura-returned-to-hand").is_some());
        let stopped = unit(session, &walker).unwrap();
        assert_eq!(stopped["location"], "C3");
        assert_eq!(stopped["region"], "underwater");
        assert!(in_hand(session, &aura));
        checkpoint(session);
        Some(())
    });
}

#[test]
fn whoever_was_there_before_or_only_changes_layer_does_not_enter() {
    scenario(&cards(true), &ATLAS, &SPELLS, |session| {
        board(session)?;
        let walker = summon(session, "walker", "C3", None)?;
        let aura = cast(session)?;
        assert_eq!(unit(session, &walker).unwrap()["region"], "surface");
        act(session, |d| {
            d["kind"] == "move-and-attack"
                && d["unitInstanceId"] == walker
                && d["to"]["cell"] == "C3"
                && d["to"]["region"] == "underwater"
        })
        .expect("it may dive where it is");
        assert!(!in_hand(session, &aura));
        checkpoint(session);
        Some(())
    });
}

#[test]
fn an_opposing_minion_is_submerged_too() {
    scenario(&cards(false), &ATLAS, &SPELLS, |session| {
        board(session)?;
        let aura = cast(session)?;
        pass(session, "spellbook")?;
        let walker = summon(session, "walker", "C3", None)?;
        assert!(unit(session, &walker).is_none());
        assert!(in_hand(session, &aura));
        checkpoint(session);
        Some(())
    });
}

/// Takes the first matching action and returns what the engine says it does not support.
fn unsupported(session: &mut Session, predicate: impl Fn(&Value) -> bool) -> Option<String> {
    let action = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| predicate(&action.descriptor))?;
    let result = session.step(ActionRequest {
        action_id: action.action_id.to_string(),
        seat: action.seat,
        state_version: action.state_version,
    });
    let Err(error) = result else {
        panic!("{} went through", action.descriptor);
    };
    Some(error.to_string())
}

#[test]
fn a_dragged_minion_goes_under_before_the_next_step_of_the_drag() {
    for (swimmer, fight) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut cards = cards(swimmer);
        cards["hook"] = minion(&json!({"charge":true,"shootsDragProjectile":true}));
        let spells = [
            "curse", "curse", "walker", "walker", "hook", "hook", "plain",
        ];
        scenario(&cards, &ATLAS, &spells, |session| {
            board(session)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C2")?;
            pass(session, "spellbook")?;
            let walker = summon(session, "walker", "C2", None)?;
            summon(session, "hook", "C4", None)?;
            let aura = cast(session)?;
            let (_, events) = act(session, |d| {
                d["kind"] == "shoot-drag-projectile"
                    && d["path"].as_array().unwrap().last().unwrap()["cell"] == "C2"
                    && d["fightOnArrival"] == fight
            })
            .expect("a shot down the column");
            assert_eq!(event(&events, "unit-dragged").unwrap()["steps"], 1);
            assert!(event(&events, "strike-damage").is_none());
            match unit(session, &walker) {
                Some(unit) => {
                    assert!(swimmer && unit["location"] == "C3" && unit["region"] == "underwater");
                }
                None => assert!(!swimmer, "it drowns"),
            }
            assert!(in_hand(session, &aura));
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn a_large_minion_entering_several_affected_waters_enters_once() {
    let mut cards = cards(true);
    cards["walker"] = minion(&json!({"occupiesSquareArea":2,"submerge":true}));
    let atlas = [
        "lake", "lake", "lake", "lake", "lake", "lake", "lake", "land",
    ];
    scenario(&cards, &atlas, &SPELLS, |session| {
        for (site, opposing) in [("C4", "C1"), ("C3", "C2"), ("B4", "B1")] {
            play_site(session, "lake", site)?;
            pass(session, "atlas")?;
            play_site(session, "lake", opposing)?;
            pass(session, "atlas")?;
        }
        play_site(session, "lake", "B3")?;
        let aura = cast(session)?;
        let (summoned, events) = act(session, |d| {
            d["kind"] == "summon-minion"
                && d["cardId"] == "walker"
                && d["region"].is_null()
                && d["cells"].as_array().is_some_and(|cells| {
                    ["B3", "B4", "C3", "C4"]
                        .iter()
                        .all(|cell| cells.contains(&json!(cell)))
                })
        })?;
        let returned = events
            .iter()
            .filter(|(kind, _)| kind == "aura-returned-to-hand");
        assert_eq!(returned.count(), 1);
        let walker = unit(session, &summoned["cardInstanceId"]).unwrap();
        assert_eq!(walker["region"], "underwater");
        assert!(in_hand(session, &aura));
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_flying_site_that_carries_a_minion_under_the_aura_is_unsupported() {
    let mut cards = cards(true);
    cards["lake"] = json!({"cardType":"site","elements":["water","air"],
        "flyToNearbyVoidOncePerTurnAtAirThreshold":3});
    scenario(&cards, &ATLAS, &SPELLS, |session| {
        // Each lake may fly, and only the one at D4 carries the walker.
        for (site, opposing) in [("C4", "C1"), ("D4", "C2")] {
            play_site(session, "lake", site)?;
            pass(session, "atlas")?;
            play_site(session, "land", opposing)?;
            pass(session, "atlas")?;
        }
        play_site(session, "lake", "E4")?;
        summon(session, "walker", "D4", None)?;
        cast(session)?;
        let flying = state(session)["realm"]["sites"]["D4"]["instanceId"].clone();
        let error = unsupported(session, |d| {
            d["kind"] == "fly-site"
                && d["sourceSiteInstanceId"] == flying
                && d["targetCell"] == "C3"
        })
        .expect("a flight to C3");
        assert!(error.contains("moving site"), "{error}");
        Some(())
    });
}

#[test]
fn a_minion_that_makes_its_own_water_under_the_aura_is_unsupported() {
    let mut cards = cards(true);
    cards["walker"] = minion(&json!({
        "staticProgram":{"effects":[{"op":"flood","site":"source"}]}}));
    scenario(&cards, &ATLAS, &SPELLS, |session| {
        board(session)?;
        cast(session)?;
        let error = unsupported(session, |d| {
            d["kind"] == "summon-minion" && d["cardId"] == "walker" && d["cell"] == "C4"
        })?;
        assert!(error.contains("only through the minion"), "{error}");
        Some(())
    });
}

#[test]
fn any_other_aura_entry_ability_is_refused() {
    let load = |card: Value| {
        let mut cards = cards(true);
        cards["curse"] = card;
        Session::new(&manifest(1, &cards, &ATLAS, &SPELLS))
    };
    assert!(load(curse()).is_ok());
    let changed = |field: &str, value: Value| {
        let mut card = curse();
        card["atEntersPlaceProgram"][field] = value;
        card
    };
    for card in [
        changed("who", json!("self")),
        changed("place", json!("corner")),
        changed("limit", json!("first-per-place")),
        changed(
            "program",
            json!({"effects":[{"op":"return-source-to-hand"}]}),
        ),
        with(curse(), &json!({"affectedSitesAreFlooded":true})),
        // `entered` and the return belong to this ability alone.
        spell(
            "magic",
            &json!({"effectProgram":{"effects":[{"op":"submerge","recipients":"entered"}]}}),
        ),
        spell(
            "magic",
            &json!({"effectProgram":{"effects":[{"op":"return-source-to-hand"}]}}),
        ),
        minion(&json!({"atEntersPlaceProgram":curse()["atEntersPlaceProgram"]})),
    ] {
        assert!(load(card.clone()).is_err(), "{card}");
    }
}
