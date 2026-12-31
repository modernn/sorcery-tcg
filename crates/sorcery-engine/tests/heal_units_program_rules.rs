//! Healing a group of units, written as card data. Every fixture is synthetic.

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

fn magic(effects: &Value) -> Value {
    json!({"cardType":"magic","manaCost":0,"effectProgram":{"effects":effects},
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}})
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
        "authority":{"mode":"synthetic","revisionId":"synthetic-heal-units-program-v1",
            "contentHash":identity_hash(&json!({"fixture":"heal-units-program"})).unwrap()},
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

fn heal_units(recipients: &Value, amount: &Value) -> Value {
    json!({"op":"heal-units","recipients":recipients,"amount":amount})
}

fn all(controller: &str) -> Value {
    json!({"query":{"area":{"realm":{}},"controller":controller}})
}

fn font() -> Value {
    magic(&json!([heal_units(
        &all("allied"),
        &json!({"bodyOfWater":"recipient"})
    )]))
}

fn storm(amount: u8) -> Value {
    magic(&json!([{"op":"damage","amount":amount,"recipients":{"query":{"area":{"realm":{}}}}}]))
}

/// North holds the water sites C4 and C3, South the land site C1; it is South's second turn.
fn board(cards: &Value, north: &[&str]) -> Session {
    board_with_south(cards, north, &["plain"; 3])
}

fn board_with_south(cards: &Value, north: &[&str], south: &[&str]) -> Session {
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

fn cast(session: &mut Session, card: &str) -> Receipt {
    let receipt = act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card
    });
    checkpoint(session);
    receipt
}

fn life(session: &Session, seat: &str) -> u64 {
    state(session)["players"][seat]["avatar"]["life"]
        .as_u64()
        .unwrap()
}

fn damage(session: &Session, id: &str) -> u64 {
    unit(session, id)["damage"].as_u64().unwrap()
}

/// South has a minion at C3, then North takes over with its own turn's draw made.
fn enemy_at_c3(session: &mut Session, card: &str) -> String {
    let enemy = summon(session, card, "C3");
    end_turn(session);
    act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
    enemy
}

#[test]
fn each_ally_heals_by_the_body_of_water_it_is_in_and_nobody_else_heals() {
    let cards = json!({"storm":storm(3),"font":font()});
    let mut session = board(&cards, &["storm", "font", "plain", "plain"]);
    let enemy = enemy_at_c3(&mut session, "plain");
    let wet = summon(&mut session, "plain", "C3");
    // The fourth spell is only drawn later, so the ally on land comes in a turn of its own.
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "spellbook"
    });
    let dry = summon(&mut session, "plain", "C1");
    cast(&mut session, "storm");
    let receipt = cast(&mut session, "font");
    // C4 and C3 are one body of two water sites. C1 is land.
    assert_eq!(damage(&session, &wet), 1);
    assert_eq!(damage(&session, &dry), 3);
    assert_eq!(damage(&session, &enemy), 3);
    assert_eq!(life(&session, "north"), 19);
    assert_eq!(life(&session, "south"), 17);
    let healed: Vec<_> = receipt
        .events
        .iter()
        .filter(|event| event.event_type.ends_with("-healed"))
        .map(|event| event.event_type.to_string())
        .collect();
    assert_eq!(healed.len(), 2, "{healed:?}");
}

#[test]
fn an_avatar_at_deaths_door_stays_there() {
    let cards = json!({"storm":storm(20),"font":font()});
    let mut session = board(&cards, &["storm", "font", "plain"]);
    end_turn_back(&mut session);
    cast(&mut session, "storm");
    assert_eq!(life(&session, "north"), 0);
    cast(&mut session, "font");
    assert_eq!(life(&session, "north"), 0);
}

fn end_turn_back(session: &mut Session) {
    end_turn(session);
    act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
}

#[test]
fn a_fixed_heal_stops_at_undamaged_and_leaves_ward_alone() {
    let mend = magic(&json!([
        {"op":"damage","amount":2,"recipients":{"query":{"area":{"realm":{}},"kind":"minion","controller":"allied"}}},
        heal_units(&json!({"query":{"area":{"realm":{}}}}), &json!(5)),
    ]));
    let cards = json!({"mend":mend,"saint":minion(&json!({"ward":true}))});
    let mut session = board_with_south(&cards, &["mend", "plain", "plain"], &["saint"; 3]);
    let saint = enemy_at_c3(&mut session, "saint");
    let ally = summon(&mut session, "plain", "C3");
    let receipt = cast(&mut session, "mend");
    assert_eq!(damage(&session, &ally), 0);
    assert_eq!(life(&session, "north"), 20);
    // The opponent's untargeted heal reaches the unhurt Warded minion and changes nothing.
    assert!(
        receipt
            .events
            .iter()
            .all(|event| event.event_type != "ward-broken")
    );
    assert_eq!(unit(&session, &saint)["warded"], true);
    let healed = receipt
        .events
        .iter()
        .find(|event| event.event_type == "minion-healed")
        .unwrap();
    assert_eq!(healed.payload["amount"], 2);
    assert_eq!(healed.payload["attemptedAmount"], 5);
}

#[test]
fn malformed_heals_are_rejected_at_load() {
    let load = |effects: Value| {
        Session::new(&manifest(
            &json!({"card":magic(&effects)}),
            &["card"; 3],
            &["card"; 3],
        ))
    };
    assert!(load(json!([heal_units(&all("allied"), &json!(1))])).is_ok());
    for effects in [
        json!([heal_units(&all("allied"), &json!(0))]),
        json!([heal_units(&all("allied"), &json!({"bodyOfWater":"source"}))]),
        json!([heal_units(
            &all("allied"),
            &json!({"bodyOfWater":{"recipient":null}})
        )]),
        json!([heal_units(
            &all("allied"),
            &json!({"bodyOfWater":"recipient","plus":1})
        )]),
        json!([heal_units(&json!("chosen"), &json!(1))]),
        json!([heal_units(&json!("bearer"), &json!(1))]),
        json!([heal_units(&json!("source"), &json!(1))]),
        json!([{"op":"heal-units","amount":1}]),
        json!([{"op":"heal-units","amount":1,"recipients":all("allied"),"who":"controller"}]),
    ] {
        assert!(load(effects.clone()).is_err(), "{effects}");
    }
    let deathrite = with(
        minion(&json!({})),
        &json!({"deathriteProgram":{"effects":[heal_units(&all("allied"), &json!(1))]}}),
    );
    assert!(
        Session::new(&manifest(
            &json!({"card":deathrite}),
            &["card"; 3],
            &["card"; 3]
        ))
        .is_err()
    );
    let mut targeted = magic(&json!([heal_units(&json!("target"), &json!(1))]));
    targeted["effectProgram"]["selection"] = json!({"kind":"unit","relation":"nearby"});
    assert!(
        Session::new(&manifest(
            &json!({"card":targeted}),
            &["card"; 3],
            &["card"; 3]
        ))
        .is_err()
    );
}
