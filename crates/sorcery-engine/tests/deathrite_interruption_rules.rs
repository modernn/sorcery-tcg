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

/// The same outside a turn window: a Genesis summons the large token underground.
#[test]
fn large_token_from_a_genesis_takes_its_equipment_before_it_dies_underground() {
    let mut gear = spell("artifact", &json!({"token":true,"grantsBearerPower":2}));
    gear["manaCost"] = Value::Null;
    let token = minion(
        &json!({"token":true,"manaCost":null,"defense":3,"occupiesSquareArea":2,
        "entersCarrying":["gear","gear"],"deathriteDrawSite":true}),
    );
    let maker = minion(&json!({"burrowing":true,"mustBeCastBurrowed":true,
        "genesisProgram":{"effects":[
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
            let mut events = act(session, |d| {
                d["kind"] == "summon-minion" && d["cardId"] == "maker" && d["cell"] == "C3"
            })?
            .1;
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

/// Losing Stealth sends the stolen spellcaster home, which switches on a second hound. That one
/// has to reveal its own neighbour within the same action.
#[test]
fn stealth_removal_switched_on_by_a_returning_minion_applies_at_once() {
    let hound = minion(&json!({"defense":5,"nearbyEnemiesPermanentlyLoseStealth":true}));
    let dormant = with(
        hound.clone(),
        &json!({"disabledUnlessAdjacentAlliedSpellcaster":true}),
    );
    scenario(
        &[
            ("caster", minion(&json!({"spellcaster":true}))),
            ("dormant", dormant),
            ("hound", hound),
            ("steal", steal()),
            ("hidden", minion(&json!({"stealth":true}))),
        ],
        &["caster", "dormant", "hound"],
        &["steal", "hidden", "hidden"],
        20,
        |session| {
            site(session, "C4")?;
            pass(session, "atlas")?;
            site(session, "C1")?;
            pass(session, "atlas")?;
            site(session, "C3")?;
            let caster = summon(session, "caster", "C3")?;
            pass(session, "atlas")?;
            cast_at(session, "steal", &caster)?;
            pass(session, "atlas")?;
            site(session, "C2")?;
            summon(session, "dormant", "C2")?;
            pass(session, "atlas")?;
            // Casting it with the stolen spellcaster would reveal that one.
            act(session, |d| {
                d["kind"] == "summon-minion"
                    && d["cardId"] == "hidden"
                    && d["cell"] == "C1"
                    && d["casterInstanceId"] != caster
            })?;
            pass(session, "atlas")?;
            assert_eq!(units(session, "caster")[0]["controller"], "south");
            assert_eq!(units(session, "hidden")[0]["stealthed"], true);
            summon(session, "hound", "C4")?;
            assert_eq!(units(session, "caster")[0]["controller"], "north");
            assert_eq!(units(session, "hidden")[0]["stealthed"], false);
            assert_settled(session);
            checkpoint(session);
            Some(())
        },
    );
}

/// The token that replaces the dead spellcaster leaves as many minions as before, but the guard
/// has lost its Ward, which the next spellcaster must not bring back.
#[test]
fn program_settles_again_when_a_token_replaces_the_dead() {
    let named =
        |subtype: &str| json!({"query":{"area":"source","kind":"minion","subtype":subtype}});
    let driver = minion(
        &json!({"defense":3,"subtypes":["Beast"],"genesisProgram":{"effects":[
        {"op":"damage","amount":1,"recipients":named("Spirit")},
        {"op":"disable","duration":"until-your-next-turn","recipients":named("Demon")},
        {"op":"summon-token","token":"caster","count":1,"destination":"source"}]}}),
    );
    scenario(
        &[
            ("driver", driver),
            (
                "guard",
                minion(&json!({"ward":true,"subtypes":["Beast"],
                    "disabledUnlessAdjacentAlliedSpellcaster":true})),
            ),
            ("provider", with(provider(), &json!({"subtypes":["Demon"]}))),
            (
                "maker",
                token_maker(&json!({"spellcaster":true,"subtypes":["Spirit"]})),
            ),
            ("token", token(&json!({"subtypes":["Beast"]}))),
            (
                "caster",
                token(&json!({"spellcaster":true,"subtypes":["Beast"]})),
            ),
            ("plain", minion(&json!({"subtypes":["Beast"]}))),
        ],
        &["driver", "guard", "provider", "maker"],
        &["plain", "plain", "plain", "plain"],
        20,
        |session| {
            site(session, "C4")?;
            pass(session, "atlas")?;
            site(session, "C1")?;
            pass(session, "atlas")?;
            site(session, "C3")?;
            pass(session, "atlas")?;
            pass(session, "spellbook")?;
            // Away from the avatar, which is a spellcaster too.
            site(session, "C2")?;
            for card in ["maker", "guard", "provider"] {
                summon(session, card, "C2")?;
            }
            assert_eq!(units(session, "guard")[0]["warded"], true);
            summon(session, "driver", "C2")?;
            assert_eq!(units(session, "maker").len(), 0);
            assert_eq!(units(session, "token").len(), 1);
            assert_eq!(units(session, "caster").len(), 1);
            assert_eq!(units(session, "guard")[0]["warded"], false);
            assert_settled(session);
            checkpoint(session);
            Some(())
        },
    );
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

/// A Deathrite choice inside an end-of-turn batch hands the resuming action the Aura's random draw.
#[test]
fn end_turn_batch_keeps_the_random_draw_behind_a_paused_death() {
    let aura = spell(
        "aura",
        &json!({"atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep":3}),
    );
    let pulse = minion(&json!({"defense":9,"atEndOfControllerTurnDamageEachOtherUnitHere":1}));
    scenario(
        &[("dying", draws_either()), ("pulse", pulse), ("aura", aura)],
        &["dying", "pulse", "aura", "aura"],
        &["dying", "pulse", "aura"],
        20,
        |session| {
            site(session, "C4")?;
            summon(session, "dying", "C4")?;
            summon(session, "pulse", "C4")?;
            act(session, |d| {
                d["kind"] == "cast-aura" && d["cells"] == json!(["B3", "B4", "C3", "C4"])
            })?;
            let (_, events, draws) = act_with_draws(session, |d| d["kind"] == "end-turn")?;
            assert!(!has(&events, "aura-end-turn-damage-allocated"));
            assert!(draws.is_empty());
            checkpoint(session);
            let (_, events, draws) = act_with_draws(session, |_| true)?;
            assert_order(&events, &["minion-died", "aura-end-turn-damage-allocated"]);
            assert_eq!(draws, ["aura_end_turn_random_unit_at_affected_sites"]);
            checkpoint(session);
            Some(())
        },
    );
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
            token(&json!({"otherNearbyAlliesPowerBonus":1})),
            "change allied power or nearby Stealth",
        ),
        (
            // A dying enemy that strips Stealth would leave before it affected this token.
            program(json!([summon])),
            token(&json!({"stealth":true})),
            "cannot have a Genesis or Stealth",
        ),
        (
            program(json!([summon])),
            token(&json!({"otherControlledMortalsPowerBonus":1})),
            "change allied power or nearby Stealth",
        ),
        (
            // The same continuous power written as card data.
            program(json!([summon])),
            token(
                &json!({"staticProgram":{"effects":[{"op":"mod-power","amount":1,
                "recipients":{"area":"source","relation":"nearby","controller":"allied",
                    "excludeSource":true}}]}}),
            ),
            "change allied power or nearby Stealth",
        ),
        (
            program(json!([summon])),
            token(&json!({"nearbyEnemiesPermanentlyLoseStealth":true})),
            "change allied power or nearby Stealth",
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

#[test]
fn genesis_and_deathrite_tokens_from_one_action_stay_distinct() {
    for destination in ["source", "each-adjacent-to-source"] {
        let make_token =
            json!({"op":"summon-token","token":"token","count":1,"destination":destination});
        let maker = minion(&json!({
            "genesisProgram":{"effects":[make_token, {"op":"damage","amount":1,
                "recipients":{"query":{"area":"source","kind":"minion"}}}]},
            "deathriteProgram":{"effects":[make_token]}}));
        let zap = spell(
            "magic",
            &json!({"effectProgram":{"effects":[{"op":"damage","amount":1,
                "recipients":{"query":{"area":{"realm":{}},"kind":"minion"}}}]}}),
        );
        scenario(
            &[
                ("maker", maker),
                ("token", token(&json!({"defense":3}))),
                ("zap", zap),
            ],
            &["maker", "zap", "zap"],
            &["maker", "maker", "maker"],
            20,
            |session| {
                site(session, "C4")?;
                summon(session, "maker", "C4")?;
                let tokens = units(session, "token");
                assert_eq!(tokens.len(), 2);
                assert_ne!(tokens[0]["instanceId"], tokens[1]["instanceId"]);
                checkpoint(session);
                cast(session, "zap")?;
                let mut damage: Vec<_> = units(session, "token")
                    .iter()
                    .map(|unit| unit["damage"].as_u64().unwrap())
                    .collect();
                damage.sort_unstable();
                assert_eq!(damage, [1, 2]);
                assert_settled(session);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn genesis_and_end_of_turn_tokens_from_consecutive_actions_stay_distinct() {
    for destination in ["source", "each-adjacent-to-source"] {
        let program = json!({"effects":[
            {"op":"summon-token","token":"token","count":1,"destination":destination}]});
        let maker =
            minion(&json!({"genesisProgram":program, "atEndOfControllerTurnProgram":program}));
        scenario(
            &[("maker", maker), ("token", token(&json!({})))],
            &["maker", "maker", "maker"],
            &["maker", "maker", "maker"],
            20,
            |session| {
                site(session, "C4")?;
                summon(session, "maker", "C4")?;
                act(session, |d| d["kind"] == "end-turn")?;
                let tokens = units(session, "token");
                assert_eq!(tokens.len(), 2);
                assert_ne!(tokens[0]["instanceId"], tokens[1]["instanceId"]);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn arriving_token_switches_on_a_dying_minions_stealth_removal_before_it_leaves() {
    let zap = spell(
        "magic",
        &json!({"effectProgram":{"effects":[{"op":"damage","amount":1,
            "recipients":{"query":{"area":{"realm":{}},"kind":"minion","controller":"allied"}}}]}}),
    );
    scenario(
        &[
            ("hidden", minion(&json!({"stealth":true}))),
            (
                "suppressor",
                minion(&json!({"nearbyEnemiesPermanentlyLoseStealth":true,
                    "disabledUnlessAdjacentAlliedSpellcaster":true})),
            ),
            ("maker", token_maker(&json!({}))),
            ("token", token(&json!({"spellcaster":true}))),
            ("zap", zap),
        ],
        &["suppressor", "maker", "zap"],
        &["hidden", "hidden", "hidden"],
        20,
        |session| {
            site(session, "C4")?;
            pass(session, "atlas")?;
            site(session, "C1")?;
            summon(session, "hidden", "C1")?;
            pass(session, "atlas")?;
            summon(session, "suppressor", "C1")?;
            summon(session, "maker", "C1")?;
            assert_eq!(units(session, "hidden")[0]["stealthed"], true);
            let events = cast(session, "zap")?;
            assert_order(
                &events,
                &[
                    "minion-summoned",
                    "stealth-lost",
                    "minion-died",
                    "minion-died",
                ],
            );
            assert_eq!(units(session, "hidden")[0]["stealthed"], false);
            assert_settled(session);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn token_that_arrives_disabled_has_no_ward_before_a_waiting_deathrite() {
    for (extra, survives) in [
        (json!({"ward":true,"waterbound":true}), false),
        (json!({"ward":true}), true),
    ] {
        scenario(
            &[
                ("maker", token_maker(&json!({}))),
                ("token", token(&extra)),
                ("dying", minion(&json!({"deathriteDamageEachUnitHere":1}))),
                ("area", area()),
            ],
            &["maker", "dying", "area"],
            &["dying", "dying", "dying"],
            20,
            |session| {
                site(session, "C4")?;
                let maker = summon(session, "maker", "C4")?;
                summon(session, "dying", "C4")?;
                cast(session, "area")?;
                let (_, events) = act(session, |d| {
                    d["kind"] == "order-triggers" && d.to_string().contains(maker.as_str().unwrap())
                })?;
                if survives {
                    assert_order(&events, &["minion-summoned", "damage-dealt", "ward-broken"]);
                } else {
                    // A minion that enters already disabled never gets the Ward its own
                    // keyword would give (October 2026 Codex), so there is none to lose.
                    assert_order(&events, &["minion-summoned", "damage-dealt"]);
                    assert!(!has(&events, "ward-lost") && !has(&events, "ward-broken"));
                }
                assert_eq!(units(session, "token").len(), usize::from(survives));
                assert_settled(session);
                checkpoint(session);
                Some(())
            },
        );
    }
}

/// A stolen first striker goes home with the power bonus its side lives on. The attacked minion
/// dies of that between the two strikes, and the attacker still divides its damage among the
/// others.
#[test]
fn the_attacked_minion_may_die_before_the_attacker_divides_its_damage() {
    let provider = minion(&json!({"defense":5, "otherNearbyAlliesPowerBonus":1,
        "strikesFirstWhileDefending":true}));
    for deathrite in [false, true] {
        let mut attacked = minion(&json!({"attack":2, "defense":1}));
        attacked["deathriteDrawSite"] = json!(deathrite);
        if !deathrite {
            attacked
                .as_object_mut()
                .unwrap()
                .remove("deathriteDrawSite");
        }
        let cards = [
            ("attacker", minion(&json!({"attack":3, "defense":9}))),
            ("provider", provider.clone()),
            ("steal", steal()),
            ("attacked", attacked),
            ("other", minion(&json!({"attack":2, "defense":9}))),
            ("area", area()),
        ];
        let north = ["attacker", "provider", "area"];
        let south = ["steal", "attacked", "other"];
        scenario(&cards, &north, &south, 20, |session| {
            site(session, "C4")?;
            let attacker = summon(session, "attacker", "C4")?;
            let provider = summon(session, "provider", "C4")?;
            pass(session, "atlas")?;
            site(session, "C1")?;
            cast_at(session, "steal", &provider)?;
            let attacked = summon(session, "attacked", "C4")?;
            let other = summon(session, "other", "C4")?;
            // The stolen minion arrives tapped; it untaps on its new side's next turn.
            for _ in 0..3 {
                pass(session, "atlas")?;
            }
            // Everyone is hurt once, and only the bonus keeps the attacked minion alive.
            cast(session, "area")?;
            act(session, |d| {
                d["kind"] == "move-and-attack"
                    && d["unitInstanceId"] == attacker
                    && d["to"]["cell"] == "C4"
            })?;
            act(session, |d| {
                d["kind"] == "declare-attack" && d["target"]["instanceId"] == attacked
            })?;
            for defender in [&provider, &other] {
                act(session, |d| {
                    d["kind"] == "defend" && d["unitInstanceId"] == *defender
                })?;
            }
            let (_, events) = act(session, |d| {
                d["kind"] == "close-defend" && d["originalTargetParticipates"] == true
            })?;
            assert_order(&events, &["damage-dealt", "stealth-lost", "minion-died"]);
            assert_eq!(has(&events, "site-drawn"), deathrite);
            let choosing = state(session);
            assert_eq!(choosing["phase"], "allocate");
            assert_eq!(choosing["pendingCombat"]["struckFirst"], json!([provider]));
            let fighters = choosing["pendingCombat"]["combatants"].as_array().unwrap();
            assert_eq!(fighters.len(), 2);
            for fighter in fighters {
                let home = fighter["instanceId"] == provider;
                assert!(home || fighter["instanceId"] == other);
                assert_eq!(fighter["seat"], if home { "north" } else { "south" });
            }
            checkpoint(session);
            while state(session)["phase"] == "allocate" {
                act(session, |d| {
                    let wanted = if d["targetInstanceId"] == other { 4 } else { 0 };
                    d["kind"] == "allocate-strike" && d["amount"] == wanted
                })
                .expect("the bonus that came home is divided too");
            }
            let after = state(session);
            assert!(after.get("pendingCombat").is_none_or(Value::is_null));
            assert_eq!(after["phase"], "main");
            let damage = |id: &Value| {
                after["realm"]["units"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|unit| unit["instanceId"] == *id)
                    .unwrap()["damage"]
                    .clone()
            };
            // Struck early for 1, then by the one that lost its bonus for 2.
            assert_eq!(damage(&attacker), 1 + 3);
            assert_eq!(damage(&other), 1 + 4);
            assert_eq!(damage(&provider), 1);
            assert_settled(session);
            checkpoint(session);
            Some(())
        });
    }
}
