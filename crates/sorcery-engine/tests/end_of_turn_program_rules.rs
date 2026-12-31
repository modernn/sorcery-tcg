//! Authored end-of-turn programs share one controller-ordered batch, declare their targets
//! while ordering, and finish before end-phase cleanup. Every fixture definition is synthetic.

use serde_json::{Value, json};
use sorcery_engine::canonical::{canonical_json, identity_hash};
use sorcery_engine::checkpoint::{create_game_checkpoint, resume_game_checkpoint};
use sorcery_engine::contract::{ActionRequest, Receipt};
use sorcery_engine::game::Game;
use sorcery_engine::session::{Session, StepResult};

const PROGRAM: &str = "atEndOfControllerTurnProgram";

fn minion(extra: &Value) -> Value {
    let mut card = json!({"cardType":"minion", "attack":1, "defense":3, "manaCost":0,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}, "summonToAnySite":true});
    for (key, value) in extra.as_object().unwrap() {
        card[key] = value.clone();
    }
    card
}

fn programmed(effects: &Value) -> Value {
    minion(&json!({ PROGRAM: { "effects": effects } }))
}

fn others_here(op: &str) -> Value {
    json!({"op":op, "recipients":{"query":{"area":"source","excludeSource":true}}})
}

fn damage_others_here(amount: u8) -> Value {
    let mut effect = others_here("damage");
    effect["amount"] = json!(amount);
    effect
}

fn draw_spell() -> Value {
    json!({"op":"draw","zone":"spellbook","count":1})
}

