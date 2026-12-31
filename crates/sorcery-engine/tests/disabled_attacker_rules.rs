//! A minion disabled by the ground it steps onto has moved, but it can't attack.

#[path = "common/site_scenarios.rs"]
mod site_scenarios;

use serde_json::json;
use site_scenarios::{act, checkpoint, minion, pass, play_site, scenario, state, summon, unit};

#[test]
fn a_waterbound_minion_that_steps_onto_land_cannot_attack_there() {
    for waterbound in [false, true] {
        let ship = minion(&json!({"attack":5,"charge":true,"waterbound":waterbound}));
        let cards = json!({"ship":ship, "water":{"cardType":"site","elements":["water"]}});
        scenario(
            &cards,
            &["land", "water", "land", "water", "land", "water"],
            &["ship", "plain", "ship", "plain", "ship", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                pass(session, "atlas")?;
                play_site(session, "water", "C3")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C2")?;
                pass(session, "spellbook")?;
                let ship = summon(session, "ship", "C3", None)?;
                act(session, |d| {
                    d["kind"] == "move-and-attack"
                        && d["unitInstanceId"] == ship
                        && d["to"]["cell"] == "C2"
                })
                .expect("the ship can step onto the enemy site");
                assert_eq!(unit(session, &ship).unwrap()["location"], "C2");
                assert_eq!(
                    act(session, |d| d["kind"] == "declare-attack").is_some(),
                    !waterbound
                );
                if waterbound {
                    act(session, |d| d["kind"] == "decline-attack").expect("the move ends");
                    assert_eq!(state(session)["players"]["south"]["avatar"]["life"], 20);
                    checkpoint(session);
                }
                Some(())
            },
        );
    }
}
