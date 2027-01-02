//! Steps that cost nothing, squares that count as adjacent, and steps a card lets a unit take.
//! Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, choose, minion, offered, pass, play_site, scenario, spell, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn lasting(effect: &Value) -> Value {
    json!({"effects":[effect]})
}

/// The squares the minion's own move can end on, except where it stands.
fn ends(session: &Session, id: &Value) -> Vec<String> {
    let mut ends: Vec<_> = session
        .legal_actions()
        .unwrap()
        .iter()
        .map(|action| &action.descriptor)
        .filter(|d| d["kind"] == "move-and-attack" && d["unitInstanceId"] == *id)
        .filter_map(|d| {
            let path = d["path"].as_array().unwrap();
            (path.len() > 1).then(|| path.last().unwrap()["cell"].as_str().unwrap().to_owned())
        })
        .collect();
    ends.sort_unstable();
    ends.dedup();
    ends
}

/// C4 and C3 for North, C1 and C2 for South, North to play.
fn column(session: &mut Session, [c4, c1, c3, c2]: [&str; 4]) -> Option<()> {
    play_site(session, c4, "C4")?;
    pass(session, "atlas")?;
    play_site(session, c1, "C1")?;
    pass(session, "atlas")?;
    play_site(session, c3, "C3")?;
    pass(session, "atlas")?;
    play_site(session, c2, "C2")?;
    pass(session, "atlas").map(|_| ())
}

fn lake() -> Value {
    json!({"cardType":"site","elements":["water"]})
}

