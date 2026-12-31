//! A unit that nobody can intercept this turn. Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, event, manifest, minion, pass, play_site, scenario, spell, state, summon,
};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

fn grant(extra: &Value) -> Value {
    common::with(
        json!({"op":"grant","recipients":"chosen","modifier":"cannot-be-intercepted",
            "amount":1,"duration":"this-turn"}),
        extra,
    )
}

fn slip(kind: &str) -> Value {
    json!({"slip":spell("magic", &json!({"effectProgram":{"effects":[
        {"op":"choose-unit","relation":"anywhere","kind":kind,"alliedOnly":true},
        grant(&json!({}))]}}))})
}

/// North's turn with C4 and C3 held, and a ready South `guard` at `cell`.
fn guarded(session: &mut Session, cell: &str) -> Option<Value> {
    play_site(session, "land", "C4")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C1")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C3")?;
    pass(session, "atlas")?;
    let guard = summon(session, "guard", cell, None)?;
    pass(session, "atlas")?;
    Some(guard)
}

fn cast(session: &mut Session, card: &str) -> Option<common::Events> {
    let (_, mut events) = act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card
    })?;
    while state(session)["phase"] != "main" {
        events.extend(act(session, |_| true)?.1);
    }
    checkpoint(session);
    Some(events)
}

/// Moves without attacking, and says whether South was asked about intercepting.
fn asked_about_intercepting(session: &mut Session, mover: &Value, cell: &str) -> Option<bool> {
    act(session, |d| {
        d["kind"] == "move-and-attack" && d["unitInstanceId"] == *mover && d["to"]["cell"] == cell
    })?;
    if state(session)["phase"] == "attack" {
        act(session, |d| d["kind"] == "decline-attack")?;
    }
    let asked = state(session)["phase"] == "intercept";
    assert_eq!(
        asked,
        session
            .legal_actions()
            .unwrap()
            .iter()
            .any(|action| action.descriptor["kind"] == "intercept")
    );
    Some(asked)
}

fn mover(session: &mut Session, kind: &str) -> Option<Value> {
    if kind == "avatar" {
        return Some(state(session)["players"]["north"]["avatar"]["card"]["instanceId"].clone());
    }
    summon(session, "runner", "C4", None)
}

fn cards(kind: &str) -> Value {
    common::with(
        slip(kind),
        &json!({"guard":minion(&json!({})),"runner":minion(&json!({"charge":true}))}),
    )
}

const DECK: [&str; 5] = ["slip", "guard", "runner", "slip", "plain"];

#[test]
fn a_minion_and_an_avatar_slip_past_with_or_without_a_step() {
    for kind in ["minion", "avatar"] {
        for cell in ["C3", "C4"] {
            for casts in 0..=2 {
                scenario(&cards(kind), &["land"; 6], &DECK, |session| {
                    guarded(session, cell)?;
                    let mover = mover(session, kind)?;
                    for _ in 0..casts {
                        let events = cast(session, "slip")?;
                        assert_eq!(
                            event(&events, "cannot-be-intercepted-granted")?["instanceId"],
                            mover
                        );
                    }
                    assert_eq!(
                        asked_about_intercepting(session, &mover, cell)?,
                        casts == 0,
                        "{kind} {cell} {casts}"
                    );
                    checkpoint(session);
                    if casts > 0 {
                        let (_, events) = act(session, |d| d["kind"] == "end-turn")?;
                        let expired = events
                            .iter()
                            .filter(|(kind, _)| kind == "cannot-be-intercepted-expired");
                        assert_eq!(expired.count(), casts);
                    }
                    Some(())
                });
            }
        }
    }
}

#[test]
fn it_is_over_by_the_next_turn() {
    scenario(&cards("minion"), &["land"; 6], &DECK, |session| {
        guarded(session, "C3")?;
        let runner = mover(session, "minion")?;
        cast(session, "slip")?;
        pass(session, "atlas")?;
        pass(session, "atlas")?;
        assert!(asked_about_intercepting(session, &runner, "C3")?);
        Some(())
    });
}

