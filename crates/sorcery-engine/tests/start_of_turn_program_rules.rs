//! Authored start-of-turn programs share one controller-ordered batch after untapping and
//! mana, and finish before the draw. Every fixture definition is synthetic.

#[path = "common/turn_programs.rs"]
mod turn_programs;

use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;
use turn_programs::*;

const PROGRAM: &str = "atStartOfControllerTurnProgram";

fn programmed(effects: &Value) -> Value {
    minion(&json!({ PROGRAM: { "effects": effects } }))
}

/// Ends north's turn, plays south's, and stops before south ends it.
fn south_ready(session: &mut Session) {
    end_turn(session);
    act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
    act(session, |d| d["kind"] == "play-site" && d["cell"] == "C1");
}

#[test]
fn single_program_resolves_between_untap_and_draw_on_its_controllers_turn_only() {
    let mut session = opened(
        &["pulse", "plain", "plain"],
        &json!({"pulse": programmed(&json!([damage_others_here(1), draw_spell()]))}),
    );
    summon(&mut session, "pulse");
    let bystander = summon(&mut session, "plain");
    let receipt = end_turn(&mut session);
    assert!(!types(&receipt).contains(&"spell-drawn"), "south's turn");
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    act(&mut session, |d| {
        d["kind"] == "play-site" && d["cell"] == "C1"
    });
    let receipt = end_turn(&mut session);
    let started = position(&receipt, "turn-started");
    let damage = position(&receipt, "start-turn-damage-allocated");
    assert!(started < damage && damage < position(&receipt, "spell-drawn"));
    let current = state(&session);
    assert_eq!(current["phase"], "draw");
    assert_eq!(current["activeSeat"], "north");
    assert_eq!(current["players"]["north"]["mana"], 1);
    assert!(current.get("startTurnPrograms").is_none());
    assert_eq!(unit(&session, &bystander).unwrap()["damage"], 1);
    checkpoint(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    assert_eq!(state(&session)["phase"], "main");
}

#[test]
fn this_turn_grants_last_until_that_turn_ends() {
    let mut session = opened(
        &["grant", "plain", "plain"],
        &json!({"grant": programmed(&json!([{
            "op":"grant","modifier":"power","amount":2,"duration":"this-turn",
            "recipients":{"query":{"area":"source","excludeSource":true,"kind":"minion"}}}]))}),
    );
    summon(&mut session, "grant");
    summon(&mut session, "plain");
    south_ready(&mut session);
    let receipt = end_turn(&mut session);
    assert!(position(&receipt, "turn-started") < position(&receipt, "power-granted"));
    assert!(!types(&receipt).contains(&"power-expired"));
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    let receipt = end_turn(&mut session);
    assert!(position(&receipt, "power-expired") < position(&receipt, "turn-ended"));
}

#[test]
fn controller_orders_programs_and_deathrites_interrupt_them() {
    for reversed in [false, true] {
        let mut session = opened(
            &["pulse", "draw", "dying"],
            &json!({
                "pulse": programmed(&json!([damage_others_here(1), draw_spell()])),
                "draw": programmed(&json!([draw_spell()])),
                "dying": minion(&json!({"defense":1, "deathriteDrawSite":true})),
            }),
        );
        let pulse = summon(&mut session, "pulse");
        let draw = summon(&mut session, "draw");
        summon(&mut session, "dying");
        south_ready(&mut session);
        end_turn(&mut session);
        let current = state(&session);
        assert_eq!(current["phase"], "trigger-order");
        assert_eq!(current["decisionSeat"], "north");
        assert_eq!(current["startTurnPrograms"]["batched"], true);
        checkpoint(&mut session);
        let (first, expected) = if reversed {
            (&draw, vec![draw.clone(), pulse.clone()])
        } else {
            (&pulse, vec![pulse.clone(), draw.clone()])
        };
        let receipt = order_first(&mut session, first);
        assert_eq!(sources(&receipt, "spell-drawn"), expected);
        assert!(types(&receipt).contains(&"minion-died"));
        assert_eq!(state(&session)["phase"], "draw");
        assert_eq!(state(&session)["activeSeat"], "north");
        checkpoint(&mut session);
        act(&mut session, |d| {
            d["kind"] == "draw" && d["zone"] == "atlas"
        });
        assert_eq!(state(&session)["phase"], "main");
    }
}

#[test]
fn target_is_declared_and_a_choice_suspends_the_start_phase() {
    let mut session = opened(
        &["aim", "choose", "plain"],
        &json!({
            "aim": minion(&json!({ PROGRAM: {
                "selection":{"kind":"unit","unitKind":"minion","relation":"nearby"},
                "effects":[{"op":"tap","recipients":"target"}]
            }})),
            "choose": programmed(&json!([
                {"op":"choose-unit","relation":"adjacent","kind":"minion","excludeSource":true},
                {"op":"damage","amount":1,"recipients":"chosen"}])),
        }),
    );
    let aim = summon(&mut session, "aim");
    let choose = summon(&mut session, "choose");
    south_ready(&mut session);
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "choose-ability"
            && d["sourceInstanceId"] == aim
            && d["target"]["instanceId"] == choose
    });
    assert_eq!(unit(&session, &choose).unwrap()["tapped"], true);
    assert_eq!(state(&session)["phase"], "ability-choice");
    checkpoint(&mut session);
    act(&mut session, |d| {
        d["kind"] == "choose-ability" && d["target"]["instanceId"] == aim
    });
    assert_eq!(unit(&session, &aim).unwrap()["damage"], 1);
    assert_eq!(state(&session)["phase"], "draw");
    checkpoint(&mut session);
}

