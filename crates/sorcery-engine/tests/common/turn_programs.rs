//! Synthetic fixture for programs that trigger at a turn boundary.
#![allow(dead_code)] // Each test binary uses a subset.

use serde_json::{Value, json};
use sorcery_engine::canonical::{canonical_json, identity_hash};
use sorcery_engine::checkpoint::{create_game_checkpoint, resume_game_checkpoint};
use sorcery_engine::contract::{ActionRequest, Receipt};
pub use sorcery_engine::session::Session;
use sorcery_engine::session::StepResult;

pub fn minion(extra: &Value) -> Value {
    let mut card = json!({"cardType":"minion", "attack":1, "defense":3, "manaCost":0,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}, "summonToAnySite":true});
    for (key, value) in extra.as_object().unwrap() {
        card[key] = value.clone();
    }
    card
}

pub fn others_here(op: &str) -> Value {
    json!({"op":op, "recipients":{"query":{"area":"source","excludeSource":true}}})
}

pub fn damage_others_here(amount: u8) -> Value {
    let mut effect = others_here("damage");
    effect["amount"] = json!(amount);
    effect
}

pub fn draw_spell() -> Value {
    json!({"op":"draw","zone":"spellbook","count":1})
}

/// `north` names the three opening spells; `cards` defines every nonstandard card.
pub fn manifest(seed: u32, north: &[&str; 3], cards: &Value) -> String {
    let mut all = json!({
        "avatar":{"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false},
        "site":{"cardType":"site","elements":["earth"]},
        "plain":minion(&json!({})),
    });
    for (id, card) in cards.as_object().unwrap() {
        all[id] = card.clone();
    }
    let mut value = json!({
        "schemaVersion":1, "engineVersion":"sorcery-core-v1", "firstSeat":"north", "seed":seed,
        "authority":{"mode":"synthetic","revisionId":"synthetic-turn-program-v1",
            "contentHash":identity_hash(&json!({"fixture":"turn-program"})).unwrap()},
        "cards":all,
        "decks":{
            "north":{"avatar":"avatar","atlas":vec!["site";12],
                "spellbook":[north[0],north[1],north[2],north[0],north[1],north[2]]},
            "south":{"avatar":"avatar","atlas":vec!["site";12],"spellbook":vec!["plain";12]}
        }
    });
    value["manifestId"] = json!(identity_hash(&value).unwrap());
    canonical_json(&value).unwrap()
}

pub fn state(session: &Session) -> Value {
    session.replay_value().unwrap()["state"].clone()
}

#[track_caller]
pub fn find(session: &Session, predicate: impl Fn(&Value) -> bool) -> (Value, ActionRequest) {
    let action = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| predicate(&action.descriptor))
        .expect("expected engine-issued action");
    (
        action.descriptor,
        ActionRequest {
            action_id: action.action_id.to_string(),
            seat: action.seat,
            state_version: action.state_version,
        },
    )
}

#[track_caller]
pub fn act(session: &mut Session, predicate: impl Fn(&Value) -> bool) -> (Value, Receipt) {
    let (descriptor, request) = find(session, predicate);
    let StepResult::Accepted(receipt) = session.step(request).unwrap() else {
        panic!("issued action rejected");
    };
    (descriptor, receipt)
}

pub fn end_turn(session: &mut Session) -> Receipt {
    act(session, |d| d["kind"] == "end-turn").1
}

/// Steps an action that must reach an unresolved rules question.
pub fn unsupported(session: &mut Session, predicate: impl Fn(&Value) -> bool, expected: &str) {
    let (_, request) = find(session, predicate);
    let error = session
        .step(request)
        .expect_err("unresolved timing must fail closed")
        .to_string();
    assert!(error.contains(expected), "{error}");
}

pub fn checkpoint(session: &mut Session) {
    let before = session.replay_value().unwrap();
    *session = resume_game_checkpoint(&create_game_checkpoint(session).unwrap()).unwrap();
    assert_eq!(before, session.replay_value().unwrap());
    assert!(session.verify_replay().unwrap());
}

pub fn unit(session: &Session, id: &Value) -> Option<Value> {
    state(session)["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["instanceId"] == *id)
        .cloned()
}

pub fn types(receipt: &Receipt) -> Vec<&str> {
    receipt
        .events
        .iter()
        .map(|event| event.event_type.as_str())
        .collect()
}

pub fn position(receipt: &Receipt, event_type: &str) -> usize {
    types(receipt)
        .iter()
        .position(|kind| *kind == event_type)
        .unwrap_or_else(|| panic!("missing {event_type} in {:?}", types(receipt)))
}

/// Starts north's first turn with the three named spells in hand and a site at C4.
pub fn opened(north: &[&str; 3], cards: &Value) -> Session {
    let mut wanted = north.to_vec();
    wanted.sort_unstable();
    let mut session = (1..=256)
        .find_map(|seed| {
            let session = Session::new(&manifest(seed, north, cards)).unwrap();
            let current = state(&session);
            let mut hand: Vec<_> = current["players"]["north"]["hand"]["spellbook"]
                .as_array()
                .unwrap()
                .iter()
                .map(|card| card["cardId"].as_str().unwrap().to_owned())
                .collect();
            hand.sort_unstable();
            (hand == wanted).then_some(session)
        })
        .expect("bounded seed with the named opening hand");
    for _ in 0..2 {
        act(&mut session, |d| {
            d["kind"] == "mulligan"
                && d["atlasOrder"] == json!([])
                && d["spellbookOrder"] == json!([])
        });
    }
    act(&mut session, |d| {
        d["kind"] == "play-site" && d["cell"] == "C4"
    });
    session
}

pub fn summon(session: &mut Session, card_id: &str) -> Value {
    act(session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == card_id && d["cell"] == "C4"
    })
    .0["cardInstanceId"]
        .clone()
}

pub fn order_first(session: &mut Session, id: &Value) -> Receipt {
    act(session, |d| {
        d["kind"] == "order-triggers" && d["sourceInstanceId"] == *id
    })
    .1
}

pub fn sources(receipt: &Receipt, event_type: &str) -> Vec<Value> {
    let mut ids: Vec<Value> = receipt
        .events
        .iter()
        .filter(|event| event.event_type == event_type)
        .map(|event| event.payload["sourceInstanceId"].clone())
        .collect();
    ids.dedup();
    ids
}

pub fn disable_others_here() -> Value {
    json!({"op":"disable","duration":"until-your-next-turn",
        "recipients":{"query":{"area":"source","excludeSource":true,"kind":"minion"}}})
}

pub fn make_token() -> Value {
    json!({"op":"summon-token","token":"token","count":1,"destination":"source"})
}
