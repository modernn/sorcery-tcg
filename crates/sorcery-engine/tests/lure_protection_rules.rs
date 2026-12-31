//! A start-of-turn lure targets its enemy minion: Stealth keeps one from being picked, and a Ward
//! breaks in place of the step.

#[path = "common/turn_programs.rs"]
mod turn_programs;

use serde_json::{Value, json};
use turn_programs::{Session, act, checkpoint, end_turn, minion, opened, state, types, unit};

/// Stops at the start of north's turn with the lure at C4 and south's minion one step away at C3.
fn lured(enemy: &Value) -> (Session, Value) {
    let mut session = opened(
        &["siren", "siren", "siren"],
        &json!({
            "plain":minion(enemy),
            "siren":minion(&json!({"atStartOfControllerTurnLureNearbyEnemyMinion":true})),
        }),
    );
    let draw = |session: &mut Session| {
        act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
    };
    end_turn(&mut session);
    draw(&mut session);
    act(&mut session, |d| {
        d["kind"] == "play-site" && d["cell"] == "C1"
    });
    end_turn(&mut session);
    draw(&mut session);
    act(&mut session, |d| {
        d["kind"] == "play-site" && d["cell"] == "C3"
    });
    act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cell"] == "C4"
    });
    end_turn(&mut session);
    draw(&mut session);
    let target = act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cell"] == "C3"
    })
    .0["cardInstanceId"]
        .clone();
    end_turn(&mut session);
    assert_eq!(state(&session)["phase"], "start-turn");
    (session, target)
}

#[test]
fn a_lure_moves_an_unprotected_minion_and_only_breaks_the_ward_of_a_warded_one() {
    for warded in [false, true] {
        let (mut session, target) = lured(&json!({ "ward": warded }));
        assert!(
            session
                .legal_actions()
                .unwrap()
                .iter()
                .all(|action| { action.descriptor["lureTargetInstanceId"] == target })
        );
        let (_, receipt) = act(&mut session, |d| {
            d["lureTargetInstanceId"] == target && d["lureDestination"]["cell"] == "C4"
        });
        assert_eq!(types(&receipt).contains(&"ward-broken"), warded);
        assert_eq!(types(&receipt).contains(&"unit-lured"), !warded);
        let after = unit(&session, &target).unwrap();
        assert_eq!(after["location"], if warded { "C3" } else { "C4" });
        assert_ne!(after["warded"], true);
        assert_eq!(state(&session)["phase"], "draw");
        checkpoint(&mut session);
    }
}

#[test]
fn a_lure_cannot_pick_a_minion_with_stealth() {
    let (mut session, target) = lured(&json!({"stealth":true}));
    let (chosen, _) = act(&mut session, |d| d["kind"] == "resolve-start-turn-trigger");
    assert!(chosen.get("lureTargetInstanceId").is_none());
    let after = unit(&session, &target).unwrap();
    assert_eq!(after["location"], "C3");
    checkpoint(&mut session);
}

#[test]
fn a_disabled_minion_may_be_picked_but_takes_no_step() {
    let (mut session, target) = lured(&json!({"genesisDisableSelfUntilDamaged":true}));
    act(&mut session, |d| {
        d["lureTargetInstanceId"] == target && d["lureDestination"]["cell"] == "C3"
    });
    assert_eq!(unit(&session, &target).unwrap()["location"], "C3");
    checkpoint(&mut session);
}

#[test]
fn a_large_minion_over_the_lure_stays_or_steps_to_bring_one_of_its_squares_closer() {
    let mut session = opened(
        &["siren", "siren", "siren"],
        &json!({
            "plain":minion(&json!({"occupiesSquareArea":2})),
            "siren":minion(&json!({"atStartOfControllerTurnLureNearbyEnemyMinion":true})),
        }),
    );
    let next_turn = |session: &mut Session| {
        end_turn(session);
        act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
    };
    for (index, cell) in ["C3", "B4", "B3", "D4", "D3"].into_iter().enumerate() {
        next_turn(&mut session);
        if index == 0 {
            act(&mut session, |d| d["kind"] == "play-site");
        }
        next_turn(&mut session);
        act(&mut session, |d| {
            d["kind"] == "play-site" && d["cell"] == cell
        });
    }
    act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cell"] == "C4"
    });
    next_turn(&mut session);
    let target = act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cells"] == json!(["C3", "C4", "D3", "D4"])
    })
    .0["cardInstanceId"]
        .clone();
    end_turn(&mut session);
    let mut offered: Vec<_> = session
        .legal_actions()
        .unwrap()
        .iter()
        .map(|action| action.descriptor["lureDestination"]["cell"].clone())
        .collect();
    offered.sort_by_key(ToString::to_string);
    offered.dedup();
    // C4 is already on the lure, so picking it moves nothing. D4 comes closer by a step west.
    assert_eq!(offered, [json!("B3"), json!("C3")]);
    act(&mut session, |d| d["lureDestination"]["cell"] == "B3");
    assert_eq!(
        unit(&session, &target).unwrap()["occupiedCells"],
        json!(["B3", "B4", "C3", "C4"])
    );
    checkpoint(&mut session);
}
