//! Synthetic games in which a scenario names every card and square it needs.
#![allow(dead_code)] // Each test binary uses a subset.

use serde_json::{Value, json};
use sorcery_engine::canonical::{canonical_json, identity_hash};
use sorcery_engine::checkpoint::{create_game_checkpoint, resume_game_checkpoint};
use sorcery_engine::contract::ActionRequest;
use sorcery_engine::session::{Session, StepResult};

pub type Events = Vec<(String, Value)>;

pub fn with(mut base: Value, extra: &Value) -> Value {
    base.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    base
}

pub fn minion(extra: &Value) -> Value {
    with(
        spell(
            "minion",
            &json!({"attack":1,"defense":3,"summonToAnySite":true}),
        ),
        extra,
    )
}

pub fn spell(kind: &str, extra: &Value) -> Value {
    with(
        json!({"cardType":kind,"manaCost":0,
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0}}),
        extra,
    )
}

pub fn avatar(extra: &Value) -> Value {
    with(
        json!({"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false}),
        extra,
    )
}

/// Both players use the same avatar definition; `plain` minions fill the spellbooks.
pub fn manifest(seed: u32, cards: &Value, atlas: &[&str], spells: &[&str]) -> String {
    manifest_with_collection(seed, cards, atlas, spells, &[])
}

/// The same with a collection for both players.
pub fn manifest_with_collection(
    seed: u32,
    cards: &Value,
    atlas: &[&str],
    spells: &[&str],
    collection: &[&str],
) -> String {
    let all = with(
        json!({"avatar":avatar(&json!({})), "plain":minion(&json!({})),
            "land":{"cardType":"site","elements":["earth"]}}),
        cards,
    );
    let mut deck = json!({"avatar":"avatar","atlas":atlas,"spellbook":spells});
    if !collection.is_empty() {
        deck["collection"] = json!(collection);
    }
    let mut value = json!({
        "schemaVersion":1,"engineVersion":"sorcery-core-v1","firstSeat":"north","seed":seed,
        "authority":{"mode":"synthetic","revisionId":"synthetic-site-scenarios-v1",
            "contentHash":identity_hash(&json!({"fixture":"site-scenarios"})).unwrap()},
        "cards":all,
        "decks":{"north":deck,"south":deck}});
    value["manifestId"] = json!(identity_hash(&value).unwrap());
    canonical_json(&value).unwrap()
}

/// Runs `play` on the first seed whose shuffles allow every step of it.
pub fn scenario(
    cards: &Value,
    atlas: &[&str],
    spells: &[&str],
    play: impl Fn(&mut Session) -> Option<()>,
) {
    scenario_with_collection(cards, atlas, spells, &[], play);
}

/// The same with a collection for both players.
pub fn scenario_with_collection(
    cards: &Value,
    atlas: &[&str],
    spells: &[&str],
    collection: &[&str],
    play: impl Fn(&mut Session) -> Option<()>,
) {
    (1..1500)
        .find_map(|seed| {
            let mut session = Session::new(&manifest_with_collection(
                seed, cards, atlas, spells, collection,
            ))
            .unwrap();
            for _ in 0..2 {
                act(&mut session, |d| {
                    d["kind"] == "mulligan"
                        && d["atlasOrder"] == json!([])
                        && d["spellbookOrder"] == json!([])
                })?;
            }
            play(&mut session)
        })
        .expect("a seed that deals the scenario");
}

pub fn state(session: &Session) -> Value {
    session.replay_value().unwrap()["state"].clone()
}

pub fn act(session: &mut Session, predicate: impl Fn(&Value) -> bool) -> Option<(Value, Events)> {
    let action = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| predicate(&action.descriptor))?;
    let StepResult::Accepted(receipt) = session
        .step(ActionRequest {
            action_id: action.action_id.to_string(),
            seat: action.seat,
            state_version: action.state_version,
        })
        .unwrap()
    else {
        panic!("issued action rejected");
    };
    let events = receipt
        .events
        .iter()
        .map(|event| (event.event_type.clone(), event.payload.clone()))
        .collect();
    Some((action.descriptor, events))
}

pub fn play_site(session: &mut Session, card: &str, cell: &str) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "play-site" && d["cardId"] == card && d["cell"] == cell
    })
    .map(|(_, events)| events)
}

/// Summons to the surface when `region` is absent.
pub fn summon(
    session: &mut Session,
    card: &str,
    cell: &str,
    region: Option<&str>,
) -> Option<Value> {
    act(session, |d| {
        d["kind"] == "summon-minion"
            && d["cardId"] == card
            && d["cell"] == cell
            && d["region"].as_str() == region
    })
    .map(|(descriptor, _)| descriptor["cardInstanceId"].clone())
}

/// Ends the turn and draws from `zone` for the next player.
pub fn pass(session: &mut Session, zone: &str) -> Option<Events> {
    let (_, events) = act(session, |d| d["kind"] == "end-turn")?;
    act(session, |d| d["kind"] == "draw" && d["zone"] == zone)?;
    Some(events)
}

/// The squares offered by the pending location choice, which must be the only decision.
pub fn offered(session: &Session) -> Vec<String> {
    let mut cells: Vec<_> = session
        .legal_actions()
        .unwrap()
        .iter()
        .map(|action| {
            assert_eq!(action.descriptor["kind"], "choose-ability-location");
            assert_eq!(action.descriptor["location"]["region"], "surface");
            action.descriptor["location"]["cell"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    cells.sort();
    cells
}

pub fn choose(session: &mut Session, cell: &str) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "choose-ability-location" && d["location"]["cell"] == cell
    })
    .map(|(_, events)| events)
}

pub fn unit(session: &Session, id: &Value) -> Option<Value> {
    state(session)["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["instanceId"] == *id)
        .cloned()
}

pub fn event<'a>(events: &'a Events, kind: &str) -> Option<&'a Value> {
    events
        .iter()
        .find(|(event, _)| event == kind)
        .map(|(_, payload)| payload)
}

pub fn checkpoint(session: &mut Session) {
    let before = session.replay_value().unwrap();
    *session = resume_game_checkpoint(&create_game_checkpoint(session).unwrap()).unwrap();
    assert_eq!(before, session.replay_value().unwrap());
    assert!(session.verify_replay().unwrap());
}
