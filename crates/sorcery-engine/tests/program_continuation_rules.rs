//! A program that pauses partway must resume from a checkpoint exactly as it would have run on.
//! Each case stops one program at a decision, restores it from a serialized checkpoint, finishes
//! both games the same way and compares them. Every fixture definition is synthetic.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use sorcery_engine::canonical::{canonical_json, identity_hash};
use sorcery_engine::checkpoint::{
    create_game_checkpoint, parse_game_checkpoint, resume_game_checkpoint,
    serialize_game_checkpoint,
};
use sorcery_engine::contract::{ActionRequest, Receipt};
use sorcery_engine::session::{Session, StepResult};

fn with(mut base: Value, extra: &Value) -> Value {
    base.as_object_mut()
        .expect("card facts")
        .extend(extra.as_object().expect("extra facts").clone());
    base
}

fn minion(extra: &Value) -> Value {
    with(
        json!({"cardType":"minion","attack":1,"defense":3,"manaCost":0,"summonToAnySite":true,
            "subtypes":[],"thresholds":{"air":0,"earth":0,"fire":0,"water":0}}),
        extra,
    )
}

fn magic(effects: &Value) -> Value {
    json!({"cardType":"magic","manaCost":0,"effectProgram":{"effects":effects},
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}})
}

fn minions() -> Value {
    json!({"area":{"realm":{}},"kind":"minion"})
}

fn demons() -> Value {
    with(minions(), &json!({"subtype":"Demon"}))
}

fn enemy_avatar() -> Value {
    json!({"query":{"area":{"realm":{}},"kind":"avatar","controller":"enemy"}})
}

fn pause() -> Value {
    json!({"op":"draw-card"})
}

