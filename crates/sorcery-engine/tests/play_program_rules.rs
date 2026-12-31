//! A site that may also be played at a corner of the realm. Every definition is synthetic.

#[path = "common/turn_programs.rs"]
mod common;

use std::collections::BTreeSet;

use common::{act, checkpoint, end_turn, minion, state};
use serde_json::{Value, json};
use sorcery_engine::canonical::{canonical_json, identity_hash};
use sorcery_engine::session::Session;

fn cornerstone() -> Value {
    json!({"cardType":"site","elements":["earth"],
        "playProgram":{"allow":[{"at":"realm-corner"}]}})
}

fn manifest(seed: u32, corner: &Value, spell: &str) -> String {
    let mut value = json!({
        "schemaVersion":1,"engineVersion":"sorcery-core-v1","firstSeat":"north","seed":seed,
        "authority":{"mode":"synthetic","revisionId":"synthetic-play-program-v1",
            "contentHash":identity_hash(&json!({"fixture":"play-program"})).unwrap()},
        "cards":{
            "avatar":{"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false},
            "site":{"cardType":"site","elements":["earth"]},
            "corner":corner,
            "plain":minion(&json!({})),
            "wreck":{"cardType":"magic","manaCost":0,"destroyTargetSite":true,
                "thresholds":{"air":0,"earth":0,"fire":0,"water":0}},
            "extra":{"cardType":"magic","manaCost":0,"drawSiteThenMayPlayLandSite":true,
                "thresholds":{"air":0,"earth":0,"fire":0,"water":0}}},
        "decks":{
            "north":{"avatar":"avatar","atlas":["site","corner","site","corner","site","corner","site","corner"],
                "spellbook":vec![spell;8]},
            "south":{"avatar":"avatar","atlas":vec!["site";8],"spellbook":vec!["plain";8]}}});
    // A manifest may define only the cards its decks use.
    let unused = if spell == "extra" { "wreck" } else { "extra" };
    value["cards"].as_object_mut().unwrap().remove(unused);
    value["manifestId"] = json!(identity_hash(&value).unwrap());
    canonical_json(&value).unwrap()
}

fn cells(session: &Session, card: &str) -> BTreeSet<String> {
    session
        .legal_actions()
        .unwrap()
        .into_iter()
        .filter(|action| {
            action.descriptor["kind"] == "play-site" && action.descriptor["cardId"] == card
        })
        .map(|action| action.descriptor["cell"].as_str().unwrap().to_owned())
        .collect()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// North holds both cards after keeping, before any site is in the realm.
fn before_first_site(spell: &str) -> Session {
    (1..=256)
        .find_map(|seed| {
            let mut session = Session::new(&manifest(seed, &cornerstone(), spell)).unwrap();
            for _ in 0..2 {
                act(&mut session, |d| {
                    d["kind"] == "mulligan"
                        && d["atlasOrder"] == json!([])
                        && d["spellbookOrder"] == json!([])
                });
            }
            let hand = state(&session)["players"]["north"]["hand"]["atlas"].clone();
            let count = |id: &str| {
                hand.as_array()
                    .unwrap()
                    .iter()
                    .filter(|card| card["cardId"] == id)
                    .count()
            };
            (count("corner") == 2 && count("site") == 1).then_some(session)
        })
        .expect("bounded opening hand")
}

fn play(session: &mut Session, card: &str, cell: &str) {
    act(session, |d| {
        d["kind"] == "play-site" && d["cardId"] == card && d["cell"] == cell
    });
}

fn next_north_turn(session: &mut Session, south_cell: &str) {
    end_turn(session);
    act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
    play(session, "site", south_cell);
    end_turn(session);
    act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
}

#[test]
fn corners_are_added_for_that_card_alone_and_only_while_empty() {
    let mut session = before_first_site("wreck");
    play(&mut session, "site", "C4");
    next_north_turn(&mut session, "C1");
    let adjacent = ["B4", "C3", "D4"];
    assert_eq!(
        cells(&session, "corner"),
        set(&["A1", "A4", "B4", "C3", "D4", "E1", "E4"])
    );
    if !cells(&session, "site").is_empty() {
        assert_eq!(cells(&session, "site"), set(&adjacent));
    }
    play(&mut session, "corner", "A1");
    checkpoint(&mut session);
    next_north_turn(&mut session, "C2");
    let now = cells(&session, "corner");
    assert!(!now.contains("A1") && now.contains("A4") && now.contains("E1"));
}

#[test]
fn a_first_site_goes_under_the_avatar_and_not_to_a_corner() {
    let mut session = before_first_site("wreck");
    assert_eq!(cells(&session, "site"), set(&["C4"]));
    assert_eq!(cells(&session, "corner"), set(&["C4"]));
    play(&mut session, "corner", "C4");
    checkpoint(&mut session);
}

#[test]
fn a_corner_that_holds_rubble_is_still_empty() {
    let mut session = before_first_site("wreck");
    play(&mut session, "site", "C4");
    next_north_turn(&mut session, "C1");
    play(&mut session, "corner", "A1");
    act(&mut session, |d| {
        d["kind"] == "cast-magic" && d.to_string().contains("A1")
    });
    next_north_turn(&mut session, "C2");
    assert!(cells(&session, "corner").contains("A1"));
    let (_, receipt) = act(&mut session, |d| {
        d["kind"] == "play-site" && d["cardId"] == "corner" && d["cell"] == "A1"
    });
    assert!(common::types(&receipt).contains(&"rubble-replaced"));
}

#[test]
fn the_extra_site_play_offers_corners_too() {
    let mut session = before_first_site("extra");
    play(&mut session, "site", "C4");
    act(&mut session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == "extra"
    });
    assert_eq!(state(&session)["phase"], "filtered-site-play");
    assert!(cells(&session, "corner").contains("E1"));
    play(&mut session, "corner", "E1");
    checkpoint(&mut session);
}

#[test]
fn only_the_exact_shape_loads() {
    Session::new(&manifest(1, &cornerstone(), "extra")).unwrap();
    for refused in [
        json!({"allow":[]}),
        json!({"allow":[{"at":"corner"}]}),
        json!({"allow":[{"at":{"realm-corner":null}}]}),
        json!({"allow":[{"at":"realm-corner","cost":1}]}),
        json!({"allow":[{"at":"realm-corner"}],"":1}),
        json!({"allow":[{"at":"realm-corner"},{"at":"realm-corner"}]}),
        json!({"allow":[{"at":"realm-corner"}],"condition":null}),
    ] {
        let mut card = cornerstone();
        card["playProgram"] = refused.clone();
        assert!(
            Session::new(&manifest(1, &card, "extra")).is_err(),
            "{refused}"
        );
    }
}
