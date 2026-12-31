//! "Cannot strike back" as card data: a defending source leaves the strike windows, while its
//! attacker strikes as usual. Every definition is synthetic.

#[path = "common/turn_programs.rs"]
mod common;

use common::{act, checkpoint, end_turn, minion, opened, summon, types, unit};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

fn program() -> Value {
    json!({"effects":[{"op":"cannot","act":"strike-back","recipients":"self"}]})
}

/// Five power, so any strike it makes kills the three-power attacker.
fn meek(extra: &Value) -> Value {
    let mut card = minion(&json!({"attack":5,"defense":5,"staticProgram":program()}));
    for (key, value) in extra.as_object().unwrap() {
        card[key] = value.clone();
    }
    card
}

fn draw(session: &mut Session, zone: &str) {
    act(session, |d| d["kind"] == "draw" && d["zone"] == zone);
}

fn magic(field: &str) -> Value {
    let mut card = json!({"cardType":"magic","manaCost":0,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}});
    card[field] = json!(true);
    card
}

/// South has a ready minion beside every minion north summoned at C4, on south's turn.
fn enemy_beside(session: &mut Session) -> Value {
    end_turn(session);
    draw(session, "spellbook");
    act(session, |d| d["kind"] == "play-site" && d["cell"] == "C1");
    let enemy = summon(session, "plain");
    end_turn(session);
    draw(session, "spellbook");
    enemy
}

fn stay_and_attack(session: &mut Session, attacker: &Value, target: &Value) {
    act(session, |d| {
        d["kind"] == "move-and-attack"
            && d["unitInstanceId"] == *attacker
            && d["to"]["cell"] == "C4"
    });
    act(session, |d| {
        d["kind"] == "declare-attack" && d["target"]["instanceId"] == *target
    });
    checkpoint(session);
}

fn close_defend(session: &mut Session, original: bool) {
    let (_, receipt) = act(session, |d| {
        d["kind"] == "close-defend" && d["originalTargetParticipates"] == original
    });
    assert!(types(&receipt).contains(&"fight-started"));
}

fn damage(session: &Session, id: &Value) -> Option<u64> {
    unit(session, id).map(|unit| unit["damage"].as_u64().unwrap())
}

fn attacked(card: &Value, mut before: impl FnMut(&mut Session)) -> (Session, Value, Value) {
    let mut session = opened(
        &["meek", "other", "quiet"],
        &json!({"meek":card,"other":minion(&json!({})),
            "quiet":{"cardType":"aura","silenceMinionsAtAffectedSites":true,"manaCost":0,
                "thresholds":{"air":0,"earth":0,"fire":0,"water":0}}}),
    );
    let target = summon(&mut session, "meek");
    before(&mut session);
    let enemy = enemy_beside(&mut session);
    end_turn(&mut session);
    draw(&mut session, "spellbook");
    stay_and_attack(&mut session, &enemy, &target);
    (session, target, enemy)
}

#[test]
fn an_attacked_source_takes_the_strike_and_makes_none() {
    for extra in [json!({}), json!({"strikesFirstWhileDefending":true})] {
        let (mut session, target, enemy) = attacked(&meek(&extra), |_| {});
        close_defend(&mut session, true);
        assert_eq!(damage(&session, &target), Some(1));
        assert_eq!(damage(&session, &enemy), Some(0));
        checkpoint(&mut session);
    }
}

#[test]
fn a_silenced_source_strikes_back() {
    let (mut session, target, enemy) = attacked(&meek(&json!({})), |session| {
        act(session, |d| {
            d["kind"] == "cast-aura" && d["cells"].as_array().unwrap().contains(&json!("C4"))
        });
    });
    close_defend(&mut session, true);
    assert_eq!(damage(&session, &target), Some(1));
    assert_eq!(damage(&session, &enemy), None);
}

