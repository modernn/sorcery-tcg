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

/// The token's arrival ends the stolen control, so the wounded minion dies before the next
/// trigger resolves and before cleanup can remove its damage.
#[test]
fn end_of_turn_token_settles_the_death_it_causes_before_anything_else() {
    let hound = minion(&json!({"token":true,"defense":5,"manaCost":null,
        "nearbyEnemiesPermanentlyLoseStealth":true}));
    let maker = minion(
        &json!({"defense":5,"atEndOfControllerTurnProgram":{"effects":[
        {"op":"summon-token","token":"hound","count":1,"destination":"source"}]}}),
    );
    let drawer = minion(
        &json!({"defense":5,"atEndOfControllerTurnProgram":{"effects":[
        {"op":"draw","zone":"spellbook","count":1}]}}),
    );
    for (dying, asks) in [(draws_site(), false), (draws_either(), true)] {
        for drawer_is in [
            None,
            Some("another trigger"),
            Some("the maker"),
            Some("the token"),
            Some("no one"),
        ] {
            let batched = drawer_is == Some("another trigger");
            let mut maker = maker.clone();
            let mut hound = hound.clone();
            let draw = json!({"op":"draw","zone":"spellbook","count":1});
            if drawer_is == Some("the maker") {
                let effects = &mut maker["atEndOfControllerTurnProgram"]["effects"];
                effects.as_array_mut().unwrap().push(draw);
            } else if drawer_is == Some("the token") {
                hound["genesisProgram"] = json!({"effects":[draw]});
            } else if drawer_is == Some("no one") {
                // The token leaves its own side of the realm as soon as it can.
                hound["genesisProgram"] = json!({"effects":[{"op":"banish","recipients":
                    {"query":{"area":"source","kind":"minion","controller":"allied"}}}]});
            }
            scenario(
                &[
                    ("dying", dying.clone()),
                    ("provider", provider()),
                    ("steal", steal()),
                    ("hound", hound.clone()),
                    ("maker", maker.clone()),
                    ("drawer", drawer.clone()),
                    ("area", area()),
                ],
                &["dying", "steal", "dying", "steal"],
                &["provider", "maker", "area", "drawer", "maker", "drawer"],
                20,
                |session| {
                    stolen_provider(session, "C4")?;
                    let maker = summon(session, "maker", "C4")?;
                    if batched {
                        summon(session, "drawer", "C4")?;
                    }
                    let (_, mut events) = act(session, |d| d["kind"] == "end-turn")?;
                    if batched {
                        (_, events) = act(session, |d| {
                            d["kind"] == "order-triggers" && d["sourceInstanceId"] == maker
                        })
                        .unwrap();
                    }
                    assert!(has(&events, "stealth-lost"));
                    if asks {
                        assert_eq!(state(session)["phase"], "ability-choice");
                        assert_eq!(state(session)["decisionSeat"], "north");
                        assert!(!has(&events, "spell-drawn") && !has(&events, "turn-ended"));
                        checkpoint(session);
                        events = choose_site_draw(session);
                    }
                    assert_order(&events, &["site-drawn", "minion-died", "turn-ended"]);
                    if drawer_is == Some("no one") {
                        assert_order(&events, &["minion-died", "minion-banished", "turn-ended"]);
                    } else if drawer_is.is_some() {
                        assert_order(&events, &["minion-died", "spell-drawn", "turn-ended"]);
                    }
                    assert_eq!(state(session)["phase"], "draw");
                    assert_eq!(state(session)["activeSeat"], "north");
                    assert_settled(session);
                    checkpoint(session);
                    Some(())
                },
            );
        }
    }
}

