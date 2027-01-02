//! A strike that uses a die in place of the striker's power. Every fixture is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, event, manifest, minion, play_site, scenario, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use std::cell::RefCell;
use std::collections::BTreeSet;

fn troll(die: &Value) -> Value {
    minion(
        &json!({"attack":9,"defense":9,"atEndOfControllerTurnProgram":{"effects":[
        {"op":"choose-unit","kind":"minion","relation":"adjacent","excludeSource":true},
        {"op":"strike","striker":"source","recipients":"chosen","die":die}]}}),
    )
}

const LAND: [&str; 6] = ["land"; 6];

#[test]
fn the_roll_and_not_its_power_is_what_the_strike_deals() {
    let seen = RefCell::new(BTreeSet::new());
    for wanted in [1, 6] {
        let cards = json!({"troll":troll(&json!(6)),"wall":minion(&json!({"defense":20}))});
        scenario(
            &cards,
            &LAND,
            &["troll", "wall", "plain", "troll", "wall", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                let troll = summon(session, "troll", "C4", None)?;
                let wall = summon(session, "wall", "C4", None)?;
                let (_, mut events) = act(session, |d| d["kind"] == "end-turn")?;
                if event(&events, "die-rolled").is_none() {
                    checkpoint(session);
                    (_, events) = act(session, |d| {
                        d["kind"] != "draw" && d.to_string().contains(wall.as_str().unwrap())
                    })?;
                }
                let roll = event(&events, "die-rolled").expect("it rolls")["result"]
                    .as_u64()
                    .unwrap();
                assert!((1..=6).contains(&roll));
                seen.borrow_mut().insert(roll);
                if roll != wanted {
                    return None;
                }
                // It is no fight, so nothing strikes back.
                let dealt: Vec<_> = events
                    .iter()
                    .filter(|(kind, _)| kind == "damage-dealt")
                    .collect();
                assert_eq!(dealt.len(), 1);
                assert_eq!(dealt[0].1["instanceId"], wall);
                assert_eq!(dealt[0].1["amount"], roll);
                assert!(unit(session, &troll).is_some());
                checkpoint(session);
                Some(())
            },
        );
    }
    assert!(seen.borrow().len() > 2);
}

#[test]
fn without_anyone_near_nothing_is_rolled() {
    scenario(
        &json!({"troll":troll(&json!(6))}),
        &LAND,
        &["troll", "plain", "plain", "troll", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            summon(session, "troll", "C4", None)?;
            let (_, events) = act(session, |d| d["kind"] == "end-turn")?;
            assert!(event(&events, "die-rolled").is_none());
            checkpoint(session);
            Some(())
        },
    );
    for (die, loads) in [(json!(6), true), (json!(1), false), (json!(21), false)] {
        let cards = json!({"troll":troll(&die)});
        let game =
            Game::from_manifest_json(&manifest(1, &cards, &LAND, &["troll", "plain", "plain"]));
        assert_eq!(game.is_ok(), loads, "{die}");
    }
}