/// `north` names the three opening spells; `cards` defines every nonstandard card.
fn manifest(seed: u32, north: &[&str; 3], cards: &Value) -> String {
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
        "authority":{"mode":"synthetic","revisionId":"synthetic-end-of-turn-program-v1",
            "contentHash":identity_hash(&json!({"fixture":"end-of-turn-program"})).unwrap()},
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

fn state(session: &Session) -> Value {
    session.replay_value().unwrap()["state"].clone()
}

fn find(session: &Session, predicate: impl Fn(&Value) -> bool) -> (Value, ActionRequest) {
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

fn act(session: &mut Session, predicate: impl Fn(&Value) -> bool) -> (Value, Receipt) {
    let (descriptor, request) = find(session, predicate);
    let StepResult::Accepted(receipt) = session.step(request).unwrap() else {
        panic!("issued action rejected");
    };
    (descriptor, receipt)
}

fn end_turn(session: &mut Session) -> Receipt {
    act(session, |d| d["kind"] == "end-turn").1
}

/// Steps an action that must reach an unresolved rules question.
fn unsupported(session: &mut Session, predicate: impl Fn(&Value) -> bool, expected: &str) {
    let (_, request) = find(session, predicate);
    let error = session
        .step(request)
        .expect_err("unresolved timing must fail closed")
        .to_string();
    assert!(error.contains(expected), "{error}");
}

fn checkpoint(session: &mut Session) {
    let before = session.replay_value().unwrap();
    *session = resume_game_checkpoint(&create_game_checkpoint(session).unwrap()).unwrap();
    assert_eq!(before, session.replay_value().unwrap());
    assert!(session.verify_replay().unwrap());
}

fn unit(session: &Session, id: &Value) -> Option<Value> {
    state(session)["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["instanceId"] == *id)
        .cloned()
}

fn types(receipt: &Receipt) -> Vec<&str> {
    receipt
        .events
        .iter()
        .map(|event| event.event_type.as_str())
        .collect()
}

fn position(receipt: &Receipt, event_type: &str) -> usize {
    types(receipt)
        .iter()
        .position(|kind| *kind == event_type)
        .unwrap_or_else(|| panic!("missing {event_type} in {:?}", types(receipt)))
}

/// Starts north's first turn with the three named spells in hand and a site at C4.
fn opened(north: &[&str; 3], cards: &Value) -> Session {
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

fn summon(session: &mut Session, card_id: &str) -> Value {
    act(session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == card_id && d["cell"] == "C4"
    })
    .0["cardInstanceId"]
        .clone()
}

fn order_first(session: &mut Session, id: &Value) -> Receipt {
    act(session, |d| {
        d["kind"] == "order-triggers" && d["sourceInstanceId"] == *id
    })
    .1
}

fn sources(receipt: &Receipt, event_type: &str) -> Vec<Value> {
    let mut ids: Vec<Value> = receipt
        .events
        .iter()
        .filter(|event| event.event_type == event_type)
        .map(|event| event.payload["sourceInstanceId"].clone())
        .collect();
    ids.dedup();
    ids
}

#[test]
fn single_program_resolves_before_cleanup_on_its_controllers_turn_only() {
    let mut session = opened(
        &["pulse", "plain", "plain"],
        &json!({"pulse": programmed(&json!([damage_others_here(1), draw_spell()]))}),
    );
    summon(&mut session, "pulse");
    let bystander = summon(&mut session, "plain");
    let receipt = end_turn(&mut session);
    let damage = position(&receipt, "end-turn-damage-allocated");
    assert!(damage < position(&receipt, "spell-drawn"));
    assert!(position(&receipt, "spell-drawn") < position(&receipt, "turn-ended"));
    assert!(!types(&receipt).contains(&"trigger-order-committed"));
    assert_eq!(state(&session)["phase"], "draw");
    assert_eq!(state(&session)["activeSeat"], "south");
    assert_eq!(
        unit(&session, &bystander).unwrap()["damage"],
        0,
        "damage leaves minions after the triggers"
    );
    checkpoint(&mut session);

    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    act(&mut session, |d| {
        d["kind"] == "play-site" && d["cell"] == "C1"
    });
    let receipt = end_turn(&mut session);
    assert!(!types(&receipt).contains(&"end-turn-damage-allocated"));
    assert!(!types(&receipt).contains(&"spell-drawn"));
}

#[test]
fn this_turn_grants_expire_in_the_same_end_phase() {
    let mut session = opened(
        &["grant", "plain", "plain"],
        &json!({"grant": programmed(&json!([{
            "op":"grant","modifier":"power","amount":2,"duration":"this-turn",
            "recipients":{"query":{"area":"source","excludeSource":true,"kind":"minion"}}}]))}),
    );
    summon(&mut session, "grant");
    summon(&mut session, "plain");
    let receipt = end_turn(&mut session);
    let granted = position(&receipt, "power-granted");
    let expired = position(&receipt, "power-expired");
    assert!(granted < expired && expired < position(&receipt, "turn-ended"));
}

#[test]
fn controller_orders_programs_and_the_second_waits_for_deathrites() {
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
        let receipt = end_turn(&mut session);
        assert!(!types(&receipt).contains(&"turn-ended"));
        assert_eq!(state(&session)["phase"], "trigger-order");
        assert_eq!(state(&session)["decisionSeat"], "north");
        checkpoint(&mut session);
        let first = if reversed { &draw } else { &pulse };
        let receipt = order_first(&mut session, first);
        let expected = if reversed {
            vec![draw.clone(), pulse.clone()]
        } else {
            vec![pulse.clone(), draw.clone()]
        };
        assert_eq!(sources(&receipt, "spell-drawn"), expected);
        assert!(position(&receipt, "minion-died") < position(&receipt, "turn-ended"));
        if !reversed {
            assert!(
                position(&receipt, "site-drawn") < position(&receipt, "spell-drawn"),
                "the Deathrite finishes before the interrupted program continues"
            );
        }
        assert_eq!(state(&session)["phase"], "draw");
        checkpoint(&mut session);
    }
}

#[test]
fn deathrite_program_with_a_choice_interrupts_the_batch() {
    let mut dying = minion(&json!({"defense":1}));
    dying["deathriteProgram"] = json!({"effects":[
        {"op":"choose-unit","relation":"adjacent","kind":"minion","excludeSource":true},
        {"op":"damage","amount":1,"recipients":"chosen"}]});
    let mut session = opened(
        &["pulse", "draw", "dying"],
        &json!({
            "pulse": programmed(&json!([damage_others_here(1), {"op":"draw","zone":"atlas","count":1}])),
            "draw": programmed(&json!([draw_spell()])),
            "dying": dying,
        }),
    );
    let pulse = summon(&mut session, "pulse");
    let draw = summon(&mut session, "draw");
    let dying = summon(&mut session, "dying");
    end_turn(&mut session);
    let receipt = order_first(&mut session, &pulse);
    assert_eq!(state(&session)["phase"], "ability-choice");
    assert!(!types(&receipt).contains(&"site-drawn"));
    checkpoint(&mut session);
    let (_, receipt) = act(&mut session, |d| {
        d["kind"] == "choose-ability"
            && d["sourceInstanceId"] == dying
            && d["target"]["instanceId"] == draw
    });
    let order: Vec<_> = [
        "deathrite-damage-allocated",
        "minion-died",
        "site-drawn",
        "spell-drawn",
        "turn-ended",
    ]
    .iter()
    .map(|kind| position(&receipt, kind))
    .collect();
    assert!(order.is_sorted(), "{:?}", types(&receipt));
    assert_eq!(state(&session)["phase"], "draw");
    checkpoint(&mut session);
}

/// North borrows the minion whose bonus keeps `dying` alive, then wounds `dying` at end of turn.
fn wounded_beside_borrowed_bonus(dying: &Value) -> (Session, Value, Value) {
    let mut session = opened(
        &["pulse", "dying", "borrow"],
        &json!({
            "pulse": programmed(&json!([damage_others_here(1)])),
            "dying": dying,
            "borrow": {"cardType":"magic", "gainControlOfTargetEnemyMinionThisTurn":true,
                "manaCost":0, "thresholds":{"air":0,"earth":0,"fire":0,"water":0}},
            "plain": minion(&json!({"otherNearbyAlliesPowerBonus":1})),
        }),
    );
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    act(&mut session, |d| {
        d["kind"] == "play-site" && d["cell"] == "C1"
    });
    let bonus = summon(&mut session, "plain");
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    summon(&mut session, "pulse");
    act(&mut session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == "borrow" && d["target"]["instanceId"] == bonus
    });
    let dying = summon(&mut session, "dying");
    (session, bonus, dying)
}

#[test]
fn damage_leaves_before_borrowed_control_ends() {
    for dying in [
        minion(&json!({"defense":1, "deathriteDrawSite":true})),
        minion(&json!({"defense":1, "deathriteProgram":{"effects":[{"op":"draw-card"}]}})),
    ] {
        let (mut session, bonus, dying) = wounded_beside_borrowed_bonus(&dying);
        let receipt = end_turn(&mut session);
        let wounded = receipt.events.iter().any(|event| {
            event.event_type == "end-turn-damage-allocated"
                && canonical_json(&event.payload)
                    .unwrap()
                    .contains(dying.as_str().unwrap())
        });
        assert!(wounded, "{:?}", receipt.events);
        assert!(
            position(&receipt, "end-turn-damage-allocated")
                < position(&receipt, "minion-control-changed")
        );
        assert!(!types(&receipt).contains(&"minion-died"));
        assert_eq!(unit(&session, &bonus).unwrap()["controller"], "south");
        assert_eq!(unit(&session, &dying).unwrap()["damage"], 0);
        assert!(unit(&session, &dying).unwrap().get("deathMarked").is_none());
        assert!(state(&session).get("pendingDeathrites").is_none());
        assert_eq!(state(&session)["phase"], "draw");
        assert_eq!(state(&session)["activeSeat"], "south");
        checkpoint(&mut session);
    }
}

#[test]
fn departed_source_leaves_its_waiting_program_ignored() {
    let mut session = opened(
        &["pulse", "draw", "plain"],
        &json!({
            "pulse": programmed(&json!([damage_others_here(3)])),
            "draw": programmed(&json!([draw_spell()])),
        }),
    );
    let pulse = summon(&mut session, "pulse");
    let draw = summon(&mut session, "draw");
    end_turn(&mut session);
    let receipt = order_first(&mut session, &pulse);
    assert!(unit(&session, &draw).is_none());
    assert!(!types(&receipt).contains(&"spell-drawn"));
    assert_eq!(state(&session)["phase"], "draw");
    checkpoint(&mut session);
}

fn targeting(relation: &str, optional: bool) -> Value {
    minion(&json!({ PROGRAM: {
        "selection":{"kind":"unit","unitKind":"minion","relation":relation},
        "optionalSelection":optional,
        "effects":[{"op":"damage","amount":1,"recipients":"target"}, draw_spell()]
    }}))
}

#[test]
fn targets_are_declared_before_any_program_resolves() {
    for decline in [false, true] {
        let mut session = opened(
            &["aim", "draw", "plain"],
            &json!({
                "aim": targeting("nearby", true),
                "draw": programmed(&json!([draw_spell()])),
            }),
        );
        let aim = summon(&mut session, "aim");
        let draw = summon(&mut session, "draw");
        end_turn(&mut session);
        checkpoint(&mut session);
        let (_, receipt) = act(&mut session, |d| {
            d["kind"] == "choose-ability"
                && d["sourceInstanceId"] == aim
                && if decline {
                    d["target"].is_null()
                } else {
                    d["target"]["instanceId"] == draw
                }
        });
        assert_eq!(
            types(&receipt).contains(&"end-turn-damage-allocated"),
            !decline
        );
        let drawn = sources(&receipt, "spell-drawn");
        assert_eq!(
            drawn,
            if decline {
                vec![draw.clone()]
            } else {
                vec![aim.clone(), draw.clone()]
            }
        );
        assert_eq!(state(&session)["phase"], "draw");
        checkpoint(&mut session);
    }
}

#[test]
fn single_program_with_a_target_waits_for_its_declaration() {
    let mut session = opened(
        &["aim", "plain", "plain"],
        &json!({"aim": targeting("adjacent", false)}),
    );
    let aim = summon(&mut session, "aim");
    let receipt = end_turn(&mut session);
    assert!(!types(&receipt).contains(&"turn-ended"));
    assert_eq!(state(&session)["phase"], "ability-choice");
    let (_, receipt) = act(&mut session, |d| {
        d["kind"] == "choose-ability" && d["target"]["instanceId"] == aim
    });
    assert_eq!(sources(&receipt, "spell-drawn"), vec![aim]);
    assert_eq!(state(&session)["phase"], "draw");
}

#[test]
fn program_without_a_legal_target_never_joins_the_batch() {
    let avatar_target = |optional: bool| {
        minion(&json!({ PROGRAM: {
            // Measured from the source's own region: no Avatar is ever underground.
            "selection":{"kind":"unit","unitKind":"avatar","relation":"nearby"},
            "optionalSelection":optional,
            "effects":[draw_spell()]
        }, "burrowing":true, "mustBeCastBurrowed":true}))
    };
    for optional in [false, true] {
        let mut session = opened(
            &["aim", "plain", "plain"],
            &json!({"aim": avatar_target(optional)}),
        );
        summon(&mut session, "aim");
        let receipt = end_turn(&mut session);
        assert!(types(&receipt).contains(&"turn-ended"));
        assert!(!types(&receipt).contains(&"spell-drawn"));
    }
}

#[test]
fn unusable_program_does_not_block_an_uncompiled_trigger() {
    let mut aim = minion(&json!({"burrowing":true, "mustBeCastBurrowed":true}));
    aim[PROGRAM] = json!({
        "selection":{"kind":"unit","unitKind":"avatar","relation":"nearby"},
        "effects":[draw_spell()]
    });
    let mut session = opened(
        &["aim", "legacy", "plain"],
        &json!({"aim": aim, "legacy": minion(&json!({"diesAtEndOfControllerTurn":true}))}),
    );
    summon(&mut session, "aim");
    let legacy = summon(&mut session, "legacy");
    let receipt = end_turn(&mut session);
    assert!(position(&receipt, "minion-died") < position(&receipt, "turn-ended"));
    assert!(unit(&session, &legacy).is_none());
    assert!(!types(&receipt).contains(&"spell-drawn"));
    checkpoint(&mut session);
}

#[test]
fn declined_program_has_nothing_left_to_resolve() {
    let mut session = opened(
        &["disabler", "aim", "plain"],
        &json!({
            "disabler": programmed(&json!([disable_others_here()])),
            "aim": targeting("nearby", true),
        }),
    );
    let disabler = summon(&mut session, "disabler");
    let aim = summon(&mut session, "aim");
    end_turn(&mut session);
    order_first(&mut session, &disabler);
    let (_, receipt) = act(&mut session, |d| {
        d["kind"] == "choose-ability" && d["sourceInstanceId"] == aim && d["target"].is_null()
    });
    assert!(types(&receipt).contains(&"minion-disabled"));
    assert!(types(&receipt).contains(&"turn-ended"));
    assert!(!types(&receipt).contains(&"spell-drawn"));
}

#[test]
fn departed_source_of_a_site_token_program_is_ignored() {
    for destination in [
        json!({"choose-site":{"area":"realm","controller":"any"}}),
        json!({"each-site":{"area":"realm","controller":"any"}}),
    ] {
        let mut token = minion(&json!({}));
        token["token"] = json!(true);
        let mut session = opened(
            &["exile", "maker", "plain"],
            &json!({
                "exile": programmed(&json!([{"op":"banish",
                    "recipients":{"query":{"area":"source","excludeSource":true,"kind":"minion"}}}])),
                "maker": programmed(&json!([{"op":"summon-token","token":"token","count":1,
                    "destination":destination}])),
                "token": token,
            }),
        );
        let exile = summon(&mut session, "exile");
        let maker = summon(&mut session, "maker");
        end_turn(&mut session);
        let receipt = order_first(&mut session, &exile);
        assert!(unit(&session, &maker).is_none());
        assert!(types(&receipt).contains(&"turn-ended"));
        assert!(!types(&receipt).contains(&"minion-summoned"));
    }
}

#[test]
fn choices_inside_a_program_suspend_the_end_phase() {
    let mut session = opened(
        &["choose", "draw", "plain"],
        &json!({
            "choose": programmed(&json!([
                {"op":"choose-unit","relation":"adjacent","kind":"minion","excludeSource":true},
                {"op":"damage","amount":1,"recipients":"chosen"}])),
            "draw": programmed(&json!([draw_spell()])),
        }),
    );
    let choose = summon(&mut session, "choose");
    let draw = summon(&mut session, "draw");
    end_turn(&mut session);
    let receipt = order_first(&mut session, &choose);
    assert!(!types(&receipt).contains(&"spell-drawn"));
    assert_eq!(state(&session)["phase"], "ability-choice");
    checkpoint(&mut session);
    let (_, receipt) = act(&mut session, |d| {
        d["kind"] == "choose-ability" && d["target"]["instanceId"] == draw
    });
    assert!(position(&receipt, "end-turn-damage-allocated") < position(&receipt, "spell-drawn"));
    assert_eq!(state(&session)["phase"], "draw");
    checkpoint(&mut session);
}

#[test]
fn deck_loss_inside_a_program_ends_the_game_without_a_turn_transition() {
    let mut session = opened(
        &["draw", "plain", "plain"],
        &json!({"draw": programmed(&json!([{"op":"draw","zone":"spellbook","count":4}]))}),
    );
    summon(&mut session, "draw");
    let receipt = end_turn(&mut session);
    assert_eq!(types(&receipt).last(), Some(&"game-ended"));
    assert!(!types(&receipt).contains(&"turn-ended"));
    assert_eq!(state(&session)["phase"], "terminal");
    assert!(state(&session).get("endTurnPrograms").is_none());
    assert!(session.verify_replay().unwrap());
}

fn disable_others_here() -> Value {
    json!({"op":"disable","duration":"until-your-next-turn",
        "recipients":{"query":{"area":"source","excludeSource":true,"kind":"minion"}}})
}

#[test]
fn disabled_source_does_not_trigger() {
    let mut disabler = minion(&json!({}));
    disabler["genesisProgram"] = json!({"effects":[disable_others_here()]});
    let mut session = opened(
        &["draw", "disabler", "plain"],
        &json!({"draw": programmed(&json!([draw_spell()])), "disabler": disabler}),
    );
    summon(&mut session, "draw");
    summon(&mut session, "disabler");
    let receipt = end_turn(&mut session);
    assert!(types(&receipt).contains(&"turn-ended"));
    assert!(!types(&receipt).contains(&"spell-drawn"));
}

#[test]
fn waiting_program_whose_source_lost_its_ability_fails_closed() {
    let mut session = opened(
        &["disabler", "draw", "plain"],
        &json!({
            "disabler": programmed(&json!([disable_others_here()])),
            "draw": programmed(&json!([draw_spell()])),
        }),
    );
    let disabler = summon(&mut session, "disabler");
    summon(&mut session, "draw");
    end_turn(&mut session);
    unsupported(
        &mut session,
        |d| d["kind"] == "order-triggers" && d["sourceInstanceId"] == disabler,
        "lost its ability or changed controller",
    );
}

#[test]
fn trigger_gained_during_the_end_phase_fails_closed() {
    for token in [
        programmed(&json!([draw_spell()])),
        minion(&json!({"diesAtEndOfControllerTurn":true})),
    ] {
        let mut token = token;
        token["token"] = json!(true);
        let mut session = opened(
            &["maker", "plain", "plain"],
            &json!({
                "maker": programmed(&json!([
                    make_token()])),
                "token": token,
            }),
        );
        summon(&mut session, "maker");
        unsupported(
            &mut session,
            |d| d["kind"] == "end-turn",
            "gained during the end phase",
        );
    }
}

fn make_token() -> Value {
    json!({"op":"summon-token","token":"token","count":1,"destination":"source"})
}

#[test]
fn trigger_gained_and_lost_again_during_the_end_phase_fails_closed() {
    let cases = [
        json!([make_token(), damage_others_here(1)]),
        json!([make_token(), disable_others_here()]),
        json!([make_token(), {"op":"banish",
            "recipients":{"query":{"area":"source","excludeSource":true,"kind":"minion"}}}]),
        json!([make_token(), {"op":"draw","zone":"spellbook","count":4}]),
    ];
    for token in [
        programmed(&json!([draw_spell()])),
        minion(&json!({"diesAtEndOfControllerTurn":true})),
        minion(&json!({"atEndOfControllerTurnControllerGainsLife":1})),
    ] {
        let mut token = token;
        token["token"] = json!(true);
        token["defense"] = json!(1);
        for effects in &cases {
            let mut session = opened(
                &["maker", "plain", "plain"],
                &json!({"maker": programmed(effects), "token": token}),
            );
            summon(&mut session, "maker");
            unsupported(
                &mut session,
                |d| d["kind"] == "end-turn",
                "gained during the end phase",
            );
        }
        // The same loss caused by the next program in the batch.
        let mut session = opened(
            &["maker", "pulse", "plain"],
            &json!({
                "maker": programmed(&json!([make_token()])),
                "pulse": programmed(&json!([damage_others_here(1)])),
                "token": token,
            }),
        );
        let maker = summon(&mut session, "maker");
        summon(&mut session, "pulse");
        end_turn(&mut session);
        unsupported(
            &mut session,
            |d| d["kind"] == "order-triggers" && d["sourceInstanceId"] == maker,
            "gained during the end phase",
        );
    }
}

#[test]
fn token_without_an_end_of_turn_trigger_may_come_and_go() {
    let mut token = minion(&json!({"defense":1}));
    token["token"] = json!(true);
    let mut session = opened(
        &["maker", "plain", "plain"],
        &json!({
            "maker": programmed(&json!([make_token(), damage_others_here(1)])),
            "token": token,
        }),
    );
    summon(&mut session, "maker");
    let receipt = end_turn(&mut session);
    assert!(position(&receipt, "minion-died") < position(&receipt, "turn-ended"));
    checkpoint(&mut session);
}

#[test]
fn late_program_counts_only_while_it_has_a_legal_target() {
    for (kind, usable) in [("avatar", false), ("minion", true)] {
        let mut token = minion(&json!({"burrowing":true, "token":true}));
        token[PROGRAM] = json!({
            "selection":{"kind":"unit","unitKind":kind,"relation":"nearby"},
            "effects":[draw_spell()]
        });
        let mut maker = programmed(&json!([make_token()]));
        maker["burrowing"] = json!(true);
        maker["mustBeCastBurrowed"] = json!(true);
        let mut session = opened(
            &["maker", "plain", "plain"],
            &json!({"maker": maker, "token": token}),
        );
        summon(&mut session, "maker");
        if usable {
            unsupported(
                &mut session,
                |d| d["kind"] == "end-turn",
                "gained during the end phase",
            );
        } else {
            let receipt = end_turn(&mut session);
            let summoned = position(&receipt, "minion-summoned");
            assert_eq!(receipt.events[summoned].payload["region"], "underground");
            assert!(summoned < position(&receipt, "turn-ended"));
            assert!(!types(&receipt).contains(&"spell-drawn"));
            checkpoint(&mut session);
        }
    }
}

#[test]
fn uncompiled_artifact_trigger_beside_a_program_fails_closed() {
    let zero = json!({"air":0,"earth":0,"fire":0,"water":0});
    for fact in [
        json!({"atEndOfEachTurnSiteControllerLosesLife":1}),
        json!({"atEndOfControllerTurnUntapNearbyAllies":true}),
    ] {
        let mut artifact = json!({"cardType":"artifact","manaCost":0,"thresholds":zero});
        for (key, value) in fact.as_object().unwrap() {
            artifact[key] = value.clone();
        }
        let mut session = opened(
            &["draw", "relic", "plain"],
            &json!({"draw": programmed(&json!([draw_spell()])), "relic": artifact}),
        );
        summon(&mut session, "draw");
        act(&mut session, |d| {
            d["kind"] == "cast-artifact" && d["cardId"] == "relic"
        });
        unsupported(
            &mut session,
            |d| d["kind"] == "end-turn",
            "uncompiled end-of-turn trigger",
        );
    }
}

#[test]
fn arriving_tokens_take_all_their_equipment_before_anything_settles() {
    let gear = json!({"cardType":"artifact","manaCost":null,"token":true,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0},"grantsBearerPower":2});
    for (count, carried) in [(2, json!(["gear"])), (1, json!(["gear", "gear"]))] {
        let mut token = minion(&json!({"token":true,"manaCost":null,"deathriteDrawSite":true}));
        token["entersCarrying"] = carried;
        let mut maker = programmed(&json!([
            {"op":"summon-token","token":"token","count":count,"destination":"source"}]));
        maker["burrowing"] = json!(true);
        maker["mustBeCastBurrowed"] = json!(true);
        let mut session = opened(
            &["maker", "plain", "plain"],
            &json!({"maker": maker, "token": token, "gear": gear}),
        );
        summon(&mut session, "maker");
        let mut receipt = end_turn(&mut session);
        if count == 2 {
            assert_eq!(state(&session)["phase"], "trigger-order");
        }
        let kinds = types(&receipt);
        let gear_count = kinds.iter().filter(|kind| **kind == "artifact-conjured");
        assert_eq!(gear_count.count(), 2, "{kinds:?}");
        assert!(!kinds.contains(&"minion-died") || count == 1);
        checkpoint(&mut session);
        if count == 2 {
            receipt = act(&mut session, |d| d["kind"] == "order-triggers").1;
        }
        let kinds = types(&receipt);
        let died = kinds.iter().filter(|kind| **kind == "minion-died").count();
        assert_eq!(died, count, "tokens without Burrowing die underground");
        assert_eq!(state(&session)["phase"], "draw");
        checkpoint(&mut session);
    }
}

