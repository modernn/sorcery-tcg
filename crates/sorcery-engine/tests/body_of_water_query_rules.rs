//! Unit queries over the body of water the source is in. Every fixture is synthetic.

use serde_json::{Value, json};
use sorcery_engine::canonical::{canonical_json, identity_hash};
use sorcery_engine::checkpoint::{create_game_checkpoint, resume_game_checkpoint};
use sorcery_engine::contract::{ActionRequest, Receipt};
use sorcery_engine::session::{Session, StepResult};

fn with(mut base: Value, extra: &Value) -> Value {
    base.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    base
}

fn minion(extra: &Value) -> Value {
    with(
        json!({"cardType":"minion","attack":1,"defense":5,"manaCost":0,"summonToAnySite":true,
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0}}),
        extra,
    )
}

fn manifest(cards: &Value, north: &[&str], south: &[&str]) -> String {
    let avatar = json!({"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false});
    let all = with(
        json!({"avatar":avatar,"water":{"cardType":"site","elements":["water"]},"land":{"cardType":"site","elements":["earth"]}}),
        &cards
            .as_object()
            .unwrap()
            .iter()
            .filter(|(id, card)| {
                card["token"] == true
                    || north.contains(&id.as_str())
                    || south.contains(&id.as_str())
            })
            .map(|(id, card)| (id.clone(), card.clone()))
            .collect(),
    );
    let mut value = json!({
        "schemaVersion":1,"engineVersion":"sorcery-core-v1","firstSeat":"north","seed":7,
        "authority":{"mode":"synthetic","revisionId":"synthetic-body-of-water-query-v1",
            "contentHash":identity_hash(&json!({"fixture":"body-of-water-query"})).unwrap()},
        "cards":all,
        "decks":{
            "north":{"avatar":"avatar","atlas":vec!["water";12],"spellbook":north},
            "south":{"avatar":"avatar","atlas":vec!["land";12],"spellbook":south}
        }
    });
    value["manifestId"] = json!(identity_hash(&value).unwrap());
    canonical_json(&value).unwrap()
}

fn act(session: &mut Session, predicate: impl Fn(&Value) -> bool) -> Receipt {
    let action = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| predicate(&action.descriptor))
        .expect("expected engine-issued action");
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
    receipt
}

/// Saves and restores, so that every later step also proves the restored pause.
fn checkpoint(session: &mut Session) {
    let before = session.replay_value().unwrap();
    let actions = session.legal_actions().unwrap();
    *session = resume_game_checkpoint(&create_game_checkpoint(session).unwrap()).unwrap();
    assert_eq!(before, session.replay_value().unwrap());
    assert_eq!(actions, session.legal_actions().unwrap());
    assert!(session.verify_replay().unwrap());
}

fn state(session: &Session) -> Value {
    session.replay_value().unwrap()["state"].clone()
}

fn play_site(session: &mut Session, cell: &str) {
    if state(session)["phase"] == "draw" {
        act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
    }
    act(session, |d| d["kind"] == "play-site" && d["cell"] == cell);
}

fn end_turn(session: &mut Session) -> Receipt {
    act(session, |d| d["kind"] == "end-turn")
}

fn summon(session: &mut Session, card: &str, cell: &str) -> String {
    let receipt = act(session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == card && d["cell"] == cell
    });
    receipt
        .events
        .iter()
        .find(|event| event.event_type == "minion-summoned")
        .expect("summoned")
        .payload["instanceId"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn unit(session: &Session, id: &str) -> Value {
    state(session)["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["instanceId"] == id)
        .cloned()
        .unwrap_or(Value::Null)
}

/// Damages every other minion in the body of water it enters.
fn whirlpool(query: &Value) -> Value {
    let query = with(
        json!({"area":"source-body-of-water","kind":"minion","excludeSource":true}),
        query,
    );
    with(
        minion(&json!({"genesisProgram":{"effects":[
            {"op":"damage","amount":1,"recipients":{"query":query}}]}})),
        &json!({}),
    )
}

/// North holds the water sites C4 and C3, South the land site C1; it is South's second turn.
fn board(cards: &Value, north: &[&str], south: &[&str]) -> Session {
    let cards = with(json!({"plain":minion(&json!({}))}), cards);
    let mut session = Session::new(&manifest(&cards, north, south)).unwrap();
    for _ in 0..2 {
        act(&mut session, |d| {
            d["kind"] == "mulligan"
                && d["atlasOrder"] == json!([])
                && d["spellbookOrder"] == json!([])
        });
    }
    for cell in ["C4", "C1", "C3"] {
        play_site(&mut session, cell);
        end_turn(&mut session);
    }
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    session
}

fn next_north_turn(session: &mut Session) {
    end_turn(session);
    act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
}

fn damage(session: &Session, id: &str) -> u64 {
    unit(session, id)["damage"].as_u64().unwrap()
}

#[test]
fn the_query_reaches_every_region_of_the_whole_body_and_nothing_near_it() {
    let cards =
        json!({"whirlpool":whirlpool(&json!({})),"diver":minion(&json!({"submerge":true}))});
    for (cell, in_water) in [("C4", true), ("C1", false)] {
        let mut session = board(
            &cards,
            &["whirlpool", "plain", "plain"],
            &["plain", "diver", "plain"],
        );
        let floating = summon(&mut session, "plain", "C3");
        let diving = act(&mut session, |d| {
            d["kind"] == "summon-minion"
                && d["cardId"] == "diver"
                && d["cell"] == "C3"
                && d["region"] == "underwater"
        });
        let diving = diving
            .events
            .iter()
            .find(|event| event.event_type == "minion-summoned")
            .unwrap()
            .payload["instanceId"]
            .as_str()
            .unwrap()
            .to_owned();
        next_north_turn(&mut session);
        let ashore = summon(&mut session, "plain", "C1");
        let source = summon(&mut session, "whirlpool", cell);
        assert_eq!(damage(&session, &floating), u64::from(in_water));
        assert_eq!(damage(&session, &diving), u64::from(in_water));
        assert_eq!(damage(&session, &ashore), 0);
        assert_eq!(damage(&session, &source), 0);
        // Avatars are not minions, though North's stands in the water.
        assert_eq!(state(&session)["players"]["north"]["avatar"]["life"], 20);
        checkpoint(&mut session);
    }
}

#[test]
fn a_body_of_water_query_takes_no_relation() {
    let load =
        |card: Value| Session::new(&manifest(&json!({"card":card}), &["card"; 3], &["card"; 3]));
    assert!(load(whirlpool(&json!({}))).is_ok());
    assert!(load(whirlpool(&json!({"controller":"enemy"}))).is_ok());
    assert!(load(whirlpool(&json!({"relation":"nearby"}))).is_err());
    // A continuous effect cannot ask it.
    assert!(
        load(minion(
            &json!({"staticProgram":{"effects":[{"op":"mod-power","amount":1,
            "recipients":{"query":{"area":"source-body-of-water","kind":"minion"}}}]}})
        ))
        .is_err()
    );
}

#[test]
fn healing_and_strikes_cannot_name_a_site_that_was_never_chosen() {
    let there = json!({"query":{"area":"chosen-site","kind":"minion"}});
    for effect in [
        json!({"op":"heal-units","amount":1,"recipients":there}),
        json!({"op":"strike","striker":"source","recipients":there}),
    ] {
        let card = minion(&json!({"genesisProgram":{"effects":[effect]}}));
        assert!(
            Session::new(&manifest(&json!({"card":card}), &["card"; 3], &["card"; 3])).is_err()
        );
    }
}