#[test]
fn it_can_still_be_defended_against() {
    let cards = common::with(cards("minion"), &json!({"friend":minion(&json!({}))}));
    scenario(
        &cards,
        &["land"; 6],
        &["slip", "guard", "runner", "friend", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            pass(session, "atlas")?;
            let guard = summon(session, "guard", "C3", None)?;
            let friend = summon(session, "friend", "C3", None)?;
            pass(session, "atlas")?;
            let runner = mover(session, "minion")?;
            cast(session, "slip")?;
            act(session, |d| {
                d["kind"] == "move-and-attack"
                    && d["unitInstanceId"] == runner
                    && d["to"]["cell"] == "C3"
            })?;
            act(session, |d| {
                d["kind"] == "declare-attack" && d["target"]["instanceId"] == guard
            })?;
            assert!(
                act(session, |d| d["kind"] == "defend"
                    && d["unitInstanceId"] == friend)
                .is_some()
            );
            Some(())
        },
    );
}

#[test]
fn silence_and_disable_do_not_end_it() {
    let after = |curse: Value| {
        // Both hit every allied minion: the runner is the only one.
        let mut program = json!({"effects":[
            {"op":"choose-unit","relation":"anywhere","kind":"minion","alliedOnly":true}]});
        program["effects"].as_array_mut().unwrap().push(curse);
        program
    };
    let disable =
        after(json!({"op":"disable","recipients":"chosen","duration":"until-your-next-turn"}));
    let hush = json!({"silenceAndTapNearbyMinionThenMayDrawSpell":true});
    for curse in [json!({"effectProgram":disable}), hush] {
        let cards = common::with(cards("minion"), &json!({"curse":spell("magic", &curse)}));
        scenario(
            &cards,
            &["land"; 6],
            &["slip", "curse", "runner", "guard", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                let runner = mover(session, "minion")?;
                cast(session, "slip")?;
                cast(session, "curse")?;
                let kept = common::unit(session, &runner)?["temporaryModifiers"].clone();
                assert!(kept.to_string().contains("cannot-be-intercepted"), "{kept}");
                Some(())
            },
        );
    }
}

#[test]
fn it_is_only_this_turn_and_has_no_strength() {
    let loads = |extra: &Value| {
        let cards = json!({"slip":spell("magic", &json!({"effectProgram":{"effects":[
            {"op":"choose-unit","relation":"nearby"}, grant(extra)]}}))});
        Game::from_manifest_json(&manifest(
            1,
            &cards,
            &["land"; 6],
            &["slip", "plain", "plain"],
        ))
        .is_ok()
    };
    assert!(loads(&json!({})));
    for extra in [
        json!({"amount":2}),
        json!({"amount":0}),
        json!({"duration":"until-your-next-turn"}),
        json!({"modifier":"cannot-be-attacked"}),
    ] {
        assert!(!loads(&extra), "{extra}");
    }
}

#[test]
fn a_silenced_runner_still_slips_past() {
    let hush = spell("aura", &json!({"silenceMinionsAtAffectedSites":true}));
    for slipped in [true, false] {
        let cards = common::with(cards("minion"), &json!({"hush":hush}));
        let deck = ["slip", "hush", "runner", "guard", "plain"];
        scenario(&cards, &["land"; 6], &deck, |session| {
            guarded(session, "C3")?;
            let runner = mover(session, "minion")?;
            // It is silenced afterwards, so it has Charge no longer.
            pass(session, "atlas")?;
            pass(session, "atlas")?;
            if slipped {
                cast(session, "slip")?;
            }
            act(session, |d| {
                d["kind"] == "cast-aura" && d["cells"].as_array().unwrap().contains(&json!("C4"))
            })?;
            assert_eq!(asked_about_intercepting(session, &runner, "C3")?, !slipped);
            Some(())
        });
    }
}
