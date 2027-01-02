//! A row or column pulled apart, with Rubble in the gap. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, avatar, checkpoint, choose, event, minion, offered, pass, play_site, scenario, state,
    summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn cards() -> Value {
    json!({
        "avatar":avatar(&json!({"activatedProgram":{"cost":[{"cost":"mana","amount":1}],
            "program":{"effects":[{"op":"pull-apart","rubbleDamage":1}]}}})),
        "frail":minion(&json!({"defense":1,"manaCost":0})),
        "sturdy":minion(&json!({"defense":3,"manaCost":0})),
    })
}

fn can_open(session: &Session) -> bool {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .any(|action| action.descriptor["kind"] == "activate-program")
}

fn place(session: &Session, id: &Value) -> Value {
    unit(session, id).unwrap()["location"].clone()
}

#[test]
fn part_of_a_column_moves_out_and_rubble_fills_the_gap() {
    scenario(
        &cards(),
        &LAND,
        &["frail", "sturdy", "plain", "frail", "sturdy", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            assert!(!can_open(session), "one site has nothing to part from");
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            let frail = summon(session, "frail", "C4", None)?;
            let sturdy = summon(session, "sturdy", "C3", None)?;
            let sites = state(session)["realm"]["sites"].clone();
            act(session, |d| d["kind"] == "activate-program")?;
            checkpoint(session);
            // Row 4 is the edge, so only the lower site can go, and only down.
            assert_eq!(offered(session), ["C3"]);
            choose(session, "C3")?;
            checkpoint(session);
            assert_eq!(offered(session), ["C2"]);
            let events = choose(session, "C2")?;
            assert!(event(&events, "sites-pulled-apart").is_some());
            assert_eq!(event(&events, "rubble-created")?["cell"], "C3");
            assert!(unit(session, &frail).is_none(), "next to the Rubble");
            assert_eq!(place(session, &sturdy), "C2");
            assert_eq!(unit(session, &sturdy)?["damage"], 1);
            assert_ne!(state(session)["realm"]["sites"], sites);
            // C4, Rubble at C3, C2 and South's C1 fill the column now.
            assert!(!can_open(session));
            checkpoint(session);
            Some(())
        },
    );
}
