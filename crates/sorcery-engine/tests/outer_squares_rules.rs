//! A minion that covers the whole edge of the realm. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, pass, play_site, scenario, spell, state, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn on_minion(effects: &Value) -> Value {
    spell(
        "magic",
        &json!({"effectProgram":{
            "selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
            "effects":effects}}),
    )
}

fn cards() -> Value {
    json!({
        "ring":spell("minion",&json!({"attack":10,"defense":10,"occupiesOuterSquares":true})),
        "hex":on_minion(&json!([
            {"op":"disable","recipients":"target","duration":"until-your-next-turn"},
            {"op":"grant","recipients":"target","modifier":"power","amount":3,
                "duration":"this-turn"},
            {"op":"damage","recipients":"target","amount":9}]))})
}

fn hex(session: &mut Session, id: &Value) -> Option<()> {
    act(session, |d| {
        d["cardId"] == "hex" && d["target"]["instanceId"] == *id
    })
    .map(|_| ())
}

fn attack(session: &mut Session, unit: &Value, target: &str) -> Option<()> {
    act(session, |d| {
        d["kind"] == "move-and-attack"
            && d["unitInstanceId"] == *unit
            && d["path"].as_array().unwrap().len() == 1
    })?;
    act(session, |d| {
        d["kind"] == "declare-attack" && d["target"]["kind"] == target
    })
    .map(|_| ())
}

#[test]
fn it_covers_the_edge_unchanged_and_attacks_across_it() {
    scenario(
        &cards(),
        &LAND,
        &["ring", "hex", "plain", "plain", "plain", "plain"],
        |session| {
            assert!(summon(session, "ring", "C4", None).is_none());
            play_site(session, "land", "C4")?;
            let ring = summon(session, "ring", "C4", None)?;
            assert_eq!(
                unit(session, &ring)?["occupiedCells"]
                    .as_array()
                    .unwrap()
                    .len(),
                14
            );
            hex(session, &ring)?;
            let now = unit(session, &ring).expect("nine damage of ten");
            assert_eq!(now["damage"], 9);
            assert!(now["disableEffects"].is_null());
            checkpoint(session);
            pass(session, "spellbook")?;
            play_site(session, "land", "C1")?;
            pass(session, "spellbook")?;
            let life = state(session)["players"]["south"]["avatar"]["life"].as_i64()?;
            attack(session, &ring, "avatar")?;
            act(session, |d| d["kind"] == "close-defend")?;
            let after = state(session)["players"]["south"]["avatar"]["life"].as_i64()?;
            assert_eq!(after, life - 10);
            checkpoint(session);
            Some(())
        },
    );
}
