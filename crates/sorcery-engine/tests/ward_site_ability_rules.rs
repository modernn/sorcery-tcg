//! A site's Ward against abilities: an opponent's ability that targets its location, and any
//! ability that would destroy the site.

#[path = "common/turn_programs.rs"]
mod turn_programs;

use serde_json::{Value, json};
use turn_programs::{
    Session, act, checkpoint, end_turn, minion, opened, position, state, types, unit,
};

fn ward_spell() -> Value {
    json!({"cardType":"magic","manaCost":0,"wardNearbyMinionOrSite":true,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}})
}

fn pass(session: &mut Session) {
    end_turn(session);
    act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
}

fn play(session: &mut Session, cell: &str) {
    act(session, |d| d["kind"] == "play-site" && d["cell"] == cell);
}

fn site(session: &Session, cell: &str) -> Value {
    state(session)["realm"]["sites"][cell].clone()
}

fn ward(session: &mut Session, cell: &str) {
    let id = site(session, cell)["instanceId"].clone();
    act(session, |d| d["targetSiteInstanceId"] == id);
    assert_eq!(site(session, cell)["warded"], true);
}

#[test]
fn an_opposing_ward_stops_the_random_damage_at_a_targeted_location() {
    for warded in [false, true] {
        let mut session = opened(
            &["bolt", "bolt", "bolt"],
            &json!({
                "avatar":{"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false,
                    "tapDamageRandomOtherUnitAtNearbyLocationPerAirThresholdCastThisTurn":true},
                "bolt":minion(&json!({"thresholds":{"air":1,"earth":0,"fire":0,"water":0}})),
                "plain":ward_spell(),
                "site":{"cardType":"site","elements":["air"]},
            }),
        );
        pass(&mut session);
        play(&mut session, "C1");
        pass(&mut session);
        play(&mut session, "C3");
        pass(&mut session);
        play(&mut session, "C2");
        if warded {
            ward(&mut session, "C2");
        }
        pass(&mut session);
        let avatar = state(&session)["players"]["north"]["avatar"]["card"]["instanceId"].clone();
        act(&mut session, |d| {
            d["kind"] == "move-and-attack"
                && d["unitInstanceId"] == avatar
                && d["to"]["cell"] == "C3"
        });
        if state(&session)["phase"] != "main" {
            act(&mut session, |d| d["kind"] == "decline-attack");
        }
        pass(&mut session);
        pass(&mut session);
        let there = act(&mut session, |d| {
            d["kind"] == "summon-minion" && d["cell"] == "C2"
        })
        .0["cardInstanceId"]
            .clone();
        let (_, receipt) = act(&mut session, |d| {
            d["kind"] == "activate-sparkmage" && d["targetLocation"]["cell"] == "C2"
        });
        assert_eq!(types(&receipt).contains(&"ward-broken"), warded);
        assert_eq!(receipt.random_draws.is_empty(), warded);
        assert_ne!(site(&session, "C2")["warded"], true);
        assert_eq!(
            unit(&session, &there).unwrap()["damage"],
            if warded { 0 } else { 1 }
        );
        assert_eq!(
            state(&session)["players"]["north"]["avatar"]["tapped"],
            true
        );
        checkpoint(&mut session);
    }
}

/// North holds C4 to C2 and south C1; either player's Ward spell comes from this hand.
fn sinkholes() -> Session {
    let mut session = opened(
        &["ward", "ward", "ward"],
        &json!({
            "plain":ward_spell(),
            "site":{"cardType":"site","elements":["earth"],"sacrificeToDestroyNearbySite":true},
            "ward":ward_spell(),
        }),
    );
    pass(&mut session);
    play(&mut session, "C1");
    ward(&mut session, "C1");
    for cell in ["C3", "C2"] {
        pass(&mut session);
        play(&mut session, cell);
        if cell == "C3" {
            pass(&mut session);
        }
    }
    session
}

fn sink(session: &mut Session, source: &str, target: &str) -> sorcery_engine::contract::Receipt {
    let id = site(session, source)["instanceId"].clone();
    act(session, |d| {
        d["kind"] == "activate-site-destruction"
            && d["sourceSiteInstanceId"] == id
            && d["targetCell"] == target
    })
    .1
}

#[test]
fn a_ward_saves_a_site_from_destruction_by_either_player_and_the_sacrifice_is_still_paid() {
    for target in ["C1", "C3"] {
        let mut session = sinkholes();
        if target == "C3" {
            ward(&mut session, "C3");
        }
        let receipt = sink(&mut session, "C2", target);
        assert!(position(&receipt, "site-sacrificed") < position(&receipt, "ward-broken"));
        assert!(!types(&receipt).contains(&"site-destroyed"));
        assert!(site(&session, "C2")["cardId"].is_null());
        assert!(site(&session, target)["cardId"].is_string());
        assert_ne!(site(&session, target)["warded"], true);
        checkpoint(&mut session);
    }
}

#[test]
fn a_ward_does_not_save_the_site_being_sacrificed() {
    let mut session = sinkholes();
    ward(&mut session, "C3");
    let receipt = sink(&mut session, "C3", "C3");
    assert!(!types(&receipt).contains(&"ward-broken"));
    assert!(site(&session, "C3")["cardId"].is_null());
    checkpoint(&mut session);
}
