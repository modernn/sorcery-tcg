//! Strikes written as card data: who strikes, who is struck, and what follows. Every fixture is
//! synthetic.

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

fn genesis(effects: &Value, extra: &Value) -> Value {
    with(
        minion(extra),
        &json!({"genesisProgram":{"effects":effects}}),
    )
}

fn manifest(cards: &Value, north: &[&str], south: &[&str]) -> String {
    let avatar = json!({"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false});
    let all = with(
        json!({"avatar":avatar,"site":{"cardType":"site","elements":["earth"]}}),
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
        "authority":{"mode":"synthetic","revisionId":"synthetic-strike-program-v1",
            "contentHash":identity_hash(&json!({"fixture":"strike-program"})).unwrap()},
        "cards":all,
        "decks":{
            "north":{"avatar":"avatar","atlas":vec!["site";12],"spellbook":north},
            "south":{"avatar":"avatar","atlas":vec!["site";12],"spellbook":south}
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

/// North holds C4 and C3, South C1 and C2, and the listed South minions stand where told.
/// It is North's third turn and the next site is still to be played.
fn board(cards: &Value, north: &[&str], foes: &[(&str, &str)]) -> (Session, Vec<String>) {
    let mut south: Vec<_> = foes.iter().map(|(card, _)| *card).collect();
    south.resize(3, "plain");
    let cards = with(json!({"plain":minion(&json!({}))}), cards);
    let mut session = Session::new(&manifest(&cards, north, &south)).unwrap();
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
    play_site(&mut session, "C2");
    let ids = foes
        .iter()
        .map(|(card, cell)| summon(&mut session, card, cell))
        .collect();
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    (session, ids)
}

fn pick(session: &mut Session, target: &str) -> Receipt {
    checkpoint(session);
    act(session, |d| {
        d["kind"] == "choose-ability" && d["target"]["instanceId"] == target
    })
}

/// The units offered by the open choice, `None` for declining.
fn offered(session: &Session) -> Vec<Option<String>> {
    session
        .legal_actions()
        .unwrap()
        .into_iter()
        .map(|action| {
            assert_eq!(action.descriptor["kind"], "choose-ability");
            action.descriptor["target"]["instanceId"]
                .as_str()
                .map(str::to_owned)
        })
        .collect()
}

fn position(receipt: &Receipt, kind: &str) -> usize {
    types(receipt)
        .iter()
        .position(|found| *found == kind)
        .unwrap_or_else(|| panic!("no {kind} in {:?}", types(receipt)))
}

fn types(receipt: &Receipt) -> Vec<&str> {
    receipt
        .events
        .iter()
        .map(|event| event.event_type.as_str())
        .collect()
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

fn avatar_id(session: &Session, seat: &str) -> String {
    state(session)["players"][seat]["avatar"]["card"]["instanceId"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn strike(striker: &str, recipients: &Value) -> Value {
    json!({"op":"strike","striker":striker,"recipients":recipients})
}

fn others_nearby() -> Value {
    json!({"query":{"area":"source","relation":"nearby","excludeSource":true}})
}

fn draw_site() -> Value {
    json!({"op":"draw","zone":"atlas","count":1})
}

/// Strikes the declared unit, or itself when none was declared.
fn brawler(extra: &Value) -> Value {
    with(
        minion(extra),
        &json!({"atEndOfControllerTurnProgram":{
        "selection":{"kind":"unit","relation":"adjacent"},
        "optionalSelection":true,
        "effects":[
            {"op":"if","condition":{"target-declared":true},"then":1},
            strike("source", &json!("target")),
            {"op":"if","condition":{"target-declared":false},"then":1},
            strike("source", &json!("source")),
        ]}}),
    )
}

/// Every strike allocation as (struck, amount), sorted by unit.
fn struck(receipt: &Receipt) -> Vec<(String, u64)> {
    let mut hits: Vec<_> = receipt
        .events
        .iter()
        .filter(|event| event.event_type == "strike-damage-allocated")
        .map(|event| {
            (
                event.payload["targetInstanceId"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
                event.payload["amount"].as_u64().unwrap(),
            )
        })
        .collect();
    hits.sort();
    hits
}

fn sorted(mut hits: Vec<(String, u64)>) -> Vec<(String, u64)> {
    hits.sort();
    hits
}

fn decline(session: &mut Session) -> Receipt {
    checkpoint(session);
    act(session, |d| {
        d["kind"] == "choose-ability" && d["target"].is_null()
    })
}

#[test]
fn a_brawler_strikes_the_declared_unit_or_itself_when_none_was_declared() {
    let cards = json!({"kobold":brawler(&json!({"attack":2,"defense":2}))});
    for declared in [true, false] {
        let (mut session, foes) = board(&cards, &["kobold"; 3], &[("plain", "C2")]);
        let kobold = summon(&mut session, "kobold", "C3");
        end_turn(&mut session);
        assert!(offered(&session).contains(&None));
        assert!(offered(&session).contains(&Some(foes[0].clone())));
        let receipt = if declared {
            pick(&mut session, &foes[0])
        } else {
            decline(&mut session)
        };
        let (hit, spared) = if declared {
            (&foes[0], &kobold)
        } else {
            (&kobold, &foes[0])
        };
        assert_eq!(struck(&receipt), [(hit.clone(), 2)]);
        assert_eq!(unit(&session, spared)["damage"], 0);
        // Two damage kills the brawler itself and only wounds the other.
        assert_eq!(unit(&session, &kobold).is_null(), !declared);
        assert_eq!(state(&session)["activeSeat"], "south");
        checkpoint(&mut session);
    }
}

#[test]
fn a_warded_enemy_target_is_not_struck_and_the_brawler_does_not_turn_on_itself() {
    let cards = json!({"kobold":brawler(&json!({"attack":2,"defense":2})),
        "saint":minion(&json!({"ward":true}))});
    let (mut session, foes) = board(&cards, &["kobold"; 3], &[("saint", "C2")]);
    let kobold = summon(&mut session, "kobold", "C3");
    end_turn(&mut session);
    let receipt = pick(&mut session, &foes[0]);
    position(&receipt, "ward-broken");
    assert_eq!(struck(&receipt), []);
    for id in [&foes[0], &kobold] {
        assert_eq!(unit(&session, id)["damage"], 0);
    }
}

#[test]
fn one_strike_hits_every_recipient_for_its_full_power_and_the_program_goes_on_after_the_deaths() {
    let martyr = minion(&json!({"defense":1,"deathriteProgram":{"effects":[draw_site()]}}));
    let cards = json!({
        "kraken":genesis(&json!([strike("source", &others_nearby()),
            {"op":"draw","zone":"spellbook","count":1}]), &json!({"attack":3,"stealth":true})),
        "martyr":martyr,
    });
    let (mut session, foes) = board(
        &cards,
        &["kraken", "plain", "plain", "plain"],
        &[("martyr", "C2"), ("plain", "C3")],
    );
    let ally = summon(&mut session, "plain", "C3");
    let caster = avatar_id(&session, "north");
    let receipt = act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == "kraken" && d["cell"] == "C3"
    });
    assert_eq!(
        struck(&receipt),
        sorted(vec![
            (foes[0].clone(), 3),
            (foes[1].clone(), 3),
            (ally, 3),
            (caster, 3)
        ])
    );
    // Stealth ends before the Deathrite, and the rest of the program follows the deaths.
    assert!(position(&receipt, "stealth-lost") < position(&receipt, "site-drawn"));
    assert!(position(&receipt, "minion-died") < position(&receipt, "spell-drawn"));
    assert_eq!(
        types(&receipt)
            .iter()
            .filter(|kind| **kind == "spell-drawn")
            .count(),
        1
    );
    checkpoint(&mut session);
}

#[test]
fn a_strike_without_recipients_keeps_stealth() {
    let cards = json!({"shy":genesis(&json!([
        strike("source", &json!({"query":{"area":"source","kind":"minion","excludeSource":true}})),
        draw_site()]), &json!({"stealth":true}))});
    let (mut session, _) = board(&cards, &["shy"; 3], &[]);
    let receipt = act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == "shy" && d["cell"] == "C3"
    });
    assert_eq!(struck(&receipt), []);
    assert!(!types(&receipt).contains(&"stealth-lost"));
    position(&receipt, "site-drawn");
}

#[test]
fn a_magic_makes_its_target_strike_even_a_unit_of_the_same_side() {
    let cards = json!({"provoke":with(magic(&json!([])), &json!({"effectProgram":{
        "selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
        "effects":[strike("target", &json!("target")), draw_site()]}}))});
    let (mut session, foes) = board(&cards, &["provoke"; 3], &[("plain", "C2")]);
    let receipt = act(&mut session, |d| {
        d["kind"] == "cast-magic" && d["target"]["instanceId"] == *foes[0]
    });
    assert_eq!(struck(&receipt), [(foes[0].clone(), 1)]);
    assert!(position(&receipt, "damage-dealt") < position(&receipt, "site-drawn"));
}

#[test]
fn malformed_or_misplaced_strikes_are_rejected_at_load() {
    let load =
        |card: Value| Session::new(&manifest(&json!({"card":card}), &["card"; 3], &["card"; 3]));
    let here = json!({"query":{"area":"source","kind":"minion"}});
    assert!(load(genesis(&json!([strike("source", &here)]), &json!({}))).is_ok());
    for effects in [
        json!([strike("target", &here)]),
        json!([strike("chosen", &here)]),
        json!([strike("bearer", &here)]),
        json!([strike("source", &json!("bearer"))]),
        json!([strike("source", &json!("target"))]),
        json!([{"op":"strike","striker":{"source":null},"recipients":here}]),
        json!([{"op":"strike","striker":"source"}]),
        json!([{"op":"strike","striker":"source","recipients":here,"amount":1}]),
        json!([{"op":"damage","amount":1,"recipients":"source"}]),
        // The strike may kill the source, and then nobody knows where "here" is.
        json!([strike("source", &here), strike("source", &here)]),
        // Nothing optional was selected, so there is nothing to ask about.
        json!([{"op":"if","condition":{"target-declared":true},"then":1}, strike("source", &here)]),
    ] {
        assert!(load(genesis(&effects, &json!({}))).is_err(), "{effects}");
    }
    assert!(load(magic(&json!([strike("source", &here)]))).is_err());
    // A dying minion may strike, and do nothing else.
    let deathrite = |effects: Value| {
        load(with(
            minion(&json!({})),
            &json!({"deathriteProgram":{"effects":effects}}),
        ))
    };
    assert!(deathrite(json!([strike("source", &here)])).is_ok());
    assert!(deathrite(json!([strike("source", &here), draw_site()])).is_err());
    // A program that goes on without a target may only use it where one was declared.
    let mut loose = brawler(&json!({}));
    let program = &mut loose["atEndOfControllerTurnProgram"]["effects"];
    program[2]["condition"]["target-declared"] = json!(true);
    assert!(load(loose.clone()).is_ok());
    loose["atEndOfControllerTurnProgram"]["effects"][0]["condition"]["target-declared"] =
        json!(false);
    assert!(load(loose).is_err());
}

/// A minion that enters with a one-use strike bonus and a doubler, whose order is a choice.
fn armed_cards(effects: &Value, stats: &Value) -> Value {
    let thresholds = json!({"air":0,"earth":0,"fire":0,"water":0});
    let mut armed = stats.clone();
    armed["entersCarrying"] = json!(["bonus", "double"]);
    json!({
        "armed":genesis(effects, &armed),
        "martyr":minion(&json!({"defense":1,"deathriteProgram":{"effects":[draw_site()]}})),
        "bonus":{"cardType":"artifact","token":true,"manaCost":null,"thresholds":thresholds,
            "bearerUnitStrike":{"damageBonus":1,"destroyAfterStrike":true}},
        "double":{"cardType":"artifact","token":true,"manaCost":null,"thresholds":thresholds,
            "nearbyStrikesAgainstUnitsDealDoubleDamage":true},
    })
}

/// Answers every pause from a fresh checkpoint and returns the events of the whole effect.
fn play_out(session: &mut Session, first: Receipt) -> (Vec<(String, Value)>, Vec<String>) {
    let mut events = Vec::new();
    let mut phases = Vec::new();
    let mut receipt = first;
    loop {
        events.extend(
            receipt
                .events
                .iter()
                .map(|event| (event.event_type.to_string(), event.payload.clone())),
        );
        let phase = state(session)["phase"].as_str().unwrap().to_owned();
        if phase == "main" {
            return (events, phases);
        }
        phases.push(phase);
        checkpoint(session);
        receipt = act(session, |_| true);
    }
}

#[test]
fn a_strike_pausing_for_the_damage_order_and_two_deathrites_resumes_exactly_once() {
    let effects = json!([
        strike(
            "source",
            &json!({"query":{"area":"source","kind":"minion","excludeSource":true}})
        ),
        {"op":"draw","zone":"spellbook","count":1}
    ]);
    let cards = armed_cards(&effects, &json!({"attack":2,"stealth":true}));
    let (mut session, foes) = board(&cards, &["armed"; 5], &[("martyr", "C3"), ("martyr", "C3")]);
    let first = act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == "armed" && d["cell"] == "C3"
    });
    let (events, phases) = play_out(&mut session, first);
    assert!(phases.contains(&"damage-order".to_owned()), "{phases:?}");
    assert!(
        phases.len() > 1,
        "the Deathrites are ordered too: {phases:?}"
    );
    let count = |kind: &str| events.iter().filter(|(name, _)| name == kind).count();
    let at = |kind: &str| events.iter().position(|(name, _)| name == kind).unwrap();
    // (2 + 1) x 2 or 2 x 2 + 1, by the order chosen, and the bonus counts for both strikes.
    let amounts: Vec<_> = events
        .iter()
        .filter(|(name, _)| name == "strike-damage-allocated")
        .map(|(_, payload)| payload["amount"].as_u64().unwrap())
        .collect();
    assert_eq!(amounts.len(), 2);
    assert!(
        amounts.iter().all(|amount| [5, 6].contains(amount)),
        "{amounts:?}"
    );
    assert_eq!(count("stealth-lost"), 1);
    assert_eq!(count("minion-died"), 2);
    assert_eq!(count("site-drawn"), 2);
    assert_eq!(count("spell-drawn"), 1);
    assert!(at("minion-died") < at("spell-drawn"));
    let realm = state(&session)["realm"].to_string();
    assert!(!realm.contains("\"bonus\""), "the bonus is used up once");
    assert!(realm.contains("\"double\""));
    for foe in &foes {
        assert!(unit(&session, foe).is_null());
    }
}

#[test]
fn a_strike_without_recipients_keeps_the_one_use_bonus() {
    let effects = json!([strike(
        "source",
        &json!({"query":{"area":"source","kind":"minion","excludeSource":true}})
    )]);
    let cards = armed_cards(&effects, &json!({"attack":2}));
    let (mut session, _) = board(&cards, &["armed"; 3], &[]);
    act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == "armed" && d["cell"] == "C3"
    });
    assert_eq!(state(&session)["phase"], "main");
    assert!(state(&session)["realm"].to_string().contains("\"bonus\""));
}

#[test]
fn a_striker_that_kills_itself_still_finishes_its_program() {
    let effects = json!([strike("source", &json!("source")), draw_site()]);
    let cards = json!({"zealot":genesis(&effects, &json!({"attack":2,"defense":1}))});
    let (mut session, _) = board(&cards, &["zealot"; 3], &[]);
    let receipt = act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == "zealot" && d["cell"] == "C3"
    });
    assert!(position(&receipt, "minion-died") < position(&receipt, "site-drawn"));
    checkpoint(&mut session);
}

#[test]
fn a_program_that_asks_still_runs_when_nothing_can_be_declared() {
    let mut kobold = brawler(&json!({"attack":2,"defense":2}));
    kobold["atEndOfControllerTurnProgram"]["selection"]["unitKind"] = json!("avatar");
    let cards = json!({"kobold":kobold});
    // Both Avatars stand further away.
    let (mut session, _) = board(&cards, &["kobold"; 3], &[]);
    let kobold = summon(&mut session, "kobold", "C1");
    end_turn(&mut session);
    assert!(offered(&session).contains(&None));
    let receipt = decline(&mut session);
    assert_eq!(struck(&receipt), [(kobold, 2)]);
}