#[test]
fn site_artifact_on_rubble_does_not_compete_with_a_program() {
    let zero = json!({"air":0,"earth":0,"fire":0,"water":0});
    let mut session = opened(
        &["draw", "relic", "demolish"],
        &json!({
            "draw": programmed(&json!([draw_spell()])),
            "relic": {"cardType":"artifact","manaCost":0,"thresholds":zero,
                "atEndOfEachTurnSiteControllerLosesLife":1},
            "demolish": {"cardType":"magic","manaCost":0,"thresholds":zero,
                "destroyTargetSite":true},
        }),
    );
    summon(&mut session, "draw");
    act(&mut session, |d| {
        d["kind"] == "cast-artifact" && d["cardId"] == "relic"
    });
    act(&mut session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == "demolish"
    });
    let receipt = end_turn(&mut session);
    assert!(position(&receipt, "spell-drawn") < position(&receipt, "turn-ended"));
    assert!(!types(&receipt).contains(&"end-turn-site-life-loss-triggered"));
    checkpoint(&mut session);
}

#[test]
fn uncompiled_end_of_turn_trigger_beside_a_program_fails_closed() {
    for extra in [
        json!({"atEndOfControllerTurnControllerGainsLife":1}),
        json!({"atEndOfControllerTurnControllerLosesLife":1}),
        json!({"atEndOfControllerTurnDamageEachOtherUnitHere":1}),
        json!({"diesAtEndOfControllerTurn":true}),
        json!({"gainsStealthAtEndOfTurn":true}),
        json!({"untapsAtEndOfControllerTurn":true}),
    ] {
        let mut session = opened(
            &["draw", "legacy", "plain"],
            &json!({"draw": programmed(&json!([draw_spell()])), "legacy": minion(&extra)}),
        );
        summon(&mut session, "draw");
        summon(&mut session, "legacy");
        unsupported(
            &mut session,
            |d| d["kind"] == "end-turn",
            "uncompiled end-of-turn trigger",
        );
    }
}