/// A large token chooses where its equipment appears. It cannot survive underground, but nothing
/// settles until it has finished arriving.
#[test]
fn large_token_keeps_its_equipment_choice_before_it_dies_underground() {
    let mut gear = spell("artifact", &json!({"token":true,"grantsBearerPower":2}));
    gear["manaCost"] = Value::Null;
    let token = minion(
        &json!({"token":true,"manaCost":null,"defense":3,"occupiesSquareArea":2,
        "entersCarrying":["gear","gear"],"deathriteDrawSite":true}),
    );
    let maker = minion(&json!({"burrowing":true,"mustBeCastBurrowed":true,
        "atEndOfControllerTurnProgram":{"effects":[
            {"op":"summon-token","token":"token","count":1,"destination":"source"}]}}));
    scenario(
        &[
            ("maker", maker),
            ("token", token),
            ("gear", gear),
            ("plain", minion(&json!({}))),
        ],
        &["maker", "maker", "maker", "maker"],
        &["plain", "plain", "plain", "plain"],
        20,
        |session| {
            site(session, "C4")?;
            for (index, cell) in ["D4", "C3", "D3"].iter().enumerate() {
                pass(session, "atlas")?;
                if index == 0 {
                    site(session, "C1")?;
                }
                pass(session, "atlas")?;
                site(session, cell)?;
            }
            summon(session, "maker", "C3").unwrap();
            let mut events = act(session, |d| d["kind"] == "end-turn").unwrap().1;
            let mut conjured = 0;
            while state(session)["phase"] == "ability-choice" {
                assert!(!has(&events, "minion-died"));
                checkpoint(session);
                events = act(session, |d| d["kind"] == "choose-ability-location")
                    .expect("the equipment's place is offered")
                    .1;
                conjured += events
                    .iter()
                    .filter(|(kind, _)| kind == "artifact-conjured")
                    .count();
            }
            assert_eq!(conjured, 2);
            assert_order(&events, &["artifact-conjured", "site-drawn", "minion-died"]);
            assert_settled(session);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn start_of_turn_token_settles_the_death_it_causes_before_the_next_step() {
    let hound = minion(&json!({"token":true,"defense":5,"manaCost":null,
        "nearbyEnemiesPermanentlyLoseStealth":true}));
    let maker = minion(
        &json!({"defense":5,"atStartOfControllerTurnProgram":{"effects":[
        {"op":"damage","amount":1,
            "recipients":{"query":{"area":{"realm":{}},"kind":"minion"}}},
        {"op":"summon-token","token":"hound","count":1,"destination":"source"},
        {"op":"draw","zone":"spellbook","count":1}]}}),
    );
    for (dying, asks) in [(draws_site(), false), (draws_either(), true)] {
        scenario(
            &[
                ("dying", dying),
                ("provider", provider()),
                ("steal", steal()),
                ("hound", hound.clone()),
                ("maker", maker.clone()),
            ],
            &["dying", "steal", "dying", "steal"],
            &["provider", "maker", "provider", "maker"],
            20,
            |session| {
                site(session, "C4")?;
                pass(session, "atlas")?;
                site(session, "C1")?;
                let provider = summon(session, "provider", "C4")?;
                summon(session, "maker", "C4")?;
                pass(session, "spellbook")?;
                summon(session, "dying", "C4")?;
                cast_at(session, "steal", &provider)?;
                let (_, mut events) = act(session, |d| d["kind"] == "end-turn")?;
                if asks {
                    assert_eq!(state(session)["phase"], "ability-choice");
                    assert_eq!(state(session)["decisionSeat"], "north");
                    assert!(!has(&events, "spell-drawn"));
                    checkpoint(session);
                    events = choose_site_draw(session);
                }
                assert_order(&events, &["site-drawn", "minion-died", "spell-drawn"]);
                assert_eq!(state(session)["phase"], "draw");
                assert_eq!(state(session)["activeSeat"], "south");
                assert_settled(session);
                checkpoint(session);
                Some(())
            },
        );
    }
}

/// The teleporting spellcaster lands beside a disabled minion and so switches on its program,
/// while another uncompiled trigger still waits.
#[test]
fn start_turn_program_gained_between_uncompiled_triggers_fails_closed() {
    let late = minion(&json!({"disabledUnlessAdjacentAlliedSpellcaster":true,
        "atStartOfControllerTurnProgram":{"effects":[
            {"op":"draw","zone":"spellbook","count":1}]}}));
    let caster = minion(&json!({"spellcaster":true,"voidwalk":true,
        "atStartOfControllerTurnTeleportToRandomSiteOrVoid":true}));
    scenario(
        &[
            ("late", late),
            ("caster", caster),
            (
                "healer",
                minion(&json!({"atStartOfControllerTurnControllerGainsLife":1})),
            ),
            ("plain", minion(&json!({}))),
        ],
        &["late", "caster", "healer"],
        &["plain", "plain", "plain", "plain"],
        20,
        |session| {
            site(session, "C4")?;
            pass(session, "atlas")?;
            site(session, "C1")?;
            pass(session, "atlas")?;
            let caster = summon(session, "caster", "C4")?;
            summon(session, "healer", "C4")?;
            summon(session, "late", "C1")?;
            pass(session, "atlas")?;
            act(session, |d| d["kind"] == "end-turn")?;
            let action = session
                .legal_actions()
                .unwrap()
                .into_iter()
                .find(|action| {
                    action.descriptor["kind"] == "resolve-start-turn-trigger"
                        && action.descriptor["sourceInstanceId"] == caster
                })?;
            let error = session
                .step(ActionRequest {
                    action_id: action.action_id.to_string(),
                    seat: action.seat,
                    state_version: action.state_version,
                })
                .err()?
                .to_string();
            assert!(error.contains("gained during the start phase"), "{error}");
            Some(())
        },
    );
}

/// The borrowed spellcaster switches the program on where it lands, then loses Stealth there and
/// goes back to its owner, which switches the program off again within the same action.
#[test]
fn start_turn_program_gained_and_lost_within_one_action_fails_closed() {
    let late = minion(&json!({"disabledUnlessAdjacentAlliedSpellcaster":true,
        "atStartOfControllerTurnProgram":{"effects":[
            {"op":"draw","zone":"spellbook","count":1}]}}));
    let caster = minion(&json!({"spellcaster":true,"voidwalk":true,
        "atStartOfControllerTurnTeleportToRandomSiteOrVoid":true}));
    let hound = minion(&json!({"defense":5,"nearbyEnemiesPermanentlyLoseStealth":true}));
    let healer = minion(&json!({"atStartOfControllerTurnControllerGainsLife":1}));
    scenario(
        &[
            ("late", late),
            ("caster", caster),
            ("hound", hound),
            ("healer", healer),
            ("steal", steal()),
        ],
        &["late", "steal", "healer"],
        &["caster", "hound", "caster", "hound"],
        20,
        |session| {
            site(session, "C4")?;
            pass(session, "atlas")?;
            site(session, "C1")?;
            let caster = summon(session, "caster", "C4")?;
            summon(session, "hound", "C1")?;
            pass(session, "atlas")?;
            cast_at(session, "steal", &caster)?;
            summon(session, "late", "C1")?;
            summon(session, "healer", "C4")?;
            pass(session, "atlas")?;
            act(session, |d| d["kind"] == "end-turn")?;
            let action = session
                .legal_actions()
                .unwrap()
                .into_iter()
                .find(|action| {
                    action.descriptor["kind"] == "resolve-start-turn-trigger"
                        && action.descriptor["sourceInstanceId"] == caster
                })?;
            let error = session
                .step(ActionRequest {
                    action_id: action.action_id.to_string(),
                    seat: action.seat,
                    state_version: action.state_version,
                })
                .err()?
                .to_string();
            assert!(error.contains("gained during the start phase"), "{error}");
            Some(())
        },
    );
}

/// The token's Genesis damages the sleeping minion, which switches its program on, and then takes
/// that minion for the other player, all within one action and without a death.
#[test]
fn turn_program_woken_and_stolen_within_one_action_fails_closed() {
    let thief = minion(&json!({"token":true,"defense":5,"manaCost":null,
        "genesisDamageEachOtherUnitHere":1,
        "genesisGainControlOfTappedMinionsHereUntilThisLeaves":true}));
    for (event, phase, turns) in [
        ("atStartOfControllerTurnProgram", "start", 2),
        ("atEndOfControllerTurnProgram", "end", 1),
    ] {
        let mut sleeper = minion(&json!({"defense":3,"genesisDisableSelfUntilDamaged":true}));
        sleeper[event] = json!({"effects":[{"op":"draw","zone":"spellbook","count":1}]});
        let mut maker = minion(&json!({"defense":3}));
        maker[event] = json!({"effects":[
            {"op":"tap","recipients":{"query":{"area":"source","kind":"minion",
                "excludeSource":true}}},
            {"op":"summon-token","token":"thief","count":1,"destination":"source",
                "controller":"opponent"}]});
        scenario(
            &[
                ("sleeper", sleeper),
                ("maker", maker),
                ("thief", thief.clone()),
                ("plain", minion(&json!({}))),
            ],
            &["sleeper", "maker", "sleeper", "maker"],
            &["plain", "plain", "plain", "plain"],
            20,
            |session| {
                site(session, "C4")?;
                summon(session, "sleeper", "C4")?;
                summon(session, "maker", "C4")?;
                for _ in 1..turns {
                    pass(session, "atlas")?;
                    site(session, "C1")?;
                }
                let action = session
                    .legal_actions()
                    .unwrap()
                    .into_iter()
                    .find(|action| action.descriptor["kind"] == "end-turn")?;
                let result = session.step(ActionRequest {
                    action_id: action.action_id.to_string(),
                    seat: action.seat,
                    state_version: action.state_version,
                });
                let error = result
                    .err()
                    .expect("the woken program is reported")
                    .to_string();
                assert!(
                    error.contains(&format!("gained during the {phase} phase")),
                    "{error}"
                );
                Some(())
            },
        );
    }
}

/// Resolves the start-of-turn trigger of `source`.
fn start_trigger(session: &mut Session, source: &Value) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "resolve-start-turn-trigger" && d["sourceInstanceId"] == *source
    })
    .map(|(_, events)| events)
}

