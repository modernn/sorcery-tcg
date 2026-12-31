//! Banishing the dead as an activation cost, amounts read from what was banished, and skipped
//! untaps. Every fixture definition is synthetic.

#[path = "common/turn_programs.rs"]
mod common;

use common::{act, checkpoint, end_turn, manifest, minion, opened, state, summon, types, unit};
use serde_json::{Value, json};
use sorcery_engine::contract::Receipt;
use sorcery_engine::session::Session;

fn banish_fire() -> Value {
    json!({"cost":"banish-dead","kind":"minion","element":"fire"})
}

fn avatar(cost: &Value, effects: &Value) -> Value {
    json!({"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false,
        "activatedProgram":{"cost":cost,"program":{"effects":effects}}})
}

fn drain() -> Value {
    json!({"op":"lose-life","who":"opponent","amount":{"banishedThreshold":"fire"}})
}

fn uses(session: &Session) -> usize {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .filter(|action| action.descriptor["kind"] == "activate-program")
        .count()
}

fn activate(session: &mut Session) -> Receipt {
    act(session, |d| d["kind"] == "activate-program").1
}

fn activate_from(session: &mut Session, id: &Value) -> Receipt {
    act(session, |d| {
        d["kind"] == "activate-program" && d["sourceInstanceId"] == *id
    })
    .1
}

fn cemetery(session: &Session, seat: &str) -> Vec<Value> {
    state(session)["players"][seat]["cemetery"]
        .as_array()
        .unwrap()
        .iter()
        .map(|card| card["cardId"].clone())
        .collect()
}

/// North's deck holds one more of each named card, which `miller` puts in the cemetery. Every one
/// of South's milled minions has a fire frame.
fn cards(north: &[&str; 3], cost: &Value, effects: &Value) -> Value {
    let mut cards = json!({
        "avatar":avatar(cost, effects),
        "plain":minion(&json!({"elements":["fire"]})),
        "fiery":minion(&json!({"elements":["fire","water"],
            "thresholds":{"air":0,"earth":0,"fire":2,"water":1}})),
        "unframed":minion(&json!({"thresholds":{"air":0,"earth":0,"fire":3,"water":0}})),
        "framed":minion(&json!({"elements":["fire"]})),
        "miller":minion(&json!({"elements":[],"genesisProgram":{"effects":[
            {"op":"mill","who":"controller","zone":"spellbook","count":3},
            {"op":"mill","who":"opponent","zone":"spellbook","count":1}]}})),
    });
    cards
        .as_object_mut()
        .unwrap()
        .retain(|id, _| ["avatar", "plain"].contains(&id.as_str()) || north.contains(&id.as_str()));
    cards
}

fn next_turn(session: &mut Session) {
    end_turn(session);
    act(session, |d| d["kind"] == "draw" && d["zone"] == "spellbook");
    if state(session)["turnNumber"] == 2 {
        act(session, |d| d["kind"] == "play-site");
    }
    end_turn(session);
    act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
}

#[test]
fn banishing_the_dead_pays_and_fixes_the_amount() {
    let mut session = opened(
        &["miller", "fiery", "unframed"],
        &cards(
            &["miller", "fiery", "unframed"],
            &json!([banish_fire()]),
            &json!([drain()]),
        ),
    );
    summon(&mut session, "miller");
    assert_eq!(cemetery(&session, "north").len(), 3);
    assert_eq!(uses(&session), 1);
    let receipt = activate(&mut session);
    assert_eq!(
        types(&receipt)
            .iter()
            .filter(|kind| **kind == "minion-banished")
            .count(),
        2
    );
    assert_eq!(state(&session)["players"]["south"]["avatar"]["life"], 15);
    assert_eq!(cemetery(&session, "north"), [json!("miller")]);
    assert_eq!(cemetery(&session, "south"), [json!("plain")], "own only");
    checkpoint(&mut session);
    // An empty cemetery still pays, for nothing.
    let receipt = activate(&mut session);
    assert!(!types(&receipt).contains(&"minion-banished"));
    assert_eq!(state(&session)["players"]["south"]["avatar"]["life"], 15);
}

#[test]
fn a_fire_frame_without_a_fire_threshold_adds_nothing() {
    let mut session = opened(
        &["miller", "framed", "miller"],
        &cards(
            &["miller", "framed", "miller"],
            &json!([banish_fire()]),
            &json!([drain()]),
        ),
    );
    summon(&mut session, "miller");
    activate(&mut session);
    assert_eq!(state(&session)["players"]["south"]["avatar"]["life"], 20);
    assert_eq!(cemetery(&session, "north").len(), 2);
}

#[test]
fn the_amount_survives_a_pause() {
    let effects = json!([
        {"op":"choose-unit","relation":"nearby","kind":"minion"},
        {"op":"damage","recipients":"chosen","amount":{"banishedThreshold":"fire"}}
    ]);
    let mut session = opened(
        &["miller", "fiery", "framed"],
        &cards(
            &["miller", "fiery", "framed"],
            &json!([banish_fire()]),
            &effects,
        ),
    );
    let id = summon(&mut session, "miller");
    let _other = summon(&mut session, "framed");
    activate(&mut session);
    assert_eq!(cemetery(&session, "north"), [json!("miller")]);
    checkpoint(&mut session);
    act(&mut session, |d| {
        d["kind"] == "choose-ability" && d["target"]["instanceId"] == id
    });
    assert_eq!(unit(&session, &id).unwrap()["damage"], 2);
    checkpoint(&mut session);
}

