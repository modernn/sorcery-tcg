//! A minion put out of reach for a round, and help from a dead minion. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, avatar, checkpoint, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn bolt() -> Value {
    spell(
        "magic",
        &json!({"effectProgram":{"selection":{"kind":"unit","relation":"anywhere"},
            "effects":[{"op":"damage","recipients":"target","amount":9}]}}),
    )
}

fn strike_down(session: &mut Session, id: &Value) -> Option<()> {
    act(session, |d| {
        d["cardId"] == "bolt" && d["target"]["instanceId"] == *id
    })
    .map(|_| ())
}

#[test]
fn an_avatar_freezes_a_minion_out_of_harm_until_its_next_turn() {
    let freeze = json!({"cost":[{"cost":"mana","amount":1}],"limit":"once-per-turn",
        "requires":{"affinity":"earth","atLeast":1},
        "program":{"selection":{"kind":"unit","relation":"nearby","unitKind":"minion"},
            "effects":[{"op":"disable","recipients":"target","duration":"until-your-next-turn"},
                {"op":"grant","recipients":"target","modifier":"takes-no-damage","amount":1,
                    "duration":"until-your-next-turn"}]}});
    scenario(
        &json!({"avatar":avatar(&json!({"activatedProgram":freeze})),"bolt":bolt()}),
        &LAND,
        &["bolt", "plain", "bolt", "plain", "bolt", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let frozen = summon(session, "plain", "C4", None)?;
            act(session, |d| d["kind"] == "activate-program")?;
            assert!(act(session, |d| d["kind"] == "activate-program").is_none());
            checkpoint(session);
            strike_down(session, &frozen)?;
            let now = unit(session, &frozen).expect("it takes no damage");
            assert_eq!(now["damage"].as_i64().unwrap_or(0), 0);
            assert!(!now["disableEffects"].as_array().unwrap().is_empty());
            pass(session, "spellbook")?;
            play_site(session, "land", "C1")?;
            strike_down(session, &frozen)?;
            assert!(unit(session, &frozen).is_some(), "the next turn too");
            pass(session, "spellbook")?;
            assert!(unit(session, &frozen).unwrap()["disableEffects"].is_null());
            strike_down(session, &frozen)?;
            assert!(unit(session, &frozen).is_none());
            Some(())
        },
    );
}

#[test]
fn a_dead_minion_helps_an_ally_once() {
    let fox = minion(&json!({"cannotBeDisabled":true,"activatedProgram":{
        "cost":[{"cost":"mana","amount":1},{"cost":"banish-self-from-cemetery"}],
        "program":{"effects":[
            {"op":"choose-unit","relation":"anywhere","kind":"minion","alliedOnly":true},
            {"op":"give-stealth","recipients":"chosen"},
            {"op":"grant","recipients":"chosen","modifier":"cannot-be-disabled","amount":1,
                "duration":"no-end"}]}}}));
    let numb = spell(
        "magic",
        &json!({"effectProgram":{"selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
            "effects":[{"op":"disable","recipients":"target","duration":"until-your-next-turn"}]}}),
    );
    scenario(
        &json!({"fox":fox,"bolt":bolt(),"numb":numb}),
        &LAND,
        &["fox", "bolt", "numb", "plain", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let fox = summon(session, "fox", "C4", None)?;
            assert!(act(session, |d| d["kind"] == "activate-program").is_none());
            strike_down(session, &fox)?;
            pass(session, "spellbook")?;
            play_site(session, "land", "C1")?;
            assert!(act(session, |d| d["kind"] == "activate-program").is_none());
            pass(session, "spellbook")?;
            let ally = summon(session, "plain", "C4", None)?;
            act(session, |d| {
                d["kind"] == "activate-program" && d["sourceInstanceId"] == fox
            })?;
            checkpoint(session);
            act(session, |d| d["target"]["instanceId"] == ally)?;
            assert_eq!(unit(session, &ally).unwrap()["stealthed"], true);
            assert!(
                state(session)["players"]["north"]["cemetery"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|card| card["instanceId"] != fox)
            );
            act(session, |d| {
                d["cardId"] == "numb" && d["target"]["instanceId"] == ally
            })?;
            let now = unit(session, &ally).unwrap();
            assert!(now["disableEffects"].is_null());
            pass(session, "spellbook")?;
            checkpoint(session);
            Some(())
        },
    );
}
