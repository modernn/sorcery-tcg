//! Deathrite programs that pause, or start, while something else is already waiting: an open
//! Genesis choice or trigger order, a Magic still completing, and the end-of-turn Auras.
//! Every fixture definition is synthetic.

use serde_json::{Value, json};
use sorcery_engine::canonical::{canonical_json, identity_hash};
use sorcery_engine::checkpoint::{create_game_checkpoint, resume_game_checkpoint};
use sorcery_engine::contract::ActionRequest;
use sorcery_engine::session::{Session, StepResult};

fn with(mut base: Value, extra: &Value) -> Value {
    base.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    base
}

fn minion(extra: &Value) -> Value {
    with(
        json!({"cardType":"minion","attack":1,"defense":1,"manaCost":0,
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0},"summonToAnySite":true}),
        extra,
    )
}

fn spell(kind: &str, extra: &Value) -> Value {
    with(
        json!({"cardType":kind,"manaCost":0,
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0}}),
        extra,
    )
}

/// Wounds every minion for one.
fn area() -> Value {
    spell(
        "magic",
        &json!({"effectProgram":{"effects":[{"op":"damage","amount":1,
            "recipients":{"query":{"area":{"realm":{}},"kind":"minion"}}}]}}),
    )
}

fn draws_site() -> Value {
    minion(&json!({"deathriteDrawSite":true}))
}

fn draws_either() -> Value {
    minion(&json!({"deathriteProgram":{"effects":[{"op":"draw-card"}]}}))
}

/// Keeps nearby allies alive until it leaves or loses its abilities.
fn provider() -> Value {
    minion(&json!({"defense":5,"otherNearbyAlliesPowerBonus":1}))
}

fn steal() -> Value {
    spell(
        "magic",
        &json!({"gainControlOfTargetEnemyMinionUntilStealthLost":true}),
    )
}

type Events = Vec<(String, Value)>;

/// Runs `play` on the first seed whose shuffles allow every step of it.
fn scenario<T>(
    cards: &[(&str, Value)],
    north: &[&str],
    south: &[&str],
    life: u8,
    play: impl Fn(&mut Session) -> Option<T>,
) -> T {
    (1..600)
        .find_map(|seed| {
            let mut value = json!({
                "schemaVersion":1,"engineVersion":"sorcery-core-v1","firstSeat":"north","seed":seed,
                "authority":{"mode":"synthetic","revisionId":"synthetic-deathrite-interruption-v1",
                    "contentHash":identity_hash(&json!({"fixture":"deathrite-interruption"})).unwrap()},
                "cards":{"site":{"cardType":"site","elements":["earth"]},
                    "avatar":{"cardType":"avatar","attack":1,"defense":1,"life":life,"drawSpell":false}},
                "decks":{
                    "north":{"avatar":"avatar","atlas":vec!["site";10],"spellbook":north},
                    "south":{"avatar":"avatar","atlas":vec!["site";10],"spellbook":south}}});
            for (id, facts) in cards {
                value["cards"][*id] = facts.clone();
            }
            value["manifestId"] = json!(identity_hash(&value).unwrap());
            let mut session = Session::new(&canonical_json(&value).unwrap()).unwrap();
            for _ in 0..2 {
                act(&mut session, |d| {
                    d["kind"] == "mulligan"
                        && d["atlasOrder"] == json!([])
                        && d["spellbookOrder"] == json!([])
                })?;
            }
            play(&mut session)
        })
        .expect("a seed that deals the scenario")
}

fn state(session: &Session) -> Value {
    session.replay_value().unwrap()["state"].clone()
}

fn act(session: &mut Session, predicate: impl Fn(&Value) -> bool) -> Option<(Value, Events)> {
    act_with_draws(session, predicate).map(|(descriptor, events, _)| (descriptor, events))
}

