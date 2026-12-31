//! Authored Deathrites run on the shared ability interpreter inside a death chain: they pause
//! for choices, finish before the deaths they cause, and keep the interrupted work waiting.
//! Every fixture definition is synthetic.

use serde_json::{Value, json};
use sorcery_engine::canonical::{canonical_json, identity_hash};
use sorcery_engine::checkpoint::{create_game_checkpoint, resume_game_checkpoint};
use sorcery_engine::contract::{ActionRequest, Receipt};
use sorcery_engine::session::{Session, StepResult};

#[path = "common/marked_death.rs"]
mod marked_death;

fn minion(extra: &Value) -> Value {
    let mut facts = json!({"cardType":"minion", "attack":1, "defense":1, "manaCost":0,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}, "summonToAnySite":true});
    facts
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    facts
}

/// `area` wounds every surface minion, then draws a site, so its own tail is observable.
fn manifest(cards: &[(&str, Value)], north: &[&str], south: &[&str], atlas: usize) -> String {
    let avatar = json!({"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false});
    let mut value = json!({
        "schemaVersion":1, "engineVersion":"sorcery-core-v1", "firstSeat":"north", "seed":7,
        "authority":{"mode":"synthetic","revisionId":"synthetic-deathrite-program-v1",
            "contentHash":identity_hash(&json!({"fixture":"deathrite-program"})).unwrap()},
        "cards":{"avatar":avatar,"site":{"cardType":"site","elements":["earth"]},
            "area":{"cardType":"magic","manaCost":0,
                "thresholds":{"air":0,"earth":0,"fire":0,"water":0},
                "effectProgram":{"effects":[
                    {"op":"damage","amount":1,"recipients":{"query":{
                        "area":{"realm":{}},"kind":"minion"}}},
                    {"op":"draw","zone":"atlas","count":1}]}}},
        "decks":{
            "north":{"avatar":"avatar","atlas":vec!["site";atlas],"spellbook":north},
            "south":{"avatar":"avatar","atlas":vec!["site";atlas],"spellbook":south}
        }
    });
    for (id, facts) in cards {
        value["cards"][*id] = facts.clone();
    }
    value["manifestId"] = json!(identity_hash(&value).unwrap());
    canonical_json(&value).unwrap()
}

fn state(session: &Session) -> Value {
    session.replay_value().unwrap()["state"].clone()
}

fn act(session: &mut Session, predicate: impl Fn(&Value) -> bool) -> (Value, Receipt) {
    let action = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| predicate(&action.descriptor))
        .expect("expected engine-issued action");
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
    (descriptor, receipt)
}

fn checkpoint(session: &mut Session) {
    let before = session.replay_value().unwrap();
    *session = resume_game_checkpoint(&create_game_checkpoint(session).unwrap()).unwrap();
    assert_eq!(before, session.replay_value().unwrap());
    assert!(session.verify_replay().unwrap());
}

/// North opens with `spell` and `cards` in hand and a site at C4, and summons `cards` there.
fn opened(encoded: &str, spell: &str, cards: &[&str]) -> (Session, Vec<Value>) {
    let mut session = (1..=256)
        .find_map(|seed| {
            let mut value: Value = serde_json::from_str(encoded).unwrap();
            value.as_object_mut().unwrap().remove("manifestId");
            value["seed"] = json!(seed);
            value["manifestId"] = json!(identity_hash(&value).unwrap());
            let session = Session::new(&canonical_json(&value).unwrap()).unwrap();
            let hand = state(&session)["players"]["north"]["hand"]["spellbook"].clone();
            cards
                .iter()
                .chain(&[spell])
                .all(|card| {
                    let held = hand.as_array().unwrap();
                    held.iter().any(|entry| entry["cardId"] == **card)
                })
                .then_some(session)
        })
        .expect("a seed that deals the scenario hand");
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
    let ids = cards
        .iter()
        .map(|card| {
            act(&mut session, |d| {
                d["kind"] == "summon-minion" && d["cardId"] == *card && d["cell"] == "C4"
            })
            .0["cardInstanceId"]
                .clone()
        })
        .collect();
    (session, ids)
}

fn cast_area(session: &mut Session) -> Receipt {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == "area"
    })
    .1
}