#[test]
fn free_steps_between_water_cost_nothing() {
    let free = lasting(&json!({"op":"free-steps","between":"water","recipients":"self"}));
    let cards = json!({"lake":lake(),"knight":minion(&json!({
        "charge":true,"submerge":true,"staticProgram":free}))});
    for (far, expected) in [
        ("lake", vec!["C1", "C2", "C3", "C4"]),
        ("land", vec!["C3", "C4"]),
    ] {
        scenario(
            &cards,
            &["lake", "lake", "lake", "lake", "land", "lake"],
            &["knight", "plain", "knight", "plain", "knight", "plain"],
            |session| {
                column(session, ["lake", "lake", "lake", far])?;
                let knight = summon(session, "knight", "C4", None)?;
                let mut ends = ends(session, &knight);
                // The land may be walked onto with the one paid step.
                ends.retain(|cell| far == "lake" || cell != "C2");
                assert_eq!(ends, expected);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn free_steps_over_empty_land_stop_at_company() {
    let free = lasting(&json!({"op":"free-steps","between":"empty-land","recipients":"self"}));
    let cards = json!({"strider":minion(&json!({"charge":true,"staticProgram":free}))});
    scenario(
        &cards,
        &LAND,
        &["strider", "plain", "strider", "plain", "strider", "plain"],
        |session| {
            column(session, ["land"; 4])?;
            let strider = summon(session, "strider", "C3", None)?;
            // The avatars stand on C4 and C1, so each of those takes the paid step.
            assert_eq!(ends(session, &strider), ["C1", "C2", "C3", "C4"]);
            summon(session, "plain", "C2", None)?;
            assert_eq!(ends(session, &strider), ["C2", "C4"]);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn free_sideways_steps() {
    let free = lasting(&json!({"op":"free-steps","between":"sideways","recipients":"self"}));
    let cards = json!({"dragon":minion(&json!({"charge":true,"staticProgram":free}))});
    scenario(
        &cards,
        &LAND,
        &["dragon", "plain", "dragon", "plain", "dragon", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "D4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C2")?;
            pass(session, "atlas")?;
            play_site(session, "land", "E4")?;
            let dragon = summon(session, "dragon", "C4", None)?;
            assert_eq!(ends(session, &dragon), ["C4", "D4", "E4"]);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn allies_beside_the_source_cross_the_top_edge() {
    let joined = lasting(
        &json!({"op":"joined-edges","edges":"top-bottom","recipients":
        {"area":"source","relation":"here","controller":"allied"}}),
    );
    let cards = json!({"guide":minion(&json!({"staticProgram":joined})),
        "runner":minion(&json!({"charge":true}))});
    scenario(
        &cards,
        &LAND,
        &["guide", "runner", "guide", "runner", "guide", "plain"],
        |session| {
            column(session, ["land"; 4])?;
            let runner = summon(session, "runner", "C4", None)?;
            assert_eq!(ends(session, &runner), ["C3"]);
            summon(session, "guide", "C4", None)?;
            assert_eq!(ends(session, &runner), ["C1", "C3"]);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_site_next_to_every_void() {
    let cards = json!({
        "castle":{"cardType":"site","elements":["air"],
            "staticProgram":lasting(&json!({"op":"linked-to-void"}))},
        "ghost":minion(&json!({"charge":true,"voidwalk":true}))});
    scenario(
        &cards,
        &["castle", "castle", "castle", "land", "land", "castle"],
        &["ghost", "plain", "ghost", "plain", "ghost", "plain"],
        |session| {
            play_site(session, "castle", "C4")?;
            let ghost = summon(session, "ghost", "C4", None)?;
            assert_eq!(ends(session, &ghost).len(), 19);
            act(session, |d| {
                d["kind"] == "move-and-attack"
                    && d["unitInstanceId"] == ghost
                    && d["path"][1]["cell"] == "A1"
            })?;
            let _ = act(session, |d| d["kind"] == "decline-attack");
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            let back = ends(session, &ghost);
            assert!(back.contains(&"C4".to_owned()) && !back.contains(&"C1".to_owned()));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn connected_land_or_two_sites_count_as_adjacent_for_a_turn() {
    for pair in [false, true] {
        let effects = if pair {
            json!([{"op":"choose-site","area":"other-than-target"},
                {"op":"link-sites","sites":"target-and-chosen"}])
        } else {
            json!([{"op":"link-sites","sites":"land","controller":"allied"}])
        };
        let cards = json!({"runner":minion(&json!({"charge":true})),
            "cart":spell("magic", &json!({"effectProgram":{
                "selection":{"kind":"site","relation":"anywhere"},"effects":effects}}))});
        scenario(
            &cards,
            &LAND,
            &["cart", "runner", "cart", "runner", "cart", "plain"],
            |session| {
                column(session, ["land"; 4])?;
                let runner = summon(session, "runner", "C4", None)?;
                act(session, |d| {
                    d["cardId"] == "cart" && d.to_string().contains("\"C4\"")
                })?;
                if pair {
                    assert_eq!(offered(session), ["C1", "C2", "C3"]);
                    choose(session, "C2")?;
                    assert_eq!(ends(session, &runner), ["C2", "C3"]);
                } else {
                    assert_eq!(ends(session, &runner), ["C1", "C2", "C3"]);
                }
                checkpoint(session);
                pass(session, "spellbook")?;
                assert!(common::state(session)["siteLinks"].is_null());
                Some(())
            },
        );
    }
}

#[test]
fn a_minion_may_step_as_its_turn_ends() {
    let cards = json!({"beast":minion(&json!({"atEndOfControllerTurnProgram":{"effects":[
        {"op":"step","recipients":"source","within":"anywhere-or-stay","layer":"any"}]}}))});
    for to in ["C4", "C3"] {
        scenario(
            &cards,
            &LAND,
            &["beast", "plain", "beast", "plain", "beast", "plain"],
            |session| {
                column(session, ["land"; 4])?;
                let beast = summon(session, "beast", "C4", None)?;
                act(session, |d| d["kind"] == "end-turn")?;
                assert_eq!(offered(session), ["C3", "C4"]);
                checkpoint(session);
                choose(session, to)?;
                assert_eq!(unit(session, &beast)?["location"], to);
                act(session, |d| d["kind"] == "draw")?;
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_minion_steps_as_it_enters_and_strikes_where_it_arrives() {
    let cards = json!({"angel":minion(&json!({"attack":3,"genesisProgram":{"effects":[
        {"op":"step","recipients":"source","within":"anywhere","layer":"any"},
        {"op":"strike","striker":"source","recipients":{"query":
            {"area":"source","relation":"here","controller":"enemy"}}}]}}))});
    scenario(
        &cards,
        &LAND,
        &["angel", "plain", "angel", "plain", "angel", "plain"],
        |session| {
            column(session, ["land"; 4])?;
            pass(session, "spellbook")?;
            let enemy = summon(session, "plain", "C3", None)?;
            pass(session, "spellbook")?;
            let angel = summon(session, "angel", "C4", None)?;
            assert_eq!(unit(session, &angel)?["location"], "C3");
            assert!(unit(session, &enemy).is_none());
            checkpoint(session);
            Some(())
        },
    );
}
