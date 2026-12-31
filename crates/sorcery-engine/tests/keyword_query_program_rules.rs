//! Unit queries that leave out minions with a keyword. Every fixture definition is synthetic.

#[path = "common/turn_programs.rs"]
mod common;

use common::{act, checkpoint, manifest, minion, opened, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

fn wave(query: &Value) -> Value {
    minion(
        &json!({"defense":9,"activatedProgram":{"limit":"once-per-turn","program":{"effects":[
        {"op":"damage","amount":1,"recipients":{"query":query}}]}}}),
    )
}

fn without(keyword: &str) -> Value {
    json!({"area":"source","kind":"minion","excludeSource":true,"withoutKeyword":keyword})
}

fn damage(session: &Session, id: &Value) -> Value {
    unit(session, id).unwrap()["damage"].clone()
}

fn activate(session: &mut Session) {
    act(session, |d| d["kind"] == "activate-program");
}

#[test]
fn a_minion_with_the_keyword_is_left_out() {
    let cards =
        json!({"wave":wave(&without("submerge")),"diver":minion(&json!({"submerge":true}))});
    let mut session = opened(&["wave", "diver", "plain"], &cards);
    summon(&mut session, "wave");
    let diver = summon(&mut session, "diver");
    let plain = summon(&mut session, "plain");
    activate(&mut session);
    assert_eq!(damage(&session, &diver), 0);
    assert_eq!(damage(&session, &plain), 1);
    checkpoint(&mut session);
}

#[test]
fn a_silenced_minion_no_longer_has_its_printed_keyword() {
    let silence = json!({"cardType":"magic","manaCost":0,
        "silenceAndTapNearbyMinionThenMayDrawSpell":true,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}});
    let cards = json!({"wave":wave(&without("submerge")),
        "diver":minion(&json!({"submerge":true})),"silence":silence});
    let mut session = opened(&["wave", "diver", "silence"], &cards);
    summon(&mut session, "wave");
    let diver = summon(&mut session, "diver");
    act(&mut session, |d| {
        d["cardId"] == "silence" && d["target"]["instanceId"] == diver
    });
    if session
        .legal_actions()
        .unwrap()
        .iter()
        .all(|action| action.descriptor["kind"] != "activate-program")
    {
        act(&mut session, |d| d["accept"] == false);
    }
    activate(&mut session);
    assert_eq!(damage(&session, &diver), 1);
}

#[test]
fn unanswerable_queries_are_refused_at_load() {
    let mut any_kind = without("submerge");
    any_kind.as_object_mut().unwrap().remove("kind");
    let continuous = minion(
        &json!({"staticProgram":{"effects":[{"op":"mod-power","amount":1,
        "recipients":{"area":"source","relation":"nearby","kind":"minion",
            "withoutKeyword":"submerge"}}]}}),
    );
    for (card, expected) in [
        (wave(&without("airborne")), "unknown variant"),
        (wave(&any_kind), "requires minion kind"),
        (continuous, "withoutKeyword"),
    ] {
        let cards = json!({"wave":card});
        let error = Session::new(&manifest(1, &["wave", "plain", "plain"], &cards))
            .err()
            .expect("refused")
            .to_string();
        assert!(error.contains(expected), "{expected}: {error}");
    }
}