fn choose(session: &mut Session, source: &Value, target: &Value) -> Receipt {
    act(session, |d| {
        d["kind"] == "choose-ability"
            && d["sourceInstanceId"] == *source
            && d["target"]["instanceId"] == *target
    })
    .1
}

/// Event types with the object each one names, for order assertions.
fn trace(receipt: &Receipt) -> Vec<(String, Value)> {
    receipt
        .events
        .iter()
        .map(|event| {
            let payload = &event.payload;
            let object = ["targetInstanceId", "sourceInstanceId", "instanceId"]
                .into_iter()
                .find_map(|key| payload.get(key))
                .cloned()
                .unwrap_or(Value::Null);
            (event.event_type.clone(), object)
        })
        .collect()
}

fn position(trace: &[(String, Value)], kind: &str, object: &Value) -> usize {
    trace
        .iter()
        .position(|(event, id)| event == kind && id == object)
        .unwrap_or_else(|| panic!("missing {kind} for {object} in {trace:?}"))
}

fn chooser() -> Value {
    minion(&json!({"deathriteProgram":{"effects":[
        {"op":"choose-unit","relation":"anywhere","kind":"minion"},
        {"op":"damage","amount":2,"recipients":"chosen"},
        {"op":"draw","zone":"spellbook","count":1}]}}))
}

fn chain_session() -> (Session, Vec<Value>) {
    let nested = minion(&json!({"defense":3,"deathriteProgram":{"effects":[
        {"op":"draw","zone":"atlas","count":1}]}}));
    let encoded = manifest(
        &[("chooser", chooser()), ("nested", nested)],
        &["chooser", "nested", "area", "area", "area"],
        &["chooser", "chooser", "chooser", "chooser"],
        8,
    );
    opened(&encoded, "area", &["chooser", "nested"])
}