/// The whole ability of one of the starter-deck avatars, on synthetic cards: the direction is
/// chosen after the cost is paid, and allies where the shot starts are passed over.
#[test]
fn an_avatar_shoots_a_projectile_for_what_it_banished() {
    let north = ["miller", "fiery", "framed"];
    let effects = json!([
        {"op":"choose-direction"},
        {"op":"projectile","amount":{"banishedThreshold":"fire"},"element":"fire"}
    ]);
    let cost = json!([{"cost":"tap"}, banish_fire()]);
    let mut session = opened(&north, &cards(&north, &cost, &effects));
    summon(&mut session, "miller");
    let ally = summon(&mut session, "framed");
    assert_eq!(uses(&session), 0, "its avatar tapped to play a site");
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "spellbook"
    });
    act(&mut session, |d| d["kind"] == "play-site");
    let foe = act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == "plain" && d["cell"] != "C4"
    })
    .0;
    let (foe, cell) = (foe["cardInstanceId"].clone(), foe["cell"].clone());
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    act(&mut session, |d| {
        d["kind"] == "play-site" && d["cell"] == "C3"
    });
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    act(&mut session, |d| {
        d["kind"] == "play-site" && d["cell"] == "C2"
    });
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    assert_eq!(cell, "C1");
    let paid = activate(&mut session);
    assert!(types(&paid).contains(&"minion-banished"));
    checkpoint(&mut session);
    act(&mut session, |d| {
        d["kind"] == "choose-ability-direction" && d["shotDirection"] == "south"
    });
    // South's avatar stands there too, so the shooter picks.
    act(&mut session, |d| {
        d["kind"] == "choose-ability" && d["target"]["instanceId"] == foe
    });
    assert_eq!(unit(&session, &foe).unwrap()["damage"], 2);
    assert_eq!(unit(&session, &ally).unwrap()["damage"], 0);
    assert!(uses(&session) == 0);
    checkpoint(&mut session);
}

fn here(op: &str) -> Value {
    json!({"op":op,"recipients":{"query":{"area":"source","kind":"minion"}}})
}

fn source(effects: &Value) -> Value {
    minion(&json!({"activatedProgram":{"limit":"once-per-turn","program":{"effects":effects}}}))
}

fn tapped(session: &Session, id: &Value) -> bool {
    unit(session, id).unwrap()["tapped"] == true
}

#[test]
fn a_skipped_untap_costs_one_untap_step_and_never_adds_up() {
    let freezer = source(&json!([here("tap"), here("skip-next-untap")]));
    let mut session = opened(
        &["freezer", "freezer", "plain"],
        &json!({"freezer":freezer}),
    );
    let first = summon(&mut session, "freezer");
    let second = summon(&mut session, "freezer");
    let plain = summon(&mut session, "plain");
    activate_from(&mut session, &first);
    let again = activate_from(&mut session, &second);
    assert!(!types(&again).contains(&"minion-skips-next-untap"));
    assert_eq!(unit(&session, &plain).unwrap()["skipsNextUntap"], true);
    checkpoint(&mut session);
    next_turn(&mut session);
    assert!(tapped(&session, &plain));
    assert!(unit(&session, &plain).unwrap()["skipsNextUntap"].is_null());
    next_turn(&mut session);
    assert!(!tapped(&session, &plain));
}

#[test]
fn an_untap_effect_uses_up_the_skip() {
    let cards = json!({
        "freezer":source(&json!([here("tap"), here("skip-next-untap")])),
        "waker":source(&json!([here("untap")])),
    });
    let mut session = opened(&["freezer", "waker", "waker"], &cards);
    let freezer = summon(&mut session, "freezer");
    let first = summon(&mut session, "waker");
    let second = summon(&mut session, "waker");
    activate_from(&mut session, &freezer);
    let used = activate_from(&mut session, &first);
    assert!(!types(&used).contains(&"minion-untapped"));
    assert!(tapped(&session, &freezer));
    activate_from(&mut session, &second);
    assert!(!tapped(&session, &freezer));
}

#[test]
fn unsupported_shapes_are_refused_at_load() {
    let other = |field: &str, value: &str| {
        let mut cost = banish_fire();
        cost[field] = json!(value);
        cost
    };
    let refused = [
        (json!([{"cost":"tap"}]), drain(), "does not banish"),
        (
            json!([other("element", "water")]),
            drain(),
            "does not banish",
        ),
        (json!([other("element", "ice")]), drain(), "unknown variant"),
        (json!([other("kind", "site")]), drain(), "unknown variant"),
        (json!([other("where", "realm")]), drain(), "unknown field"),
        (
            json!([banish_fire(), other("element", "water")]),
            drain(),
            "at most once",
        ),
        (
            json!([{"cost":"tap"}]),
            json!({"op":"skip-next-untap","recipients":{"query":{"area":"source"}}}),
            "minion-only",
        ),
    ];
    for (cost, effect, expected) in refused {
        let cards = json!({"avatar":avatar(&cost, &json!([effect]))});
        let error = Session::new(&manifest(1, &["plain", "plain", "plain"], &cards))
            .err()
            .expect("refused")
            .to_string();
        assert!(error.contains(expected), "{expected}: {error}");
    }
    let cards = json!({"plain":minion(&json!({"genesisProgram":{"effects":[drain()]}}))});
    assert!(Session::new(&manifest(1, &["plain", "plain", "plain"], &cards)).is_err());
}