/// Checks that the Deathrite resolves in full before the ordinary draw of the turn.
fn assert_start_turn_death(session: &mut Session, mut events: Events, asks: bool, chooser: &str) {
    if asks {
        assert_eq!(state(session)["phase"], "ability-choice");
        assert_eq!(state(session)["decisionSeat"], chooser);
        checkpoint(session);
        events = choose_site_draw(session);
    }
    assert_order(&events, &["site-drawn", "minion-died"]);
    assert_eq!(state(session)["phase"], "draw");
    assert_eq!(state(session)["decisionSeat"], "north");
    assert_settled(session);
    assert!(
        session
            .legal_actions()
            .unwrap()
            .iter()
            .all(|action| action.descriptor["kind"] == "draw"),
        "no start-of-turn trigger is left waiting"
    );
    checkpoint(session);
}

/// The first death returns a Stealth remover to its owner, which ends the control that kept a
/// second wounded minion alive.
#[test]
fn end_of_turn_deaths_that_chain_through_control_all_happen_before_cleanup() {
    let hound = minion(&json!({"defense":5,"nearbyEnemiesPermanentlyLoseStealth":true}));
    let mut token = hound.clone();
    token["token"] = json!(true);
    token["manaCost"] = Value::Null;
    let maker = minion(
        &json!({"defense":5,"atEndOfControllerTurnProgram":{"effects":[
        {"op":"summon-token","token":"token","count":1,"destination":"source"}]}}),
    );
    let tap = spell(
        "magic",
        &json!({"effectProgram":{"effects":[{"op":"tap",
            "recipients":{"query":{"area":{"realm":{}},"kind":"minion"}}}]}}),
    );
    let mut area = area();
    area["effectProgram"]["effects"][0]["amount"] = json!(2);
    for (dying, asks) in [(draws_site(), false), (draws_either(), true)] {
        let mut dying = dying;
        dying["genesisGainControlOfTappedMinionsHereUntilThisLeaves"] = json!(true);
        scenario(
            &[
                ("first", dying),
                ("second", minion(&json!({"defense":2}))),
                ("provider", provider()),
                ("steal", steal()),
                ("tap", tap.clone()),
                ("hound", hound.clone()),
                ("token", token.clone()),
                ("maker", maker.clone()),
                ("area", area.clone()),
            ],
            &["first", "second", "steal", "steal", "tap", "tap"],
            &[
                "hound", "provider", "provider", "maker", "area", "area", "area",
            ],
            20,
            |session| {
                site(session, "C4")?;
                pass(session, "spellbook")?;
                site(session, "C1")?;
                summon(session, "hound", "C4")?;
                pass(session, "spellbook")?;
                site(session, "B4")?;
                pass(session, "spellbook")?;
                pass(session, "spellbook")?;
                site(session, "D4")?;
                pass(session, "spellbook")?;
                let far = summon(session, "provider", "D4")?;
                let near = summon(session, "provider", "B4")?;
                pass(session, "spellbook")?;
                cast(session, "tap")?;
                let first = summon(session, "first", "C4")?;
                let second = summon(session, "second", "B4")?;
                cast_at(session, "steal", &far).unwrap();
                cast_at(session, "steal", &near).unwrap();
                pass(session, "spellbook")?;
                cast(session, "area")?;
                assert_settled(session);
                summon(session, "maker", "D4")?;
                let (_, mut events) = act(session, |d| d["kind"] == "end-turn").unwrap();
                if asks {
                    assert_eq!(state(session)["phase"], "ability-choice");
                    checkpoint(session);
                    events = choose_site_draw(session);
                }
                let died: Vec<_> = events
                    .iter()
                    .filter(|(kind, _)| kind == "minion-died")
                    .map(|(_, payload)| payload["instanceId"].clone())
                    .collect();
                assert_eq!(died, [first, second]);
                assert_order(&events, &["minion-died", "minion-died", "turn-ended"]);
                assert_settled(session);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn start_turn_damage_drops_the_waiting_trigger_of_a_minion_it_kills() {
    let pulse = minion(&json!({"defense":5,"atStartOfControllerTurnDamageEachOtherUnitHere":1}));
    for (dying, asks) in [(draws_site(), false), (draws_either(), true)] {
        let mut dying = dying;
        dying["atStartOfControllerTurnControllerGainsLife"] = json!(1);
        scenario(
            &[
                ("dying", dying),
                ("pulse", pulse.clone()),
                ("plain", minion(&json!({}))),
            ],
            &["pulse", "dying", "pulse", "dying"],
            &["plain", "plain", "plain", "plain"],
            20,
            |session| {
                site(session, "C4")?;
                let pulse = summon(session, "pulse", "C4")?;
                summon(session, "dying", "C4")?;
                pass(session, "atlas")?;
                site(session, "C1")?;
                act(session, |d| d["kind"] == "end-turn")?;
                let events = start_trigger(session, &pulse).unwrap();
                assert_start_turn_death(session, events, asks, "north");
                Some(())
            },
        );
    }
}

/// Every Aura after the first records its own random draw, and offers its outcomes when an
/// artifact lets the controller choose among extra ones.
#[test]
fn second_random_end_turn_aura_keeps_its_random_draws() {
    let aura = spell(
        "aura",
        &json!({"atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep":3}),
    );
    let charm = spell(
        "artifact",
        &json!({"bearerControllerChoosesExtraRandomOutcome":true}),
    );
    for charmed in [false, true] {
        scenario(
            &[
                ("aura", aura.clone()),
                ("charm", charm.clone()),
                ("plain", minion(&json!({"defense":9}))),
            ],
            &["aura", "aura", "charm", "plain", "plain"],
            &["plain", "plain", "plain", "plain"],
            20,
            |session| {
                site(session, "C4")?;
                pass(session, "atlas")?;
                site(session, "C1")?;
                pass(session, "spellbook")?;
                summon(session, "plain", "C4")?;
                if charmed {
                    act(session, |d| {
                        d["kind"] == "cast-artifact" && d["bearer"]["kind"] == "avatar"
                    })?;
                }
                for _ in 0..2 {
                    act(session, |d| {
                        d["kind"] == "cast-aura" && d["cells"] == json!(["B3", "B4", "C3", "C4"])
                    })?;
                }
                let mut draws = act_with_draws(session, |d| d["kind"] == "end-turn")?.2;
                for last in [false, true] {
                    assert!(!draws.is_empty(), "each Aura records its random draw");
                    checkpoint(session);
                    if charmed {
                        act(session, |d| d["kind"] == "resolve-end-turn-aura-random").unwrap();
                    }
                    let events;
                    (_, events, draws) = act_with_draws(session, |d| {
                        d["kind"] == "resolve-end-turn-aura-move" && d.get("cells").is_none()
                    })
                    .expect("the Aura may stay");
                    assert_eq!(has(&events, "turn-ended"), last);
                }
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn start_turn_lure_waits_for_the_deathrite_choice() {
    let pulse = minion(&json!({"defense":5,"atStartOfControllerTurnDamageEachOtherUnitHere":1}));
    let lure = minion(&json!({"defense":5,"atStartOfControllerTurnLureNearbyEnemyMinion":true}));
    for (dying, asks) in [(draws_site(), false), (draws_either(), true)] {
        scenario(
            &[
                ("dying", dying),
                ("provider", provider()),
                ("pulse", pulse.clone()),
                ("lure", lure.clone()),
            ],
            &["pulse", "lure", "pulse", "lure"],
            &["dying", "provider", "dying", "provider"],
            20,
            |session| {
                site(session, "C4")?;
                pass(session, "atlas")?;
                site(session, "C1")?;
                pass(session, "atlas")?;
                site(session, "C3")?;
                pass(session, "atlas")?;
                site(session, "C2")?;
                pass(session, "spellbook")?;
                let pulse = summon(session, "pulse", "C4")?;
                let lure = summon(session, "lure", "C2")?;
                pass(session, "spellbook")?;
                summon(session, "provider", "C3")?;
                summon(session, "dying", "C4")?;
                act(session, |d| d["kind"] == "end-turn")?;
                start_trigger(session, &pulse).unwrap();
                let (_, events) = act(session, |d| {
                    d["kind"] == "resolve-start-turn-trigger"
                        && d["sourceInstanceId"] == lure
                        && d["lureDestination"]["cell"] == "C2"
                })
                .unwrap();
                assert!(has(&events, "unit-lured"));
                assert_start_turn_death(session, events, asks, "south");
                Some(())
            },
        );
    }
}

#[test]
fn start_turn_teleport_waits_for_the_deathrite_choice() {
    let pulse = minion(&json!({"defense":5,"atStartOfControllerTurnDamageEachOtherUnitHere":1}));
    let mut leaver = provider();
    leaver["voidwalk"] = json!(true);
    leaver["atStartOfControllerTurnTeleportToRandomSiteOrVoid"] = json!(true);
    for (dying, asks) in [(draws_site(), false), (draws_either(), true)] {
        scenario(
            &[
                ("dying", dying),
                ("leaver", leaver.clone()),
                ("pulse", pulse.clone()),
                ("plain", minion(&json!({}))),
            ],
            &["pulse", "leaver", "dying", "pulse", "leaver", "dying"],
            &["plain", "plain", "plain", "plain"],
            20,
            |session| {
                site(session, "C4")?;
                let pulse = summon(session, "pulse", "C4")?;
                let leaver = summon(session, "leaver", "C4")?;
                summon(session, "dying", "C4")?;
                pass(session, "atlas")?;
                site(session, "C1")?;
                act(session, |d| d["kind"] == "end-turn")?;
                start_trigger(session, &pulse).unwrap();
                let events = start_trigger(session, &leaver).unwrap();
                events.iter().find(|(kind, payload)| {
                    kind == "unit-teleported" && payload["to"]["cell"] == "C1"
                })?;
                assert_start_turn_death(session, events, asks, "north");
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