/// Also returns the purpose of every random draw the receipt records.
fn act_with_draws(
    session: &mut Session,
    predicate: impl Fn(&Value) -> bool,
) -> Option<(Value, Events, Vec<Value>)> {
    let action = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| predicate(&action.descriptor))?;
    let descriptor = action.descriptor;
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
    let draws = receipt
        .random_draws
        .iter()
        .map(|draw| draw["purpose"].clone())
        .collect();
    Some((descriptor, events, draws))
}

fn site(session: &mut Session, cell: &str) -> Option<()> {
    act(session, |d| d["kind"] == "play-site" && d["cell"] == cell).map(|_| ())
}

fn summon(session: &mut Session, card: &str, cell: &str) -> Option<Value> {
    act(session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == card && d["cell"] == cell
    })
    .map(|(descriptor, _)| descriptor["cardInstanceId"].clone())
}

fn cast(session: &mut Session, card: &str) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card
    })
    .map(|(_, events)| events)
}

fn cast_at(session: &mut Session, card: &str, target: &Value) -> Option<Events> {
    act(session, |d| {
        d["cardId"] == card && d["target"]["instanceId"] == *target
    })
    .map(|(_, events)| events)
}

fn draw(session: &mut Session, zone: &str) -> Option<()> {
    act(session, |d| d["kind"] == "draw" && d["zone"] == zone).map(|_| ())
}

fn pass(session: &mut Session, zone: &str) -> Option<()> {
    act(session, |d| d["kind"] == "end-turn")?;
    draw(session, zone)
}

fn choose_site_draw(session: &mut Session) -> Events {
    act(session, |d| {
        d["kind"] == "choose-ability-draw" && d["zone"] == "atlas"
    })
    .expect("the Deathrite's choice is offered")
    .1
}

fn checkpoint(session: &mut Session) {
    let before = session.replay_value().unwrap();
    *session = resume_game_checkpoint(&create_game_checkpoint(session).unwrap()).unwrap();
    assert_eq!(before, session.replay_value().unwrap());
    assert!(session.verify_replay().unwrap());
}

/// Asserts that each kind occurs, in this order.
fn assert_order(events: &Events, kinds: &[&str]) {
    let mut rest = events.iter();
    for kind in kinds {
        assert!(
            rest.any(|(event, _)| event == kind),
            "{kind} out of order in {:?}",
            events.iter().map(|(kind, _)| kind).collect::<Vec<_>>()
        );
    }
}

fn has(events: &Events, kind: &str) -> bool {
    events.iter().any(|(event, _)| event == kind)
}

fn assert_settled(session: &Session) {
    let after = state(session);
    for pending in [
        "pendingDeathrites",
        "pendingAbilityChoice",
        "pendingTriggerOrder",
    ] {
        assert!(after.get(pending).is_none(), "{pending} left behind");
    }
    assert!(
        after["realm"]["units"]
            .as_array()
            .unwrap()
            .iter()
            .all(|unit| unit.get("deathMarked").is_none()),
        "no dying minion is stranded"
    );
}

/// North's wounded `dying` minion lives on a stolen provider's power bonus. South then holds a
/// way to strip the provider's Stealth, which ends the control and kills it.
fn stolen_provider(session: &mut Session, provider_cell: &str) -> Option<()> {
    site(session, "C4")?;
    pass(session, "atlas")?;
    site(session, "C1")?;
    let provider = summon(session, "provider", provider_cell)?;
    pass(session, "spellbook")?;
    summon(session, "dying", provider_cell)?;
    cast_at(session, "steal", &provider)?;
    pass(session, "spellbook")?;
    cast(session, "area").map(|_| ())
}