#[test]
fn choice_pauses_the_chain_and_its_own_steps_finish_before_the_nested_deathrite() {
    let (mut session, ids) = chain_session();
    let (source, nested) = (&ids[0], &ids[1]);
    let before = state(&session);
    let paused = trace(&cast_area(&mut session));
    assert!(
        paused.iter().all(|(kind, _)| ![
            "minion-died",
            "site-drawn",
            "spell-drawn",
            "magic-resolved"
        ]
        .contains(&kind.as_str())),
        "the spell and every corpse wait behind the choice: {paused:?}"
    );
    let snapshot = state(&session);
    assert_eq!(snapshot["phase"], "ability-choice");
    assert_eq!(
        snapshot["pendingDeathrites"]["resolving"]["instanceId"],
        *source
    );
    assert_eq!(
        snapshot["pendingAbilityChoice"]["frame"]["entry"],
        "deathrite"
    );
    marked_death::assert_live_marked_before_cemetery(
        &snapshot,
        &[source.as_str().unwrap().to_owned()],
    );
    checkpoint(&mut session);

    // A dying minion is still in the realm, so it stays a legal ordinary choice.
    let offered: Vec<_> = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .map(|action| action.descriptor["target"]["instanceId"].clone())
        .collect();
    assert_eq!(offered.len(), 2);
    assert!(offered.contains(source) && offered.contains(nested));

    let resolved = trace(&choose(&mut session, source, nested));
    let own_draw = position(&resolved, "spell-drawn", source);
    let nested_draw = position(&resolved, "site-drawn", nested);
    let deaths = [source, nested].map(|id| position(&resolved, "minion-died", id));
    assert!(own_draw < nested_draw, "{resolved:?}");
    assert!(
        deaths.iter().all(|death| *death > nested_draw),
        "corpses leave together after the nested Deathrite: {resolved:?}"
    );
    let magic = resolved
        .iter()
        .position(|(kind, _)| kind == "magic-resolved")
        .unwrap();
    assert!(deaths.iter().all(|death| *death < magic));
    let after = state(&session);
    assert_eq!(after["phase"], "main");
    assert!(after.get("pendingDeathrites").is_none());
    assert_eq!(after["realm"]["units"], json!([]));
    // One site from the nested Deathrite and one from the spell's own remaining step.
    let atlas = |value: &Value| {
        value["players"]["north"]["hand"]["atlas"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(atlas(&after), atlas(&before) + 2);
    checkpoint(&mut session);
}

#[test]
fn choosing_an_already_dying_minion_neither_saves_nor_kills_it_twice() {
    let (mut session, ids) = chain_session();
    cast_area(&mut session);
    let resolved = trace(&choose(&mut session, &ids[0], &ids[0]));
    assert_eq!(
        resolved
            .iter()
            .filter(|(kind, _)| kind == "minion-died")
            .count(),
        1
    );
    assert_eq!(
        resolved
            .iter()
            .filter(|(kind, id)| kind == "spell-drawn" && *id == ids[0])
            .count(),
        1,
        "the Deathrite triggers once"
    );
    let units = state(&session)["realm"]["units"].clone();
    assert_eq!(units.as_array().unwrap().len(), 1);
    assert_eq!(units[0]["instanceId"], ids[1]);
    checkpoint(&mut session);
}

#[test]
fn nested_deathrite_resolves_before_older_triggers_and_each_controller_chooses() {
    let nested = minion(&json!({"defense":3,"deathriteProgram":{"effects":[
        {"op":"draw","zone":"atlas","count":1}]}}));
    let encoded = manifest(
        &[("chooser", chooser()), ("nested", nested)],
        &["chooser", "nested", "area", "area", "area"],
        &["chooser", "chooser", "chooser", "chooser"],
        8,
    );
    let (mut session, ids) = opened(&encoded, "area", &["chooser", "nested"]);
    act(&mut session, |d| d["kind"] == "end-turn");
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    act(&mut session, |d| {
        d["kind"] == "play-site" && d["cell"] == "C1"
    });
    let south = act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cell"] == "C1"
    })
    .0["cardInstanceId"]
        .clone();
    act(&mut session, |d| d["kind"] == "end-turn");
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });

    cast_area(&mut session);
    let snapshot = state(&session);
    assert_eq!(
        snapshot["decisionSeat"], "south",
        "the non-active trigger resolves first and its controller chooses"
    );
    checkpoint(&mut session);
    let first = trace(&choose(&mut session, &south, &ids[1]));
    position(&first, "site-drawn", &ids[1]);
    assert!(first.iter().all(|(kind, _)| kind != "minion-died"));
    let snapshot = state(&session);
    assert_eq!(snapshot["decisionSeat"], "north");
    assert_eq!(
        snapshot["pendingDeathrites"]["resolving"]["instanceId"],
        ids[0]
    );
    marked_death::assert_live_marked_before_cemetery(
        &snapshot,
        &[&south, &ids[0], &ids[1]].map(|id| id.as_str().unwrap().to_owned()),
    );
    checkpoint(&mut session);
    let last = trace(&choose(&mut session, &ids[0], &ids[1]));
    assert!(
        last.iter()
            .all(|(kind, id)| kind != "site-drawn" || *id != ids[1]),
        "a dying minion damaged again does not trigger again: {last:?}"
    );
    assert_eq!(
        last.iter()
            .filter(|(kind, _)| kind == "minion-died")
            .count(),
        3
    );
    assert_eq!(state(&session)["phase"], "main");
    checkpoint(&mut session);
}

