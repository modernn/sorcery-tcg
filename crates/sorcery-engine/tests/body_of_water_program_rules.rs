//! Power counted from the source's body of water. Every definition is synthetic.

#[path = "common/turn_programs.rs"]
mod common;

use common::{act, checkpoint, end_turn, minion, opened, unit};
use serde_json::{Value, json};
use sorcery_engine::contract::Seat;
use sorcery_engine::session::Session;

fn undine() -> Value {
    minion(
        &json!({"attack":0,"defense":0,"submerge":true,"staticProgram":{"effects":[
        {"op":"mod-power","amount":1,"recipients":"self","per":{"bodyOfWater":"source"}}]}}),
    )
}

fn overlay(field: &str) -> Value {
    let mut card = json!({"cardType":"aura","manaCost":0,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}});
    card[field] = json!(true);
    card
}

fn power(session: &Session, id: &Value) -> u64 {
    session.public_view(Seat::North).unwrap()["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["instanceId"] == *id)
        .unwrap()["attack"]
        .as_u64()
        .unwrap()
}

fn enter(session: &mut Session, region: &str) -> Value {
    act(session, |d| {
        d["kind"] == "summon-minion"
            && d["cardId"] == "undine"
            && d["cell"] == "C4"
            && d["region"].as_str().unwrap_or("surface") == region
    })
    .0["cardInstanceId"]
        .clone()
}

fn play(session: &mut Session, cell: &str) {
    act(session, |d| d["kind"] == "play-site" && d["cell"] == cell);
}

fn turn(session: &mut Session) {
    end_turn(session);
    act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
}

fn cover(session: &mut Session, card: &str, cells: &[&str; 4]) {
    act(session, |d| {
        d["kind"] == "cast-aura"
            && d["cardId"] == card
            && cells
                .iter()
                .all(|cell| d["cells"].as_array().unwrap().contains(&json!(cell)))
    });
}

fn water_game(third: &str) -> Session {
    let mut cards = json!({
        "site":{"cardType":"site","elements":["water"]},
        "undine":undine(),
        "drought":overlay("affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold"),
    });
    cards[third] = match third {
        "bolt" => json!({"cardType":"magic","manaCost":0,"damageTargetUnit":2,
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0}}),
        _ => overlay("silenceMinionsAtAffectedSites"),
    };
    opened(&["undine", "drought", third], &cards)
}

/// Water at C4, C3, C2 and C1; north to act.
fn joined(session: &mut Session) {
    turn(session);
    play(session, "C1");
    turn(session);
    play(session, "C3");
    turn(session);
    play(session, "C2");
    turn(session);
}

#[test]
fn it_counts_connected_water_of_either_player_as_the_group_grows() {
    let mut session = water_game("bolt");
    let id = enter(&mut session, "surface");
    assert_eq!(power(&session, &id), 1);
    turn(&mut session);
    play(&mut session, "C1");
    assert_eq!(power(&session, &id), 1, "separate water is not counted");
    turn(&mut session);
    play(&mut session, "C3");
    assert_eq!(power(&session, &id), 2);
    turn(&mut session);
    play(&mut session, "C2");
    assert_eq!(power(&session, &id), 4, "C2 joins the two groups");
    checkpoint(&mut session);
}

#[test]
fn it_is_zero_off_water_and_survives_undamaged() {
    let mut session = water_game("bolt");
    let id = enter(&mut session, "surface");
    joined(&mut session);
    cover(&mut session, "drought", &["B4", "C4", "B3", "C3"]);
    assert_eq!(power(&session, &id), 0);
    assert!(unit(&session, &id).is_some());
}

#[test]
fn a_damaged_source_dies_when_its_water_shrinks() {
    let mut session = water_game("bolt");
    let id = enter(&mut session, "surface");
    joined(&mut session);
    act(&mut session, |d| {
        d["kind"] == "cast-magic" && d["target"]["instanceId"] == id
    });
    assert_eq!(unit(&session, &id).unwrap()["damage"], 2);
    // C4 alone is left connected to the source.
    cover(&mut session, "drought", &["B2", "C2", "B3", "C3"]);
    assert!(unit(&session, &id).is_none());
    checkpoint(&mut session);
}

#[test]
fn silence_removes_the_count() {
    let mut session = water_game("quiet");
    let id = enter(&mut session, "surface");
    cover(&mut session, "quiet", &["B4", "C4", "B3", "C3"]);
    assert_eq!(power(&session, &id), 0);
}

#[test]
fn a_submerged_source_counts_the_water_above_it() {
    let mut session = water_game("bolt");
    let id = enter(&mut session, "underwater");
    assert_eq!(power(&session, &id), 1);
}

#[test]
fn only_the_exact_shape_loads() {
    let exact = json!({"undine":undine()});
    Session::new(&common::manifest(1, &["undine"; 3], &exact)).unwrap();
    for refused in [
        json!({"bodyOfWater":"realm"}),
        json!({"bodyOfWater":{"source":null}}),
        json!({"bodyOfWater":"source","controller":"allied"}),
    ] {
        let mut card = undine();
        card["staticProgram"]["effects"][0]["per"] = refused.clone();
        let loaded = Session::new(&common::manifest(
            1,
            &["undine"; 3],
            &json!({"undine":card}),
        ));
        assert!(loaded.is_err(), "{refused}");
    }
    let mut wide = undine();
    wide["occupiesSquareArea"] = json!(2);
    let loaded = Session::new(&common::manifest(
        1,
        &["undine"; 3],
        &json!({"undine":wide}),
    ));
    assert!(
        loaded.is_err(),
        "a wide source could touch two bodies of water"
    );
}

#[test]
fn a_source_that_switches_off_its_sites_affinity_has_no_water() {
    let mut dulls = undine();
    dulls["siteProvidesNoThreshold"] = json!(true);
    dulls["defense"] = json!(1);
    let cards = json!({"undine":dulls,"site":{"cardType":"site","elements":["water"]}});
    let mut session = opened(&["undine"; 3], &cards);
    let id = enter(&mut session, "surface");
    assert_eq!(power(&session, &id), 0);
    checkpoint(&mut session);
}
