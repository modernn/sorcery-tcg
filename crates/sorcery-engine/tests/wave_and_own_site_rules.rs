//! Damage that rolls in from an edge, and a minion that gives up the site it arrives at. Every
//! definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, minion, pass, play_site, scenario, spell, state, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn damage(session: &Session, id: &Value) -> i64 {
    unit(session, id).unwrap()["damage"].as_i64().unwrap_or(0)
}

fn life(session: &Session, seat: &str) -> i64 {
    state(session)["players"][seat]["avatar"]["life"]
        .as_i64()
        .unwrap()
}

/// North at C4 also holds B4 after this.
fn beside(session: &mut Session) -> Option<()> {
    play_site(session, "land", "C4")?;
    pass(session, "spellbook")?;
    play_site(session, "land", "C1")?;
    pass(session, "atlas")?;
    play_site(session, "land", "B4")?;
    Some(())
}

#[test]
fn a_wave_weakens_from_column_to_column() {
    let wave = spell(
        "magic",
        &json!({"effectProgram":{"effects":[{"op":"choose-direction","sideways":true},
            {"op":"damage-wave","amounts":[6,4,2]}]}}),
    );
    let big = minion(&json!({"defense":9}));
    let mole = minion(&json!({"burrowing":true}));
    for (way, beside_damage, lost) in [("east", 4, 2), ("west", 0, 2)] {
        scenario(
            &json!({"wave":wave,"big":big,"mole":mole}),
            &LAND,
            &["wave", "big", "mole", "wave", "big", "plain"],
            |session| {
                beside(session)?;
                let big = summon(session, "big", "B4", None)?;
                let mole = summon(session, "mole", "B4", Some("underground"))?;
                act(session, |d| d["cardId"] == "wave")?;
                let ways: Vec<_> = session
                    .legal_actions()
                    .unwrap()
                    .iter()
                    .map(|action| action.descriptor["shotDirection"].clone())
                    .collect();
                assert_eq!(ways, ["east", "west"]);
                checkpoint(session);
                act(session, |d| d["shotDirection"] == way)?;
                assert_eq!(damage(session, &big), beside_damage);
                assert_eq!(damage(session, &mole), 0);
                assert_eq!(
                    (life(session, "north"), life(session, "south")),
                    (20 - lost, 20 - lost)
                );
                Some(())
            },
        );
    }
}

#[test]
fn a_minion_gives_up_its_own_site_and_spreads_from_there() {
    let mut squares = vec![json!({"forward":0,"side":0,"amount":2})];
    for (forward, side) in [
        (0, 1),
        (1, 0),
        (0, -1),
        (-1, 0),
        (1, 1),
        (1, -1),
        (-1, 1),
        (-1, -1),
    ] {
        squares.push(json!({"forward":forward,"side":side,"amount":1}));
    }
    let mole = minion(&json!({"burrowing":true}));
    let king = minion(&json!({"genesisProgram":{"effects":[
        {"op":"sacrifice-site","site":"source"},
        {"op":"if","condition":{"site-sacrificed":true},"then":1},
        {"op":"damage-grid","anchor":"source","atSites":true,"squares":squares}]}}));
    for own in [true, false] {
        scenario(
            &json!({"king":king,"mole":mole}),
            &LAND,
            &["king", "plain", "king", "plain", "mole", "mole"],
            |session| {
                beside(session)?;
                let near = summon(session, "plain", "B4", None)?;
                let below = summon(session, "mole", "B4", Some("underground"))?;
                let at = if own { "C4" } else { "C1" };
                let king = summon(session, "king", at, None)?;
                let now = state(session);
                assert_eq!(now["realm"]["sites"][at]["rubble"] == true, own);
                assert_eq!(damage(session, &near), i64::from(own));
                assert_eq!(damage(session, &below), i64::from(own));
                assert_eq!(damage(session, &king), 0, "the source is spared");
                assert_eq!(life(session, "north"), if own { 18 } else { 20 });
                assert_eq!(life(session, "south"), 20);
                checkpoint(session);
                Some(())
            },
        );
    }
}