#[test]
fn draw_card_choice_that_empties_a_deck_ends_the_game_and_closes_the_chain() {
    let drawer = minion(&json!({"deathriteProgram":{"effects":[{"op":"draw-card"}]}}));
    let encoded = manifest(
        &[("drawer", drawer), ("filler", minion(&json!({})))],
        &["drawer", "area", "filler"],
        &["filler", "filler", "filler"],
        8,
    );
    for (zone, terminal) in [("spellbook", true), ("atlas", false)] {
        let (mut session, _) = opened(&encoded, "area", &["drawer"]);
        cast_area(&mut session);
        checkpoint(&mut session);
        let (_, receipt) = act(&mut session, |d| {
            d["kind"] == "choose-ability-draw" && d["zone"] == zone
        });
        let types = trace(&receipt);
        let after = state(&session);
        if terminal {
            assert_eq!(after["phase"], "terminal");
            assert_eq!(after["terminal"]["reason"], "deck_empty");
            assert_eq!(after["pendingDeathrites"]["deckLosers"], json!(["north"]));
            assert!(after["pendingDeathrites"].get("resolving").is_none());
            assert!(types.iter().all(|(kind, _)| kind != "minion-died"));
            assert_eq!(session.legal_actions().unwrap(), []);
        } else {
            assert_eq!(after["phase"], "main");
            assert!(types.iter().any(|(kind, _)| kind == "minion-died"));
        }
        assert!(session.verify_replay().unwrap());
    }
}

#[test]
fn random_draws_after_a_deathrite_choice_stay_in_the_choice_receipt() {
    let drawer = minion(&json!({"deathriteProgram":{"effects":[{"op":"draw-card"}]}}));
    let pulser = minion(&json!({"defense":9,"atEndOfControllerTurnDamageEachOtherUnitHere":1}));
    let aura = json!({"cardType":"aura","manaCost":0,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0},
        "atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep":3});
    let encoded = manifest(
        &[("drawer", drawer), ("pulser", pulser), ("aura", aura)],
        &["drawer", "pulser", "aura", "area"],
        &["drawer", "pulser", "aura"],
        8,
    );
    let (mut session, _) = opened(&encoded, "aura", &["drawer", "pulser"]);
    act(&mut session, |d| {
        d["kind"] == "cast-aura" && d["cells"] == json!(["B3", "B4", "C3", "C4"])
    });
    let (_, paused) = act(&mut session, |d| d["kind"] == "end-turn");
    assert_eq!(state(&session)["phase"], "ability-choice");
    assert_eq!(paused.random_draws.len(), 0);
    checkpoint(&mut session);
    let (_, resumed) = act(&mut session, |d| {
        d["kind"] == "choose-ability-draw" && d["zone"] == "atlas"
    });
    assert_eq!(state(&session)["phase"], "end-turn-aura");
    assert_eq!(resumed.random_draws.len(), 1);
    assert_eq!(
        resumed.random_draws[0]["purpose"],
        "aura_end_turn_random_unit_at_affected_sites"
    );
    checkpoint(&mut session);
}

#[test]
fn authored_body_matches_the_legacy_fact_it_replaces() {
    let legacy = [
        json!({"deathriteDamageEachUnitHere":2}),
        json!({"deathriteDrawSite":true}),
        json!({"deathriteDrawSpells":true}),
        json!({"deathriteHeal":2}),
        json!({"deathriteMillSites":true}),
        json!({"deathriteMillSpells":true}),
        json!({"deathriteLoseLifePerNearbySiteControlled":1}),
    ];
    let authored = [
        json!([{"op":"damage","amount":2,"recipients":{"query":{
            "area":"source","excludeSource":true}}}]),
        json!([{"op":"draw","zone":"atlas","count":1}]),
        json!([{"op":"draw","zone":"spellbook","count":1}]),
        json!([{"op":"heal","who":"controller","amount":2}]),
        json!([{"op":"mill","who":"controller","zone":"atlas","count":1}]),
        json!([{"op":"mill","who":"controller","zone":"spellbook","count":1}]),
        json!([{"op":"lose-life","who":"each","amount":{"sites":{
            "area":"near-source","controller":"allied"}}}]),
    ];
    for (legacy, effects) in legacy.iter().zip(&authored) {
        let run = |facts: &Value| {
            let encoded = manifest(
                &[
                    ("body", minion(facts)),
                    ("tough", minion(&json!({"defense":9}))),
                ],
                &["body", "tough", "area", "tough"],
                &["tough", "tough", "tough"],
                8,
            );
            let (mut session, _) = opened(&encoded, "area", &["body", "tough"]);
            let receipt = cast_area(&mut session);
            let events: Vec<_> = receipt
                .events
                .iter()
                .map(|event| (event.event_type.clone(), event.payload["amount"].clone()))
                .collect();
            assert!(session.verify_replay().unwrap());
            events
        };
        assert_eq!(
            run(legacy),
            run(&json!({"deathriteProgram":{"effects":effects}}))
        );
    }
}