/// North's first turn with one site and every minion of its opening hand in the realm, on the
/// first seed that deals `hand`. The spell stays in hand.
fn opened(cards: &[(&str, Value)], hand: &[&str]) -> Session {
    (1..400)
        .find_map(|seed| {
            let mut value = json!({
                "schemaVersion":1,"engineVersion":"sorcery-core-v1","firstSeat":"north","seed":seed,
                "authority":{"mode":"synthetic","revisionId":"synthetic-program-continuation-v1",
                    "contentHash":identity_hash(&json!({"fixture":"program-continuation"})).unwrap()},
                "cards":{"site":{"cardType":"site","elements":["earth"]},
                    "filler":minion(&json!({})),
                    "avatar":{"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false}},
                "decks":{
                    "north":{"avatar":"avatar","atlas":vec!["site";10],
                        "spellbook":hand.iter().copied().chain(["filler";3]).collect::<Vec<_>>()},
                    "south":{"avatar":"avatar","atlas":vec!["site";10],"spellbook":vec!["filler";6]}}});
            for (name, facts) in cards {
                value["cards"][*name] = facts.clone();
            }
            value["manifestId"] = json!(identity_hash(&value).unwrap());
            let mut session = Session::new(&canonical_json(&value).unwrap()).expect("manifest");
            for _ in 0..2 {
                act(&mut session, |d| {
                    d["kind"] == "mulligan"
                        && d["atlasOrder"] == json!([])
                        && d["spellbookOrder"] == json!([])
                });
            }
            let mut dealt = state(&session)["players"]["north"]["hand"]["spellbook"]
                .as_array()
                .unwrap()
                .iter()
                .map(|card| card["cardId"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>();
            dealt.sort();
            let mut wanted = hand.to_vec();
            wanted.sort_unstable();
            if dealt != wanted {
                return None;
            }
            act(&mut session, |d| {
                d["kind"] == "play-site" && d["cell"] == "C4"
            });
            for name in hand.iter().filter(|name| **name != "spell") {
                act(&mut session, |d| {
                    d["kind"] == "summon-minion" && d["cardId"] == *name && d["cell"] == "C4"
                });
            }
            Some(session)
        })
        .expect("a seed that deals the hand")
}

fn state(session: &Session) -> Value {
    session.replay_value().expect("replay value")["state"].clone()
}

fn act(session: &mut Session, predicate: impl Fn(&Value) -> bool) -> Receipt {
    let action = session
        .legal_actions()
        .expect("legal actions")
        .into_iter()
        .find(|action| predicate(&action.descriptor))
        .expect("an issued action");
    let StepResult::Accepted(receipt) = session
        .step(ActionRequest {
            action_id: action.action_id.to_string(),
            seat: action.seat,
            state_version: action.state_version,
        })
        .expect("step")
    else {
        panic!("an issued action must be accepted");
    };
    receipt
}

fn cast(session: &mut Session) -> Receipt {
    act(session, |d| d["kind"] == "cast-magic")
}

fn draw_site(session: &mut Session) -> Receipt {
    act(session, |d| {
        d["kind"] == "choose-ability-draw" && d["zone"] == "atlas"
    })
}

fn place_token(session: &mut Session) -> Receipt {
    act(session, |d| {
        d["kind"] == "choose-ability-location" && d["location"]["region"] == "surface"
    })
}

/// Restores the paused game, finishes both with `finish` and returns the last receipt.
fn finish_both(session: &mut Session, finish: impl Fn(&mut Session) -> Receipt) -> Receipt {
    let serialized =
        serialize_game_checkpoint(&create_game_checkpoint(session).expect("checkpoint"))
            .expect("serialized checkpoint");
    let mut restored =
        resume_game_checkpoint(&parse_game_checkpoint(&serialized).expect("parsed checkpoint"))
            .expect("restored checkpoint");
    assert_eq!(state(&restored), state(session));
    assert_eq!(
        restored.legal_actions().unwrap(),
        session.legal_actions().unwrap()
    );
    let receipt = finish(session);
    assert_eq!(finish(&mut restored), receipt);
    assert_eq!(
        restored.replay_value().unwrap(),
        session.replay_value().unwrap()
    );
    assert!(session.verify_replay().expect("replay"));
    receipt
}

fn south_life(session: &Session) -> i64 {
    state(session)["players"]["south"]["avatar"]["life"]
        .as_i64()
        .expect("life")
}

fn unit_ids(session: &Session, card_id: &str) -> Vec<String> {
    state(session)["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|unit| unit["cardId"] == card_id)
        .map(|unit| unit["instanceId"].as_str().unwrap().to_owned())
        .collect()
}

fn types(receipt: &Receipt) -> Vec<&str> {
    receipt
        .events
        .iter()
        .map(|event| event.event_type.as_str())
        .collect()
}

#[test]
fn a_count_after_a_pause_uses_the_units_still_there() {
    let mut session = opened(
        &[
            ("frail", minion(&json!({"defense":1}))),
            ("sturdy", minion(&json!({}))),
            (
                "spell",
                magic(&json!([
                    {"op":"damage","amount":1,"recipients":{"query":minions()}},
                    pause(),
                    {"op":"damage","amount":{"count":minions()},"recipients":enemy_avatar()}])),
            ),
        ],
        &["frail", "sturdy", "spell"],
    );
    cast(&mut session);
    assert_eq!(south_life(&session), 20);
    finish_both(&mut session, draw_site);
    // Two stood when the spell was cast and one when it counted.
    assert!(unit_ids(&session, "frail").is_empty());
    assert_eq!(south_life(&session), 19);
}

#[test]
fn a_passed_condition_holds_after_its_witnesses_are_gone() {
    let demon = |extra: Value| minion(&with(json!({"subtypes":["Demon"]}), &extra));
    let mut session = opened(
        &[
            ("imp", demon(json!({"deathriteDrawSite":true}))),
            ("fiend", demon(json!({"deathriteDrawSite":true}))),
            (
                "spell",
                magic(&json!([
                    {"op":"if","then":2,"condition":{"exists":{"query":demons(),"atLeast":2}}},
                    {"op":"destroy","recipients":{"query":demons()}},
                    {"op":"damage","amount":2,"recipients":enemy_avatar()},
                    {"op":"damage","amount":3,"recipients":enemy_avatar()}])),
            ),
        ],
        &["imp", "fiend", "spell"],
    );
    cast(&mut session);
    // The two Deathrites wait for their order between the guarded operations.
    assert_eq!(state(&session)["phase"], "trigger-order");
    assert_eq!(south_life(&session), 20);
    finish_both(&mut session, |session| {
        act(session, |d| d["kind"] == "order-triggers")
    });
    assert!(unit_ids(&session, "imp").is_empty() && unit_ids(&session, "fiend").is_empty());
    assert_eq!(south_life(&session), 15);
}

#[test]
fn a_token_after_a_skipped_block_keeps_its_own_identity() {
    let summon = json!({"op":"summon-token","token":"token","count":1,
        "destination":{"choose-site":{"area":"realm","controller":"allied"}}});
    let made = |subtype: &str| {
        let mut session = opened(
            &[
                ("witness", minion(&json!({"subtypes":[subtype]}))),
                ("sturdy", minion(&json!({}))),
                ("token", minion(&json!({"token":true}))),
                (
                    "spell",
                    magic(&json!([
                        {"op":"if","then":1,"condition":{"exists":{"query":demons(),"atLeast":1}}},
                        {"op":"summon-token","token":"token","count":1,
                            "destination":{"each-site":{"area":"realm","controller":"allied"}}},
                        pause(),
                        summon])),
                ),
            ],
            &["witness", "sturdy", "spell"],
        );
        cast(&mut session);
        if subtype == "Demon" {
            place_token(&mut session);
        }
        let before = unit_ids(&session, "token");
        let finished = finish_both(&mut session, |session| {
            draw_site(session);
            place_token(session)
        });
        assert!(types(&finished).contains(&"magic-resolved"));
        let after = unit_ids(&session, "token");
        assert_eq!(after.len(), before.len() + 1);
        assert_eq!(after.iter().collect::<BTreeSet<_>>().len(), after.len());
        before.len()
    };
    assert_eq!(made("Demon"), 1);
    assert_eq!(made("Beast"), 0);
}

#[test]
fn operations_after_a_banish_ignore_the_banished() {
    let mut session = opened(
        &[
            (
                "imp",
                minion(&json!({"subtypes":["Demon"],"deathriteDrawSite":true})),
            ),
            ("sturdy", minion(&json!({}))),
            (
                "spell",
                magic(&json!([
                    {"op":"banish","recipients":{"query":demons()}},
                    pause(),
                    {"op":"damage","amount":1,"recipients":{"query":minions()}},
                    {"op":"damage","amount":{"count":minions()},"recipients":enemy_avatar()}])),
            ),
        ],
        &["imp", "sturdy", "spell"],
    );
    let imp = unit_ids(&session, "imp").remove(0);
    let banished = cast(&mut session);
    // Leaving by banishment is not dying, so its Deathrite does not draw.
    assert!(!types(&banished).contains(&"site-drawn"));
    assert!(unit_ids(&session, "imp").is_empty());
    let finished = finish_both(&mut session, draw_site);
    assert!(
        finished
            .events
            .iter()
            .all(|event| event.payload["instanceId"] != imp.as_str())
    );
    let after = state(&session);
    let sturdy = after["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["cardId"] == "sturdy")
        .expect("the other minion");
    assert_eq!(sturdy["damage"], 1);
    assert_eq!(south_life(&session), 19);
    assert!(
        !after["players"]["north"]["cemetery"]
            .as_array()
            .unwrap()
            .iter()
            .any(|card| card["instanceId"] == imp.as_str())
    );
}
