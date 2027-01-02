//! An attacker whose spare damage goes to the site it is on. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, minion, pass, play_site, scenario, state, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn life(session: &Session, seat: &str) -> i64 {
    state(session)["players"][seat]["avatar"]["life"]
        .as_i64()
        .unwrap()
}

/// North's attacker of power 5 hits South's minion at South's only site.
fn attack(tramples: bool, defense: u8, lost: i64, attacks_avatar: bool) {
    let mut beast = minion(&json!({"charge":true,"attack":5,"defense":9}));
    if tramples {
        beast["excessAttackDamageHitsSite"] = json!(true);
    }
    scenario(
        &json!({"beast":beast,"wall":minion(&json!({"defense":defense}))}),
        &LAND,
        &["beast", "wall", "plain", "beast", "wall", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let wall = summon(session, "wall", "C1", None)?;
            pass(session, "atlas")?;
            let beast = summon(session, "beast", "C1", None)?;
            act(session, |d| {
                d["kind"] == "move-and-attack"
                    && d["unitInstanceId"] == beast
                    && d["to"]["cell"] == "C1"
            })?;
            let south = state(session)["players"]["south"]["avatar"]["card"]["instanceId"].clone();
            let target = if attacks_avatar { south } else { wall.clone() };
            act(session, |d| {
                d["kind"] == "declare-attack" && d.to_string().contains(target.as_str().unwrap())
            })?;
            while act(session, |d| {
                d["kind"].as_str().unwrap().starts_with("close-")
            })
            .is_some()
            {}
            assert_eq!(20 - life(session, "south"), lost);
            assert_eq!(
                unit(session, &wall).is_none(),
                !attacks_avatar && defense <= 5
            );
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn what_is_left_after_a_kill_hits_the_site_it_is_on() {
    attack(true, 2, 3, false);
    attack(false, 2, 0, false);
    attack(true, 7, 0, false);
}

#[test]
fn nothing_is_left_over_from_an_avatar() {
    attack(true, 7, 5, true);
}

#[test]
fn it_only_counts_while_it_attacks() {
    let beast = minion(&json!({"attack":5,"defense":9,"excessAttackDamageHitsSite":true}));
    scenario(
        &json!({"beast":beast,"fool":minion(&json!({"charge":true,"defense":1}))}),
        &LAND,
        &["beast", "fool", "plain", "beast", "fool", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let beast = summon(session, "beast", "C1", None)?;
            pass(session, "atlas")?;
            let fool = summon(session, "fool", "C1", None)?;
            act(session, |d| {
                d["kind"] == "move-and-attack"
                    && d["unitInstanceId"] == fool
                    && d["to"]["cell"] == "C1"
            })?;
            act(session, |d| {
                d["kind"] == "declare-attack" && d.to_string().contains(beast.as_str().unwrap())
            })?;
            while act(session, |d| {
                d["kind"].as_str().unwrap().starts_with("close-")
            })
            .is_some()
            {}
            assert_eq!(unit(session, &fool), None::<Value>);
            assert_eq!((life(session, "north"), life(session, "south")), (20, 20));
            Some(())
        },
    );
}

#[test]
fn nothing_is_left_over_when_ward_takes_the_strike() {
    let beast =
        minion(&json!({"charge":true,"attack":5,"defense":9,"excessAttackDamageHitsSite":true}));
    scenario(
        &json!({"beast":beast,"wall":minion(&json!({"defense":2,"ward":true}))}),
        &LAND,
        &["beast", "wall", "plain", "beast", "wall", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let wall = summon(session, "wall", "C1", None)?;
            pass(session, "atlas")?;
            let beast = summon(session, "beast", "C1", None)?;
            act(session, |d| {
                d["kind"] == "move-and-attack"
                    && d["unitInstanceId"] == beast
                    && d["to"]["cell"] == "C1"
            })?;
            act(session, |d| {
                d["kind"] == "declare-attack" && d.to_string().contains(wall.as_str().unwrap())
            })?;
            while act(session, |d| {
                d["kind"].as_str().unwrap().starts_with("close-")
            })
            .is_some()
            {}
            assert!(unit(session, &wall).is_some());
            assert_eq!(life(session, "south"), 20);
            Some(())
        },
    );
}