#[test]
fn unsettled_shapes_fail_closed_at_load() {
    let here = json!({"query":{"area":"source","excludeSource":true}});
    let damage = json!({"op":"damage","amount":1,"recipients":here});
    let draw = json!({"op":"draw","zone":"atlas","count":1});
    let load = |facts: &Value| {
        Session::new(&manifest(
            &[("body", minion(facts))],
            &["body", "body", "area"],
            &["body", "body", "body"],
            8,
        ))
        .map(|_| ())
        .map_err(|error| error.to_string())
    };
    let program = |effects: Value| json!({"deathriteProgram":{"effects":effects}});
    load(&program(json!([damage, draw]))).unwrap();
    load(&program(
        json!([{"op":"draw","zone":"atlas","count":2}, damage]),
    ))
    .unwrap();
    for (facts, reason) in [
        (
            json!({"deathriteDrawSite":true,"deathriteProgram":{"effects":[draw]}}),
            "cannot be mixed",
        ),
        (
            json!({"deathriteProgram":{"selection":{"kind":"unit","unitKind":null,
                "relation":"nearby"},"effects":[draw]}}),
            "declared selection",
        ),
        (program(json!([damage, damage])), "repeats damage"),
        (program(json!([damage, draw, draw])), "draws several cards"),
        (
            program(json!([{"op":"choose-location","relation":"nearby"},
                {"op":"summon-token","token":"token","count":1,
                "destination":"chosen-location"}])),
            "effects[0] is unsupported",
        ),
        (
            program(json!([{"op":"tap","recipients":{"query":{"area":"source",
                "kind":"minion"}}}])),
            "effects[0] is unsupported",
        ),
        (
            program(json!([{"op":"untap","recipients":"bearer"}])),
            "bearer requires an artifact source",
        ),
        (
            program(
                json!([{"op":"damage","amount":{"count":{"area":"source","kind":"minion"}},
                "recipients":here}]),
            ),
            "effects[0] computes its amount",
        ),
        (
            program(json!([{"op":"lose-life","who":"each","amount":{"count":{
                "area":"source","kind":"minion"}}}])),
            "cannot count units for life loss",
        ),
        (
            json!({"deathriteProgram":{"effects":[draw],"extra":1}}),
            "unknown field",
        ),
    ] {
        let error = load(&facts).unwrap_err();
        assert!(error.contains(reason), "{reason}: {error}");
    }
}

#[test]
fn heal_mill_and_life_loss_load_only_without_a_step_that_can_end_the_game() {
    let load = |effects: &[&Value]| {
        Session::new(&manifest(
            &[(
                "body",
                minion(&json!({"deathriteProgram":{"effects":effects}})),
            )],
            &["body", "body", "area"],
            &["body", "body", "body"],
            8,
        ))
        .map(|_| ())
        .map_err(|error| error.to_string())
    };
    let quiet = [
        json!({"op":"heal","who":"controller","amount":1}),
        json!({"op":"mill","who":"controller","zone":"atlas","count":1}),
        json!({"op":"lose-life","who":"each","amount":1}),
    ];
    load(&quiet.iter().collect::<Vec<_>>()).unwrap();
    let ending = [
        json!({"op":"damage","amount":1,"recipients":{"query":{"area":"source","excludeSource":true}}}),
        json!({"op":"draw","zone":"spellbook","count":1}),
        json!({"op":"draw-card"}),
    ];
    for quiet in &quiet {
        for ending in &ending {
            for pair in [[quiet, ending], [ending, quiet]] {
                let error = load(&pair).unwrap_err();
                assert!(error.contains("with a draw or damage"), "{error}");
            }
        }
    }
}
