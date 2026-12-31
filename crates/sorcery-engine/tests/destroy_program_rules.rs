//! The shared `destroy` operation: minions die together, a Ward breaks instead whoever owns the
//! source, and the program's later steps still happen. Every fixture definition is synthetic.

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
                "authority":{"mode":"synthetic","revisionId":"synthetic-destroy-program-v1",
                    "contentHash":identity_hash(&json!({"fixture":"destroy-program"})).unwrap()},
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
    Some((descriptor, events))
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

fn units(session: &Session, card: &str) -> Vec<Value> {
    state(session)["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|unit| unit["cardId"] == card)
        .cloned()
        .collect()
}

fn count(events: &Events, kind: &str) -> usize {
    events.iter().filter(|(event, _)| event == kind).count()
}

fn minions(area: &Value, extra: &Value) -> Value {
    json!({"query":with(json!({"area":area,"kind":"minion"}), extra)})
}

#[test]
fn a_genesis_destroys_a_group_together_and_then_runs_its_next_step() {
    let destroyer = minion(&json!({"defense":5,"genesisProgram":{"effects":[
        {"op":"destroy","recipients":minions(&json!("source"), &json!({"excludeSource":true}))},
        {"op":"draw","zone":"atlas","count":1}]}}));
    scenario(
        &[
            ("destroyer", destroyer),
            ("big", minion(&json!({"defense":9}))),
            (
                "heir",
                minion(&json!({"defense":9,"deathriteDrawSpells":true})),
            ),
            ("warded", minion(&json!({"ward":true}))),
        ],
        &["destroyer", "big", "heir", "warded", "big"],
        &["big", "big", "big"],
        20,
        |session| {
            site(session, "C4")?;
            pass(session, "atlas")?;
            site(session, "C1")?;
            pass(session, "spellbook")?;
            summon(session, "big", "C4")?;
            summon(session, "heir", "C4")?;
            summon(session, "warded", "C4")?;
            let (_, events) = act(session, |d| {
                d["kind"] == "summon-minion" && d["cardId"] == "destroyer" && d["cell"] == "C4"
            })?;
            // The Deathrite resolves before either body leaves, and the program goes on last.
            assert_order(
                &events,
                &[
                    "minion-killed",
                    "minion-killed",
                    "spell-drawn",
                    "minion-died",
                    "minion-died",
                    "site-drawn",
                ],
            );
            assert_eq!(count(&events, "minion-killed"), 2);
            assert_eq!(count(&events, "ward-broken"), 1);
            assert_eq!(count(&events, "damage-dealt"), 0);
            assert_eq!(units(session, "warded")[0]["warded"], false);
            assert_eq!(units(session, "destroyer").len(), 1);
            assert_eq!(
                units(session, "big").len() + units(session, "heir").len(),
                0
            );
            assert_settled(session);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_targeted_destroy_breaks_a_ward_once_and_its_other_step_still_happens() {
    let kill = spell(
        "magic",
        &json!({"effectProgram":{
            "selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
            "effects":[{"op":"destroy","recipients":"target"},
                {"op":"draw","zone":"atlas","count":1}]}}),
    );
    // North destroys its own minion, or South's: a Ward stops either.
    for own in [true, false] {
        scenario(
            &[
                ("kill", kill.clone()),
                ("warded", minion(&json!({"ward":true}))),
            ],
            &["warded", "kill", "kill"],
            &["warded", "warded", "warded"],
            20,
            |session| {
                site(session, "C4")?;
                let mut target = Value::Null;
                if own {
                    target = summon(session, "warded", "C4")?;
                }
                pass(session, "atlas")?;
                site(session, "C1")?;
                if !own {
                    target = summon(session, "warded", "C1")?;
                }
                pass(session, "atlas")?;
                let events = cast_at(session, "kill", &target)?;
                assert_eq!(count(&events, "ward-broken"), 1);
                assert_eq!(count(&events, "minion-killed"), 0);
                assert_eq!(count(&events, "site-drawn"), 1);
                let events = cast_at(session, "kill", &target)?;
                assert_order(&events, &["minion-killed", "minion-died", "site-drawn"]);
                assert_eq!(units(session, "warded").len(), 0);
                assert_settled(session);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_kill_does_nothing_when_its_caster_dies_while_casting() {
    // Casting costs the stolen caster its Stealth, so it goes home, away from the bonus that kept
    // it alive. A spell whose spellcaster is gone before it starts to resolve does not resolve.
    scenario(
        &[
            ("caster", minion(&json!({"spellcaster":true}))),
            (
                "booster",
                minion(&json!({"defense":5,"otherNearbyAlliesPowerBonus":1})),
            ),
            (
                "steal",
                spell(
                    "magic",
                    &json!({"gainControlOfTargetEnemyMinionUntilStealthLost":true}),
                ),
            ),
            ("ping", spell("magic", &json!({"damageTargetUnit":1}))),
            ("kill", spell("magic", &json!({"killTargetMinion":true}))),
        ],
        &["booster", "steal", "ping", "kill"],
        &["caster", "caster", "caster"],
        20,
        |session| {
            site(session, "C4")?;
            pass(session, "atlas")?;
            site(session, "C1")?;
            let caster = summon(session, "caster", "C1")?;
            let victim = summon(session, "caster", "C1")?;
            pass(session, "spellbook")?;
            summon(session, "booster", "C1")?;
            cast_at(session, "steal", &caster)?;
            act(session, |d| {
                d["cardId"] == "ping"
                    && d["casterInstanceId"] != caster
                    && d["target"]["instanceId"] == caster
            })?;
            assert_eq!(units(session, "caster").len(), 2);
            let (_, events) = act(session, |d| {
                d["cardId"] == "kill"
                    && d["casterInstanceId"] == caster
                    && d["target"]["instanceId"] == victim
            })?;
            assert_order(&events, &["stealth-lost", "minion-died"]);
            assert_eq!(count(&events, "minion-killed"), 0);
            let left = units(session, "caster");
            assert_eq!(left.len(), 1);
            assert_eq!(left[0]["instanceId"], victim);
            assert_settled(session);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_destroyed_source_receives_no_carried_token_and_its_program_goes_on() {
    let martyr = minion(&json!({"genesisProgram":{"effects":[
        {"op":"destroy","recipients":minions(&json!("source"), &json!({}))},
        {"op":"conjure-token","token":"token","count":1,"destination":"source","placement":"carried"},
        {"op":"draw","zone":"atlas","count":1}]}}));
    scenario(
        &[
            ("martyr", martyr),
            (
                "token",
                spell(
                    "artifact",
                    &json!({"token":true,"manaCost":null,"grantsBearerPower":2}),
                ),
            ),
        ],
        &["martyr", "martyr", "martyr"],
        &["martyr", "martyr", "martyr"],
        20,
        |session| {
            site(session, "C4")?;
            let (_, events) = act(session, |d| {
                d["kind"] == "summon-minion" && d["cell"] == "C4"
            })?;
            assert_order(&events, &["minion-killed", "minion-died", "site-drawn"]);
            assert_eq!(count(&events, "artifact-conjured"), 0);
            assert_eq!(units(session, "martyr").len(), 0);
            assert_settled(session);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn an_end_of_turn_program_can_destroy_its_own_source() {
    let brief = minion(
        &json!({"defense":9,"atEndOfControllerTurnProgram":{"effects":[
        {"op":"destroy","recipients":minions(&json!("source"), &json!({"controller":"allied"}))},
        {"op":"heal","who":"controller","amount":1}]}}),
    );
    scenario(
        &[("brief", brief)],
        &["brief", "brief", "brief"],
        &["brief", "brief", "brief"],
        20,
        |session| {
            site(session, "C4")?;
            summon(session, "brief", "C4")?;
            let (_, events) = act(session, |d| d["kind"] == "end-turn")?;
            assert_order(&events, &["minion-killed", "minion-died"]);
            assert_eq!(units(session, "brief").len(), 0);
            assert_settled(session);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_destroy_that_could_reach_an_avatar_or_a_death_chain_does_not_load() {
    let load_with = |facts: &Value, tokens: &[(&str, &Value)]| {
        let mut value = json!({
            "schemaVersion":1,"engineVersion":"sorcery-core-v1","firstSeat":"north","seed":1,
            "authority":{"mode":"synthetic","revisionId":"synthetic-destroy-program-v1",
                "contentHash":identity_hash(&json!({"fixture":"destroy-program"})).unwrap()},
            "cards":{"site":{"cardType":"site","elements":["earth"]},"card":facts,
                "avatar":{"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false}},
            "decks":{
                "north":{"avatar":"avatar","atlas":vec!["site";10],"spellbook":["card","card","card"]},
                "south":{"avatar":"avatar","atlas":vec!["site";10],"spellbook":["card","card","card"]}}});
        for (id, token) in tokens {
            value["cards"][*id] = (*token).clone();
        }
        value["manifestId"] = json!(identity_hash(&value).unwrap());
        Session::new(&canonical_json(&value).unwrap())
            .map(|_| ())
            .map_err(|error| error.to_string())
    };
    let load = |facts: &Value| load_with(facts, &[]);
    let here = minions(&json!("source"), &json!({}));
    let program =
        |recipients: &Value| json!({"effects":[{"op":"destroy","recipients":recipients}]});
    load(&minion(&json!({"genesisProgram":program(&here)}))).unwrap();
    for (facts, reason) in [
        (
            minion(&json!({"genesisProgram":program(&json!({"query":{"area":"source"}}))})),
            "minion-only",
        ),
        (
            minion(&json!({"deathriteProgram":program(&here)})),
            "unsupported for Deathrite",
        ),
        (
            spell("magic", &json!({"effectProgram":program(&json!("bearer"))})),
            "minion-only",
        ),
        (
            spell(
                "magic",
                &json!({"effectProgram":program(&minions(
                    &json!({"realm":{}}), &json!({"excludeSource":true})))}),
            ),
            "excludeSource",
        ),
    ] {
        let error = load(&facts).unwrap_err();
        assert!(error.contains(reason), "{error}");
    }
    // Any destroy may take the source with it, if only by ending a bonus that kept it alive, and
    // a departed source has no settled location for a later step.
    let others = minions(&json!("source"), &json!({"excludeSource":true}));
    let steps = |recipients: &Value, next: &Value| {
        minion(&json!({"genesisProgram":{"effects":[
            {"op":"destroy","recipients":recipients}, next]}}))
    };
    for next in [
        json!({"op":"untap","recipients":here}),
        json!({"op":"damage","amount":{"count":here["query"]},
            "recipients":minions(&json!({"realm":{}}), &json!({}))}),
        json!({"op":"choose-unit","relation":"nearby"}),
        json!({"op":"choose-location","relation":"adjacent"}),
        json!({"op":"bind-unit-set","id":1,"query":here["query"]}),
    ] {
        for group in [&here, &others] {
            let error = load(&steps(group, &next)).unwrap_err();
            assert!(error.contains("needs the source's location"), "{error}");
        }
    }
    load(&steps(&here, &json!({"op":"draw-card"}))).unwrap();
    // The same holds when the destroy comes from the Genesis of a token, however deep.
    let summon =
        |token: &str| json!({"op":"summon-token","token":token,"count":1,"destination":"source"});
    let token = |effect: &Value| {
        minion(&json!({"token":true,"manaCost":null,"genesisProgram":{"effects":[effect]}}))
    };
    let killer = token(&json!({"op":"destroy","recipients":here}));
    let harmless = token(&json!({"op":"draw-card"}));
    let nested = token(&summon("inner"));
    let untap = json!({"op":"untap","recipients":here});
    for (kind, field) in [
        ("minion", "genesisProgram"),
        ("minion", "atStartOfControllerTurnProgram"),
        ("minion", "atEndOfControllerTurnProgram"),
        ("magic", "effectProgram"),
    ] {
        let card = |next: &Value| {
            let facts = json!({field:{"effects":[summon("outer"), next]}});
            if kind == "minion" {
                minion(&facts)
            } else {
                spell(kind, &facts)
            }
        };
        for tokens in [
            vec![("outer", &killer)],
            vec![("outer", &nested), ("inner", &killer)],
        ] {
            let error = load_with(&card(&untap), &tokens).unwrap_err();
            assert!(error.contains("needs the source's location"), "{error}");
            load_with(&card(&json!({"op":"draw-card"})), &tokens).unwrap();
        }
        load_with(&card(&untap), &[("outer", &harmless)]).unwrap();
    }
}

#[test]
fn a_ward_that_breaks_instead_takes_the_power_it_held_up_with_it() {
    // The banner gives its bonus only while it has its Ward. Whoever that kept alive dies with the
    // others, before the program goes on.
    let banner = minion(&json!({"defense":9,"ward":true,"staticProgram":{
        "condition":"source-has-ward",
        "effects":[{"op":"mod-power","amount":1,"recipients":{
            "area":"source","relation":"nearby","kind":"minion","controller":"allied",
            "excludeSource":true}}]}}));
    let kill = json!({"selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
        "effects":[{"op":"destroy","recipients":"target"},{"op":"draw","zone":"atlas","count":1}]});
    for (element, facts) in [
        ("earth", json!({"effectProgram":kill})),
        (
            "water",
            json!({"destroyMinionsAtWaterSiteWithinTwoSteps":true}),
        ),
    ] {
        let program = element == "earth";
        scenario(
            &[
                ("banner", banner.clone()),
                ("held", minion(&json!({}))),
                ("kill", spell("magic", &facts)),
                ("ping", spell("magic", &json!({"damageTargetUnit":1}))),
                ("site", json!({"cardType":"site","elements":[element]})),
            ],
            &["banner", "held", "ping", "kill"],
            &["held", "held", "held"],
            20,
            |session| {
                site(session, "C4")?;
                pass(session, "atlas")?;
                site(session, "C1")?;
                pass(session, "spellbook")?;
                site(session, "C3")?;
                let banner = summon(session, "banner", "C4")?;
                let held = summon(session, "held", "C3")?;
                cast_at(session, "ping", &held)?;
                assert_eq!(units(session, "held")[0]["damage"], 1);
                let (_, events) = act(session, |d| {
                    d["cardId"] == "kill"
                        && (d["target"]["instanceId"] == banner
                            || d["targetLocation"]["cell"] == "C4")
                })?;
                assert_eq!(count(&events, "ward-broken"), 1);
                assert_eq!(count(&events, "minion-died"), 1);
                if program {
                    assert_order(&events, &["ward-broken", "minion-died", "site-drawn"]);
                }
                assert!(units(session, "held").is_empty());
                assert_eq!(units(session, "banner").len(), 1);
                assert_settled(session);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_minion_that_damage_wakes_strips_stealth_before_deaths_are_marked() {
    // North's stolen booster keeps the wounded ally alive. The damage wakes South's hound, the
    // booster loses its Stealth and goes home, and the ally dies in that same moment.
    let bomb = minion(&json!({"defense":9,"genesisProgram":{"effects":[
        {"op":"damage","amount":1,"recipients":minions(&json!("source"), &json!({"excludeSource":true}))},
        {"op":"draw","zone":"atlas","count":1}]}}));
    scenario(
        &[
            ("ally", minion(&json!({}))),
            ("bomb", bomb),
            (
                "booster",
                minion(&json!({"defense":5,"otherNearbyAlliesPowerBonus":1})),
            ),
            (
                "hound",
                minion(&json!({"defense":5,"genesisDisableSelfUntilDamaged":true,
                    "nearbyEnemiesPermanentlyLoseStealth":true})),
            ),
            (
                "steal",
                spell(
                    "magic",
                    &json!({"gainControlOfTargetEnemyMinionUntilStealthLost":true}),
                ),
            ),
        ],
        &["ally", "steal", "bomb", "bomb"],
        &["booster", "hound", "booster", "hound"],
        20,
        |session| {
            site(session, "C4")?;
            pass(session, "atlas")?;
            site(session, "C1")?;
            let booster = summon(session, "booster", "C1")?;
            summon(session, "hound", "C1")?;
            pass(session, "spellbook")?;
            cast_at(session, "steal", &booster)?;
            summon(session, "ally", "C1")?;
            let (_, events) = act(session, |d| {
                d["kind"] == "summon-minion" && d["cardId"] == "bomb" && d["cell"] == "C1"
            })?;
            assert_order(
                &events,
                &[
                    "damage-dealt",
                    "minion-control-changed",
                    "minion-died",
                    "site-drawn",
                ],
            );
            assert!(units(session, "ally").is_empty());
            assert_settled(session);
            checkpoint(session);
            Some(())
        },
    );
}
