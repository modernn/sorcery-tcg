//! Sites that do something as their controller's turn starts or ends. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, minion, pass, play_site, scenario, state, summon, unit};
use serde_json::{Value, json};

const SPELLS: [&str; 6] = ["plain", "diver", "plain", "diver", "plain", "diver"];

fn lake(extra: &Value) -> Value {
    common::with(json!({"cardType":"site","elements":["water"]}), extra)
}

#[test]
fn thin_ground_gives_way_at_the_end_of_its_controllers_turn() {
    let ice = lake(&json!({"atEndOfControllerTurnProgram":{"effects":[
        {"op":"if","condition":{"total-power":{"query":{"area":"source","kind":"minion"},"atLeast":3}},
            "then":1},
        {"op":"submerge","recipients":{"query":{"area":"source-site","kind":"minion"}}}]}}));
    let diver = minion(&json!({"submerge":true,"attack":2}));
    for heavy in [true, false] {
        scenario(
            &json!({"ice":ice,"diver":diver}),
            &["ice", "land", "ice", "land", "ice", "land"],
            &SPELLS,
            |session| {
                play_site(session, "ice", "C4")?;
                let diver = summon(session, "diver", "C4", None)?;
                let plain = if heavy {
                    Some(summon(session, "plain", "C4", None)?)
                } else {
                    None
                };
                pass(session, "spellbook")?;
                let region = unit(session, &diver).unwrap()["region"].clone();
                assert_eq!(region, if heavy { "underwater" } else { "surface" });
                if let Some(plain) = plain {
                    assert!(unit(session, &plain).is_none(), "it drowns");
                }
                assert_eq!(
                    state(session)["players"]["north"]["avatar"]["location"],
                    "C4"
                );
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_site_may_pull_everyone_in_its_water_as_its_controllers_turn_starts() {
    let whirl = lake(&json!({"atStartOfControllerTurnProgram":{"effects":[
        {"op":"may","then":1},
        {"op":"pull","toward":"source","through":"region",
            "recipients":{"query":{"area":"source-body-of-water","kind":"minion"}}}]}}));
    for accepts in [true, false] {
        scenario(
            &json!({"whirl":whirl,"pool":lake(&json!({})),
                "diver":minion(&json!({"submerge":true}))}),
            &["whirl", "pool", "land", "whirl", "pool", "land"],
            &SPELLS,
            |session| {
                play_site(session, "whirl", "C4")?;
                pass(session, "spellbook")?;
                play_site(session, "land", "C1")?;
                act(session, |d| d["kind"] == "end-turn")?;
                // Nobody is there yet, and the question may still come up.
                act(session, |d| {
                    d["kind"] == "choose-ability-may" && d["accept"] == false
                });
                act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas")?;
                play_site(session, "pool", "C3")?;
                let plain = summon(session, "plain", "C3", None)?;
                let diver = summon(session, "diver", "C3", Some("underwater"))?;
                pass(session, "spellbook")?;
                act(session, |d| d["kind"] == "end-turn")?;
                checkpoint(session);
                act(session, |d| {
                    d["kind"] == "choose-ability-may" && d["accept"] == accepts
                })?;
                for unit_id in [&plain, &diver] {
                    let at = unit(session, unit_id).unwrap()["location"].clone();
                    assert_eq!(at, if accepts { "C4" } else { "C3" });
                }
                assert_eq!(unit(session, &diver).unwrap()["region"], "underwater");
                checkpoint(session);
                act(session, |d| d["kind"] == "draw")?;
                Some(())
            },
        );
    }
}