#[test]
fn departed_source_is_ignored_and_unusable_program_is_skipped() {
    let mut session = opened(
        &["pulse", "draw", "plain"],
        &json!({
            "pulse": programmed(&json!([damage_others_here(3)])),
            "draw": programmed(&json!([draw_spell()])),
        }),
    );
    let pulse = summon(&mut session, "pulse");
    let draw = summon(&mut session, "draw");
    south_ready(&mut session);
    end_turn(&mut session);
    let receipt = order_first(&mut session, &pulse);
    assert!(unit(&session, &draw).is_none());
    assert!(!types(&receipt).contains(&"spell-drawn"));
    assert_eq!(state(&session)["phase"], "draw");

    let mut aim = minion(&json!({"burrowing":true, "mustBeCastBurrowed":true}));
    aim[PROGRAM] = json!({
        "selection":{"kind":"unit","unitKind":"avatar","relation":"nearby"},
        "effects":[draw_spell()]
    });
    let mut session = opened(
        &["aim", "legacy", "plain"],
        &json!({"aim": aim,
            "legacy": minion(&json!({"atStartOfControllerTurnControllerGainsMana":1}))}),
    );
    summon(&mut session, "aim");
    summon(&mut session, "legacy");
    south_ready(&mut session);
    end_turn(&mut session);
    assert_eq!(state(&session)["phase"], "start-turn");
    checkpoint(&mut session);
    act(&mut session, |d| d["kind"] == "resolve-start-turn-trigger");
    let current = state(&session);
    assert_eq!(current["phase"], "draw");
    assert_eq!(current["players"]["north"]["mana"], 2);
    assert!(current.get("startTurnPrograms").is_none());
}

#[test]
fn deck_loss_inside_a_program_ends_the_game() {
    let mut session = opened(
        &["draw", "plain", "plain"],
        &json!({"draw": programmed(&json!([{"op":"draw","zone":"spellbook","count":4}]))}),
    );
    summon(&mut session, "draw");
    south_ready(&mut session);
    let receipt = end_turn(&mut session);
    assert_eq!(types(&receipt).last(), Some(&"game-ended"));
    assert_eq!(state(&session)["phase"], "terminal");
    assert!(state(&session).get("startTurnPrograms").is_none());
    assert!(session.verify_replay().unwrap());
}