#[test]
fn admission_rejects_mixed_malformed_and_unsupported_programs() {
    let rejected = |card: Value, expected: &str| {
        let encoded = manifest(1, &["bad", "plain", "plain"], &json!({"bad": card}));
        let error = Game::from_manifest_json(&encoded)
            .expect_err("malformed end-of-turn program admitted")
            .to_string();
        assert!(error.contains(expected), "{error}");
    };
    for field in [
        json!({"atEndOfControllerTurnControllerGainsLife":1}),
        json!({"atEndOfControllerTurnControllerLosesLife":1}),
        json!({"atEndOfControllerTurnDamageEachOtherUnitHere":1}),
        json!({"diesAtEndOfControllerTurn":true}),
        json!({"gainsStealthAtEndOfTurn":true}),
        json!({"gainsStealthAtEndOfTurnIfNoEnemiesNearby":true}),
        json!({"untapsAtEndOfControllerTurn":true}),
    ] {
        let mut card = minion(&field);
        card[PROGRAM] = json!({"effects":[draw_spell()]});
        rejected(card, "cannot be mixed with legacy end-of-turn effects");
    }
    let mut unknown = programmed(&json!([draw_spell()]));
    unknown[PROGRAM]["each"] = json!(true);
    rejected(unknown, "unknown field");
    rejected(
        programmed(&json!([])),
        "effects must contain 1-64 operations",
    );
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
