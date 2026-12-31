//! An Aura that submerges a minion entering one of its water sites and then returns to hand.
//! Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, event, manifest, minion, pass, play_site, scenario, spell, state, summon,
    unit, with,
};
use serde_json::{Value, json};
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