#[test]
fn unresolved_timing_fails_closed() {
    let mut token = programmed(&json!([draw_spell()]));
    token["token"] = json!(true);
    token["defense"] = json!(1);
    let mut legacy_token = minion(&json!({"atStartOfControllerTurnControllerGainsMana":1}));
    legacy_token["token"] = json!(true);
    for token in [token, legacy_token] {
        let mut session = opened(
            &["maker", "plain", "plain"],
            &json!({
                "maker": programmed(&json!([make_token(), disable_others_here()])),
                "token": token,
            }),
        );
        summon(&mut session, "maker");
        south_ready(&mut session);
        unsupported(
            &mut session,
            |d| d["kind"] == "end-turn",
            "gained during the start phase",
        );
    }

    let mut session = opened(
        &["disabler", "draw", "plain"],
        &json!({
            "disabler": programmed(&json!([disable_others_here()])),
            "draw": programmed(&json!([draw_spell()])),
        }),
    );
    let disabler = summon(&mut session, "disabler");
    summon(&mut session, "draw");
    south_ready(&mut session);
    end_turn(&mut session);
    unsupported(
        &mut session,
        |d| d["kind"] == "order-triggers" && d["sourceInstanceId"] == disabler,
        "lost its ability or changed controller",
    );
}

/// Every uncompiled start-of-turn fact, with a value its own parser admits.
fn legacy_facts() -> Vec<Value> {
    [
        "ControllerGainsLife",
        "ControllerGainsMana",
        "ControllerLosesLife",
        "DamageEachOtherUnitHere",
        "DrawSites",
        "DrawSpells",
        "MillSites",
        "MillSpells",
    ]
    .iter()
    .map(|suffix| json!({ format!("atStartOfControllerTurn{suffix}"): 1 }))
    .chain([
        json!({"atStartOfControllerTurnLureNearbyEnemyMinion":true}),
        json!({"atStartOfControllerTurnTeleportToRandomSiteOrVoid":true, "voidwalk":true}),
    ])
    .collect()
}

#[test]
fn uncompiled_trigger_beside_a_program_fails_closed() {
    for extra in legacy_facts() {
        let mut session = opened(
            &["draw", "legacy", "plain"],
            &json!({"draw": programmed(&json!([draw_spell()])), "legacy": minion(&extra)}),
        );
        summon(&mut session, "draw");
        summon(&mut session, "legacy");
        south_ready(&mut session);
        unsupported(
            &mut session,
            |d| d["kind"] == "end-turn",
            "uncompiled start-of-turn trigger",
        );
    }
}

#[test]
fn end_and_start_programs_on_one_card_keep_their_own_boundaries() {
    let mut both = programmed(&json!([draw_spell()]));
    both["atEndOfControllerTurnProgram"] = json!({"effects":[damage_others_here(1)]});
    let mut session = opened(&["both", "plain", "plain"], &json!({"both": both}));
    summon(&mut session, "both");
    let receipt = end_turn(&mut session);
    assert!(types(&receipt).contains(&"end-turn-damage-allocated"));
    assert!(!types(&receipt).contains(&"spell-drawn"));
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    act(&mut session, |d| {
        d["kind"] == "play-site" && d["cell"] == "C1"
    });
    let receipt = end_turn(&mut session);
    assert!(!types(&receipt).contains(&"end-turn-damage-allocated"));
    assert!(position(&receipt, "turn-started") < position(&receipt, "spell-drawn"));
    checkpoint(&mut session);
}

#[test]
fn admission_rejects_mixed_malformed_and_unsupported_programs() {
    let rejected = |card: Value, expected: &str| {
        let encoded = manifest(1, &["bad", "plain", "plain"], &json!({"bad": card}));
        let error = Game::from_manifest_json(&encoded)
            .expect_err("malformed start-of-turn program admitted")
            .to_string();
        assert!(error.contains(expected), "{error}");
    };
    for extra in legacy_facts() {
        let mut card = minion(&extra);
        card[PROGRAM] = json!({"effects":[draw_spell()]});
        rejected(card, "cannot be mixed with legacy start-of-turn effects");
    }
    let mut unknown = programmed(&json!([draw_spell()]));
    unknown[PROGRAM]["each"] = json!(true);
    rejected(unknown, "unknown field");
    let mut location = programmed(&json!([draw_spell()]));
    location[PROGRAM]["selection"] = json!({"kind":"location","relation":"nearby"});
    rejected(location, "location selection is unsupported");
    rejected(
        programmed(&json!([{"op":"untap","recipients":"bearer"}])),
        "bearer requires an artifact source",
    );
    rejected(
        programmed(&json!([
            {"op":"summon-token","token":"plain","count":1,"destination":"source"}])),
        "token effect must reference a token minion",
    );
}