#[test]
fn deathrite_resolves_while_an_outer_genesis_choice_stays_open() {
    let hound = minion(
        &json!({"defense":5,"nearbyEnemiesPermanentlyLoseStealth":true,
        "genesisProgram":{"effects":[
            {"op":"choose-unit","relation":"anywhere","kind":"minion"},
            {"op":"untap","recipients":"chosen"},
            {"op":"draw","zone":"atlas","count":1}]}}),
    );
    for (dying, asks) in [(draws_site(), false), (draws_either(), true)] {
        scenario(
            &[
                ("dying", dying),
                ("provider", provider()),
                ("steal", steal()),
                ("hound", hound.clone()),
                ("area", area()),
            ],
            &["dying", "steal", "dying", "steal"],
            &["provider", "hound", "area", "provider", "hound"],
            20,
            |session| {
                stolen_provider(session, "C4")?;
                let (summoned, mut events) = act(session, |d| {
                    d["kind"] == "summon-minion" && d["cardId"] == "hound" && d["cell"] == "C4"
                })?;
                checkpoint(session);
                if asks {
                    let paused = state(session);
                    assert_eq!(paused["decisionSeat"], "north");
                    assert_eq!(
                        paused["pendingAbilityChoice"]["frame"]["entry"],
                        "deathrite"
                    );
                    assert_eq!(
                        paused["pendingAbilityChoice"]["interrupted"]["frame"]["entry"],
                        "genesis"
                    );
                    assert!(!has(&events, "minion-died"));
                    events = choose_site_draw(session);
                    checkpoint(session);
                }
                assert_order(&events, &["site-drawn", "minion-died"]);
                let resumed = state(session);
                assert_eq!(resumed["phase"], "ability-choice");
                assert_eq!(resumed["decisionSeat"], "south");
                assert!(resumed.get("pendingDeathrites").is_none());
                let source = &summoned["cardInstanceId"];
                let (_, events) = act(session, |d| {
                    d["kind"] == "choose-ability" && d["sourceInstanceId"] == *source
                })
                .expect("the Genesis choice is still offered");
                assert!(
                    events.iter().any(|(kind, payload)| kind == "site-drawn"
                        && payload["sourceInstanceId"] == *source),
                    "Genesis finishes its own steps"
                );
                assert_eq!(state(session)["phase"], "main");
                assert_settled(session);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn deathrite_is_not_lost_behind_an_open_genesis_order() {
    let token = minion(&json!({"token":true,"defense":5,"manaCost":null,
        "nearbyEnemiesPermanentlyLoseStealth":true,
        "genesisProgram":{"effects":[{"op":"draw","zone":"atlas","count":1}]}}));
    let maker = spell(
        "magic",
        &json!({"effectProgram":{"effects":[
            {"op":"summon-token","token":"token","count":2,"destination":"source"}]}}),
    );
    for (dying, asks) in [(draws_site(), false), (draws_either(), true)] {
        scenario(
            &[
                ("dying", dying),
                ("provider", provider()),
                ("steal", steal()),
                ("token", token.clone()),
                ("maker", maker.clone()),
                ("area", area()),
            ],
            &["dying", "steal", "dying", "steal"],
            &["provider", "maker", "area", "provider", "maker"],
            20,
            |session| {
                stolen_provider(session, "C1")?;
                let mut events = cast(session, "maker")?;
                checkpoint(session);
                assert!(!has(&events, "magic-resolved"));
                if asks {
                    events = choose_site_draw(session);
                    checkpoint(session);
                }
                assert_order(&events, &["site-drawn", "minion-died"]);
                assert_eq!(state(session)["phase"], "trigger-order");
                let (_, events) = act(session, |d| d["kind"] == "order-triggers").unwrap();
                assert_order(&events, &["site-drawn", "site-drawn", "magic-resolved"]);
                assert_settled(session);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn magic_completes_after_the_choice_its_late_deaths_opened() {
    let silence = spell(
        "magic",
        &json!({"silenceAndTapNearbyMinionThenMayDrawSpell":true}),
    );
    for (dying, asks) in [(draws_site(), false), (draws_either(), true)] {
        scenario(
            &[
                ("dying", dying),
                ("provider", provider()),
                ("silence", silence.clone()),
                ("area", area()),
            ],
            &["dying", "provider", "silence", "area", "area"],
            &["dying", "dying", "dying", "dying"],
            20,
            |session| {
                site(session, "C4")?;
                let provider = summon(session, "provider", "C4")?;
                summon(session, "dying", "C4")?;
                pass(session, "atlas")?;
                site(session, "C1")?;
                pass(session, "spellbook")?;
                site(session, "C3")?;
                cast(session, "area")?;
                let mut events = cast_at(session, "silence", &provider)?;
                if asks {
                    assert!(!has(&events, "magic-resolved"));
                    checkpoint(session);
                    events = choose_site_draw(session);
                }
                assert_order(&events, &["site-drawn", "minion-died", "magic-resolved"]);
                assert_settled(session);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn end_turn_aura_move_waits_for_the_deathrite_choice() {
    let aura = spell(
        "aura",
        &json!({"atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep":3}),
    );
    for (dying, asks) in [(draws_site(), false), (draws_either(), true)] {
        scenario(
            &[("dying", dying), ("aura", aura.clone())],
            &["dying", "aura", "dying", "aura"],
            &["dying", "aura", "dying"],
            20,
            |session| {
                site(session, "C4")?;
                let id = summon(session, "dying", "C4")?;
                act(session, |d| {
                    d["kind"] == "cast-aura" && d["cells"] == json!(["B3", "B4", "C3", "C4"])
                })?;
                let (_, mut events) = act(session, |d| d["kind"] == "end-turn")?;
                events.iter().find(|(kind, payload)| {
                    kind == "aura-end-turn-damage-allocated" && payload["targetInstanceId"] == id
                })?;
                checkpoint(session);
                if asks {
                    assert_eq!(state(session)["phase"], "ability-choice");
                    events = choose_site_draw(session);
                }
                assert_order(&events, &["site-drawn", "minion-died"]);
                assert_eq!(state(session)["phase"], "end-turn-aura");
                checkpoint(session);
                let (_, events) =
                    act(session, |d| d["kind"] == "resolve-end-turn-aura-move").unwrap();
                assert!(has(&events, "turn-ended"));
                assert_settled(session);
                Some(())
            },
        );
    }
}

#[test]
fn wandering_aura_dispels_at_a_dead_end_only_after_the_deathrite_choice() {
    let aura = spell(
        "aura",
        &json!({"atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent":3}),
    );
    for (dying, asks) in [(draws_site(), false), (draws_either(), true)] {
        scenario(
            &[("dying", dying), ("aura", aura.clone())],
            &["dying", "aura", "dying", "aura"],
            &["dying", "dying", "dying"],
            20,
            |session| {
                let end_and_move = |session: &mut Session, cell: &str| {
                    act(session, |d| d["kind"] == "end-turn")?;
                    act(session, |d| {
                        d["kind"] == "resolve-end-turn-aura-move" && d["cells"] == json!([cell])
                    })?;
                    draw(session, "atlas")
                };
                site(session, "C4")?;
                pass(session, "atlas")?;
                site(session, "C1")?;
                pass(session, "atlas")?;
                site(session, "B4")?;
                act(session, |d| {
                    d["kind"] == "cast-aura" && d["cells"] == json!(["B4"])
                })?;
                end_and_move(session, "B3")?;
                site(session, "C2")?;
                end_and_move(session, "A3")?;
                site(session, "A4")?;
                summon(session, "dying", "A4")?;
                end_and_move(session, "A4")?;
                let (_, mut events) = act(session, |d| d["kind"] == "end-turn")?;
                if asks {
                    assert!(!has(&events, "aura-dispelled") && !has(&events, "turn-ended"));
                    checkpoint(session);
                    events = choose_site_draw(session);
                }
                assert_order(
                    &events,
                    &["site-drawn", "minion-died", "aura-dispelled", "turn-ended"],
                );
                assert_settled(session);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn chosen_avatar_can_receive_the_death_blow() {
    let chooser = minion(&json!({"deathriteProgram":{"effects":[
        {"op":"choose-unit","relation":"anywhere"},
        {"op":"damage","amount":2,"recipients":"chosen"}]}}));
    scenario(
        &[("chooser", chooser), ("area", area())],
        &["chooser", "area", "chooser", "area"],
        &["chooser", "chooser", "chooser"],
        1,
        |session| {
            let strike = |session: &mut Session| {
                act(session, |d| {
                    d["kind"] == "choose-ability"
                        && d["target"]["kind"] == "avatar"
                        && d["target"]["seat"] == "south"
                })
            };
            site(session, "C4")?;
            summon(session, "chooser", "C4")?;
            cast(session, "area")?;
            strike(session)?;
            pass(session, "atlas")?;
            site(session, "C1")?;
            pass(session, "spellbook")?;
            site(session, "C3")?;
            summon(session, "chooser", "C4")?;
            cast(session, "area")?;
            let (_, events) = strike(session)?;
            assert!(has(&events, "game-ended"));
            let after = state(session);
            assert_eq!(after["terminal"]["reason"], "avatar_defeated");
            assert_eq!(after["terminal"]["winner"], "north");
            assert!(session.verify_replay().unwrap());
            Some(())
        },
    );
}

/// Deaths that finish without a decision still hand their receipt the Aura's random draw.
#[test]
fn end_turn_deaths_keep_the_random_draw_of_the_aura_behind_them() {
    let aura = spell(
        "aura",
        &json!({"atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep":3}),
    );
    for facts in [
        json!({"defense":9,"atEndOfControllerTurnDamageEachOtherUnitHere":1}),
        json!({"defense":9,"diesAtEndOfControllerTurn":true}),
    ] {
        scenario(
            &[
                ("dying", draws_site()),
                ("ender", minion(&facts)),
                ("aura", aura.clone()),
            ],
            &["dying", "ender", "aura", "aura"],
            &["dying", "ender", "aura"],
            20,
            |session| {
                site(session, "C4")?;
                summon(session, "dying", "C4")?;
                summon(session, "ender", "C4")?;
                act(session, |d| {
                    d["kind"] == "cast-aura" && d["cells"] == json!(["B3", "B4", "C3", "C4"])
                })?;
                let (_, events, draws) = act_with_draws(session, |d| d["kind"] == "end-turn")?;
                assert_order(&events, &["minion-died", "aura-end-turn-damage-allocated"]);
                assert_eq!(draws, ["aura_end_turn_random_unit_at_affected_sites"]);
                checkpoint(session);
                Some(())
            },
        );
    }
}

/// Declining one Aura's move leads straight into the next Aura's random target.
#[test]
fn aura_move_receipt_keeps_the_next_auras_random_draw() {
    let aura = spell(
        "aura",
        &json!({"atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep":3}),
    );
    scenario(
        &[("body", minion(&json!({"defense":9}))), ("aura", aura)],
        &["body", "aura", "aura", "aura"],
        &["body", "body", "body"],
        20,
        |session| {
            site(session, "C4")?;
            summon(session, "body", "C4")?;
            for _ in 0..2 {
                act(session, |d| {
                    d["kind"] == "cast-aura" && d["cells"] == json!(["B3", "B4", "C3", "C4"])
                })?;
            }
            act(session, |d| d["kind"] == "end-turn")?;
            let (_, events, draws) = act_with_draws(session, |d| {
                d["kind"] == "resolve-end-turn-aura-move" && d["cells"].is_null()
            })?;
            assert_order(
                &events,
                &["aura-move-declined", "aura-end-turn-damage-allocated"],
            );
            assert_eq!(draws, ["aura_end_turn_random_unit_at_affected_sites"]);
            checkpoint(session);
            Some(())
        },
    );
}

fn token(extra: &Value) -> Value {
    with(
        minion(&json!({"token":true,"manaCost":null,"summonToAnySite":false})),
        extra,
    )
}

/// One token where the minion died.
fn token_maker(extra: &Value) -> Value {
    with(
        minion(&json!({"deathriteProgram":{"effects":[
            {"op":"summon-token","token":"token","count":1,"destination":"source"}]}})),
        extra,
    )
}

fn units(session: &Session, card: &str) -> Vec<Value> {
    state(session)["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|unit| unit["cardId"] == card || unit["card"]["cardId"] == card)
        .cloned()
        .collect()
}

#[test]
fn token_enters_before_the_dead_leave_and_survives_them() {
    scenario(
        &[
            ("maker", token_maker(&json!({}))),
            ("token", token(&json!({}))),
            ("dying", draws_site()),
            ("area", area()),
        ],
        &["maker", "dying", "area", "area"],
        &["dying", "dying", "dying"],
        20,
        |session| {
            site(session, "C4")?;
            let maker = summon(session, "maker", "C4")?;
            summon(session, "dying", "C4")?;
            let events = cast(session, "area")?;
            assert!(!has(&events, "minion-died"));
            checkpoint(session);
            let (_, events) = act(session, |d| {
                d["kind"] == "order-triggers" && d.to_string().contains(maker.as_str().unwrap())
            })?;
            assert_order(&events, &["minion-summoned", "minion-died", "minion-died"]);
            assert_eq!(events.iter().filter(|(k, _)| k == "minion-died").count(), 2);
            let tokens = units(session, "token");
            assert_eq!(tokens.len(), 1);
            assert_eq!(tokens[0]["location"], "C4");
            assert_eq!(tokens[0]["controller"], "north");
            assert_eq!(tokens[0]["damage"], 0);
            assert_settled(session);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn token_follows_the_controller_of_the_dying_minion() {
    scenario(
        &[
            ("maker", token_maker(&json!({}))),
            ("token", token(&json!({}))),
            ("steal", steal()),
            ("area", area()),
        ],
        &["steal", "area", "steal", "area"],
        &["maker", "maker", "maker"],
        20,
        |session| {
            site(session, "C4")?;
            pass(session, "atlas")?;
            site(session, "C1")?;
            let maker = summon(session, "maker", "C4")?;
            pass(session, "spellbook")?;
            cast_at(session, "steal", &maker)?;
            cast(session, "area")?;
            let tokens = units(session, "token");
            assert_eq!(tokens.len(), 1);
            assert_eq!(tokens[0]["controller"], "north");
            checkpoint(session);
            Some(())
        },
    );
}

/// The token cannot live underground: it dies on arrival, its own Deathrite goes ahead of the one
/// already waiting, and its body leaves with the others.
#[test]
fn token_that_cannot_survive_joins_the_same_death_chain() {
    let bury = spell(
        "magic",
        &json!({"burrowAllMinionsAndArtifactsAtTargetLandSite":true}),
    );
    scenario(
        &[
            ("maker", token_maker(&json!({}))),
            (
                "token",
                token(&json!({"deathriteProgram":{"effects":[
                    {"op":"draw","zone":"spellbook","count":1}]}})),
            ),
            ("dying", draws_site()),
            ("bury", bury),
        ],
        &["maker", "dying", "bury", "bury"],
        &["dying", "dying", "dying"],
        20,
        |session| {
            site(session, "C4")?;
            let maker = summon(session, "maker", "C4")?;
            summon(session, "dying", "C4")?;
            cast(session, "bury")?;
            assert_eq!(state(session)["phase"], "trigger-order");
            checkpoint(session);
            let (_, events) = act(session, |d| {
                d["kind"] == "order-triggers" && d.to_string().contains(maker.as_str().unwrap())
            })?;
            assert_order(
                &events,
                &[
                    "minion-summoned",
                    "spell-drawn",
                    "site-drawn",
                    "minion-died",
                    "minion-died",
                    "minion-died",
                    "minion-banished",
                ],
            );
            assert_eq!(units(session, "token").len(), 0);
            assert_settled(session);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn token_makers_that_would_need_unsettled_timing_fail_to_load() {
    let load = |maker: &Value, token: &Value| {
        let mut value = json!({
            "schemaVersion":1,"engineVersion":"sorcery-core-v1","firstSeat":"north","seed":1,
            "authority":{"mode":"synthetic","revisionId":"synthetic-deathrite-token-v1",
                "contentHash":identity_hash(&json!({"fixture":"deathrite-token"})).unwrap()},
            "cards":{"site":{"cardType":"site","elements":["earth"]},
                "avatar":{"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false},
                "maker":maker,"token":token},
            "decks":{
                "north":{"avatar":"avatar","atlas":vec!["site";10],"spellbook":["maker","maker","maker"]},
                "south":{"avatar":"avatar","atlas":vec!["site";10],"spellbook":["maker","maker","maker"]}}});
        value["manifestId"] = json!(identity_hash(&value).unwrap());
        Session::new(&canonical_json(&value).unwrap())
            .map(|_| ())
            .map_err(|error| error.to_string())
    };
    let program = |effects: Value| minion(&json!({"deathriteProgram":{"effects":effects}}));
    let summon = json!({"op":"summon-token","token":"token","count":1,"destination":"source"});
    load(&program(json!([summon])), &token(&json!({}))).unwrap();
    for (maker, token, reason) in [
        (
            program(json!([summon, {"op":"draw","zone":"atlas","count":1}])),
            token(&json!({})),
            "shares a Deathrite program with other steps",
        ),
        (
            program(json!([{"op":"choose-location","relation":"nearby"},
                {"op":"summon-token","token":"token","count":1,"destination":"chosen-location"}])),
            token(&json!({})),
            "is unsupported",
        ),
        (
            program(json!([summon])),
            token(&json!({"genesisDrawSite":true})),
            "cannot have a Genesis",
        ),
    ] {
        let error = load(&maker, &token).unwrap_err();
        assert!(error.contains(reason), "{reason}: {error}");
    }
}

/// A large source offers each space it occupies. In the void, the arriving token is banished
/// straight away instead of waiting for the dead to leave.
#[test]
fn large_source_chooses_where_the_token_enters() {
    scenario(
        &[
            (
                "maker",
                token_maker(&json!({"occupiesSquareArea":2,"voidwalk":true})),
            ),
            ("token", token(&json!({}))),
            ("area", area()),
        ],
        &["maker", "area", "maker", "area"],
        &["maker", "maker", "maker"],
        20,
        |session| {
            site(session, "C4")?;
            act(session, |d| {
                d["kind"] == "summon-minion" && d["cardId"] == "maker"
            })?;
            let source = units(session, "maker").remove(0);
            let region = source["region"].as_str().unwrap_or("surface").to_owned();
            cast(session, "area")?;
            assert_eq!(state(session)["phase"], "ability-choice");
            assert_eq!(state(session)["decisionSeat"], "north");
            let offered = session
                .legal_actions()
                .unwrap()
                .iter()
                .filter(|action| action.descriptor["kind"] == "choose-ability-location")
                .count();
            assert_eq!(offered, 4, "{source}");
            checkpoint(session);
            let (chosen, events) =
                act(session, |d| d["kind"] == "choose-ability-location").unwrap();
            assert_eq!(chosen["location"]["region"], region);
            if region == "void" {
                assert_order(
                    &events,
                    &["minion-summoned", "minion-banished", "minion-died"],
                );
                assert_eq!(units(session, "token").len(), 0);
            } else {
                assert_eq!(
                    units(session, "token")[0]["location"],
                    chosen["location"]["cell"]
                );
            }
            assert_settled(session);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn token_can_belong_to_the_opponent_of_the_dying_minions_controller() {
    let maker = minion(&json!({"deathriteProgram":{"effects":[{"op":"summon-token",
        "token":"token","count":1,"destination":"source","controller":"opponent"}]}}));
    scenario(
        &[
            ("maker", maker),
            ("token", token(&json!({}))),
            ("area", area()),
        ],
        &["maker", "area", "maker", "area"],
        &["maker", "maker", "maker"],
        20,
        |session| {
            site(session, "C4")?;
            summon(session, "maker", "C4")?;
            let events = cast(session, "area")?;
            assert_order(&events, &["minion-summoned", "minion-died"]);
            let tokens = units(session, "token");
            assert_eq!(tokens.len(), 1);
            assert_eq!(tokens[0]["controller"], "south");
            assert_eq!(tokens[0]["location"], "C4");
            assert_settled(session);
            checkpoint(session);
            Some(())
        },
    );
}

/// One token on the source's own space and on each bordering one that exists in its region. They
/// enter together, before the dead leave.
#[test]
fn tokens_enter_together_on_every_adjacent_space() {
    let maker = minion(&json!({"deathriteProgram":{"effects":[{"op":"summon-token",
        "token":"token","count":1,"destination":"each-adjacent-to-source"}]}}));
    let around = |session: &Session| {
        let mut cells = units(session, "token")
            .iter()
            .map(|unit| unit["location"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        cells.sort();
        cells
    };
    scenario(
        &[
            ("maker", maker),
            ("token", token(&json!({}))),
            ("area", area()),
        ],
        &["maker", "area", "maker", "area", "area"],
        &["maker", "maker", "maker"],
        20,
        |session| {
            site(session, "C4")?;
            pass(session, "atlas")?;
            site(session, "C1")?;
            pass(session, "atlas")?;
            site(session, "C3")?;
            summon(session, "maker", "C4")?;
            let events = cast(session, "area")?;
            assert_order(
                &events,
                &["minion-summoned", "minion-summoned", "minion-died"],
            );
            assert_eq!(around(session), ["C3", "C4"]);
            assert_settled(session);
            checkpoint(session);
            Some(())
        },
    );
}

/// Tokens that all die on arrival trigger as one group, so their controller orders them ahead of
/// the Deathrite that was already waiting.
#[test]
fn tokens_that_die_together_are_ordered_as_one_group() {
    let maker = minion(&json!({"deathriteProgram":{"effects":[{"op":"summon-token",
        "token":"token","count":1,"destination":"each-adjacent-to-source"}]}}));
    let bury = spell(
        "magic",
        &json!({"burrowAllMinionsAndArtifactsAtTargetLandSite":true}),
    );
    scenario(
        &[
            ("maker", maker),
            (
                "token",
                token(&json!({"deathriteProgram":{"effects":[
                    {"op":"draw","zone":"spellbook","count":1}]}})),
            ),
            ("dying", draws_site()),
            ("bury", bury),
        ],
        &["maker", "dying", "bury", "maker", "dying", "bury"],
        &["dying", "dying", "dying"],
        20,
        |session| {
            site(session, "C4")?;
            pass(session, "atlas")?;
            site(session, "C1")?;
            pass(session, "atlas")?;
            site(session, "C3")?;
            let maker = summon(session, "maker", "C4")?;
            summon(session, "dying", "C4")?;
            act(session, |d| {
                d["cardId"] == "bury" && d.to_string().contains("\"C4\"")
            })?;
            if state(session)["phase"] != "trigger-order" {
                return None;
            }
            let (_, events) = act(session, |d| {
                d["kind"] == "order-triggers" && d.to_string().contains(maker.as_str().unwrap())
            })?;
            assert_order(&events, &["minion-summoned", "minion-summoned"]);
            assert!(!has(&events, "minion-died") && !has(&events, "site-drawn"));
            assert_eq!(state(session)["phase"], "trigger-order");
            checkpoint(session);
            let (_, events) = act(session, |d| d["kind"] == "order-triggers")?;
            assert_order(
                &events,
                &["spell-drawn", "spell-drawn", "site-drawn", "minion-died"],
            );
            assert_eq!(events.iter().filter(|(k, _)| k == "minion-died").count(), 4);
            assert_settled(session);
            checkpoint(session);
            Some(())
        },
    );
}