#[test]
fn a_source_that_joins_as_a_defender_makes_no_strike() {
    let mut session = opened(
        &["meek", "other", "other"],
        &json!({"meek":meek(&json!({})),"other":minion(&json!({}))}),
    );
    let source = summon(&mut session, "meek");
    let target = summon(&mut session, "other");
    let enemy = enemy_beside(&mut session);
    end_turn(&mut session);
    draw(&mut session, "spellbook");
    stay_and_attack(&mut session, &enemy, &target);
    act(&mut session, |d| {
        d["kind"] == "defend" && d["unitInstanceId"] == source
    });
    close_defend(&mut session, false);
    assert_eq!(damage(&session, &source), Some(1));
    assert_eq!(damage(&session, &enemy), Some(0));
}

#[test]
fn an_ordinary_defender_beside_the_source_still_strikes() {
    let mut session = opened(
        &["meek", "other", "other"],
        &json!({"meek":meek(&json!({})),"other":minion(&json!({"attack":2}))}),
    );
    let source = summon(&mut session, "meek");
    let other = summon(&mut session, "other");
    let enemy = enemy_beside(&mut session);
    end_turn(&mut session);
    draw(&mut session, "spellbook");
    stay_and_attack(&mut session, &enemy, &source);
    act(&mut session, |d| {
        d["kind"] == "defend" && d["unitInstanceId"] == other
    });
    close_defend(&mut session, true);
    while session
        .legal_actions()
        .unwrap()
        .iter()
        .any(|action| action.descriptor["kind"] == "allocate-strike")
    {
        act(&mut session, |d| d["kind"] == "allocate-strike");
    }
    // Two from the ordinary defender, none of the source's five.
    assert_eq!(damage(&session, &enemy), Some(2));
}

#[test]
fn the_source_strikes_when_it_attacks_or_intercepts() {
    let cards = json!({"meek":meek(&json!({}))});
    let mut session = opened(&["meek"; 3], &cards);
    let source = summon(&mut session, "meek");
    let enemy = enemy_beside(&mut session);
    stay_and_attack(&mut session, &source, &enemy);
    close_defend(&mut session, true);
    assert_eq!(damage(&session, &enemy), None);
    assert_eq!(damage(&session, &source), Some(1));

    let mut session = opened(&["meek"; 3], &cards);
    let source = summon(&mut session, "meek");
    let enemy = enemy_beside(&mut session);
    end_turn(&mut session);
    draw(&mut session, "spellbook");
    act(&mut session, |d| {
        d["kind"] == "move-and-attack" && d["unitInstanceId"] == enemy && d["to"]["cell"] == "C4"
    });
    act(&mut session, |d| d["kind"] == "decline-attack");
    act(&mut session, |d| {
        d["kind"] == "intercept" && d["unitInstanceId"] == source
    });
    act(&mut session, |d| d["kind"] == "close-intercept");
    assert_eq!(damage(&session, &enemy), None);
}

#[test]
fn a_fight_made_by_an_effect_is_not_an_attack() {
    let mut session = opened(
        &["ally", "duel", "duel"],
        &json!({"plain":meek(&json!({})),"ally":minion(&json!({})),
            "duel":magic("fightAllyWithAdjacentEnemy")}),
    );
    let ally = summon(&mut session, "ally");
    let enemy = enemy_beside(&mut session);
    act(&mut session, |d| {
        d["kind"] == "cast-magic"
            && d["ally"]["instanceId"] == ally
            && d["target"]["instanceId"] == enemy
    });
    assert_eq!(damage(&session, &ally), None);
    assert_eq!(damage(&session, &enemy), Some(1));
}

#[test]
fn only_the_exact_shape_loads() {
    let load = |effect: Value| {
        let cards = json!({"meek":minion(&json!({"staticProgram":{"effects":[effect]}}))});
        Session::new(&common::manifest(1, &["meek"; 3], &cards)).map(|_| ())
    };
    load(json!({"op":"cannot","act":"strike-back","recipients":"self"})).unwrap();
    for refused in [
        json!({"op":"cannot","act":"strike","recipients":"self"}),
        json!({"op":"cannot","act":{"strike-back":null},"recipients":"self"}),
        json!({"op":"cannot","act":"strike-back"}),
        json!({"op":"cannot","act":"strike-back","recipients":"self","duration":"this-turn"}),
        json!({"op":"cannot","act":"strike-back","recipients":
            {"area":"source","relation":"nearby","kind":"minion"}}),
    ] {
        assert!(load(refused.clone()).is_err(), "{refused}");
    }
}
