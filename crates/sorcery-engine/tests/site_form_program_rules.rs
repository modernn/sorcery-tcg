//! A site that turns into a minion form of itself once its controller has enough affinity, and
//! leaves flooded Rubble. Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, event, manifest, minion, pass, play_site, scenario, spell, state,
    summon, unit, with,
};
use serde_json::{Value, json};
use sorcery_engine::contract::ActionRequest;
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

const ATLAS: [&str; 7] = ["egg", "sea", "egg", "sea", "land", "sea", "egg"];

fn hatch(flooded: bool) -> Value {
    let mut rubble = json!({"op":"place-rubble","at":"source"});
    if flooded {
        rubble["flooded"] = json!(true);
    }
    json!({"cost":[],"requires":{"affinity":"water","atLeast":3},
        "program":{"effects":[{"op":"transform-self","form":"beast"}, rubble]}})
}

fn beast() -> Value {
    json!({"cardType":"minion","form":true,"attack":8,"defense":8,"manaCost":null,
        "elements":["water"],"provides":"water","subtypes":["Monster"],
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}})
}

fn cards(extra: &Value) -> Value {
    with(
        json!({
            "egg":{"cardType":"site","elements":["water"],"activatedProgram":hatch(true)},
            "beast":beast(),
            "sea":{"cardType":"site","elements":["water"],
                "siteAffinity":{"air":0,"earth":0,"fire":0,"water":2}},
        }),
        extra,
    )
}

fn transform(session: &mut Session) -> Option<Events> {
    act(session, |d| d["kind"] == "activate-program").map(|(_, events)| events)
}

fn site(session: &Session, cell: &str) -> Value {
    state(session)["realm"]["sites"][cell].clone()
}

fn player(session: &Session, seat: &str) -> Value {
    state(session)["players"][seat].clone()
}

/// North holds the egg at C4 since an earlier turn and has just played a sea at C3.
fn ready(session: &mut Session) -> Option<Value> {
    play_site(session, "egg", "C4")?;
    assert!(transform(session).is_none(), "one water is not three");
    pass(session, "atlas")?;
    play_site(session, "land", "C1")?;
    pass(session, "atlas")?;
    play_site(session, "sea", "C3")?;
    Some(site(session, "C4")["instanceId"].clone())
}

#[test]
fn the_site_becomes_a_minion_that_can_attack_and_leaves_flooded_rubble() {
    let spells = ["plain", "plain", "plain"];
    scenario(&cards(&json!({})), &ATLAS, &spells, |session| {
        let id = ready(session)?;
        assert_eq!(player(session, "north")["mana"], 2);
        checkpoint(session);
        let events = transform(session)?;
        let changed = event(&events, "site-transformed")?;
        assert_eq!(changed["instanceId"], id);
        assert_eq!(changed["formCardId"], "beast");
        assert!(event(&events, "minion-died").is_none());
        assert!(event(&events, "minion-summoned").is_none());
        let beast = unit(session, &id)?;
        assert_eq!(beast["cardId"], "beast");
        assert_eq!(beast["controller"], "north");
        assert_eq!(beast["location"], "C4");
        assert_eq!(beast["region"], "surface");
        assert_eq!(beast["tapped"], false);
        assert_eq!(beast["summoningSickness"], false, "here since before");
        let rubble = site(session, "C4");
        assert_eq!(rubble["rubble"], true);
        assert_ne!(rubble["instanceId"], id);
        assert_eq!(player(session, "north")["mana"], 1, "its mana is lost");
        assert!(transform(session).is_none(), "the form has no ability");
        checkpoint(session);
        assert!(can_attack(session, &id));
        Some(())
    });
}

fn can_attack(session: &Session, id: &Value) -> bool {
    session.legal_actions().unwrap().iter().any(|action| {
        action.descriptor["kind"] == "move-and-attack"
            && action.descriptor.to_string().contains(id.as_str().unwrap())
    })
}

/// A Magic with one unit target.
fn at_unit(effect: &Value) -> Value {
    spell(
        "magic",
        &json!({"effectProgram":{"selection":{"kind":"unit","relation":"anywhere"},
            "effects":[effect]}}),
    )
}

fn cast(session: &mut Session, card: &str, id: &Value) -> Option<Events> {
    act(session, |d| {
        d["cardId"] == card && d.to_string().contains(id.as_str().unwrap())
    })
    .map(|(_, events)| events)
}

#[test]
fn a_site_played_this_turn_becomes_a_minion_with_summoning_sickness() {
    let spells = ["plain", "plain", "plain"];
    scenario(&cards(&json!({})), &ATLAS, &spells, |session| {
        play_site(session, "sea", "C4")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "egg", "C3")?;
        let id = site(session, "C3")["instanceId"].clone();
        checkpoint(session);
        transform(session)?;
        assert_eq!(unit(session, &id)?["summoningSickness"], true);
        assert!(!can_attack(session, &id));
        checkpoint(session);
        pass(session, "atlas")?;
        pass(session, "atlas")?;
        assert_eq!(unit(session, &id)?["summoningSickness"], false);
        assert!(can_attack(session, &id));
        Some(())
    });
}

#[test]
fn the_units_on_and_under_the_site_stay_and_those_that_cannot_swim_drown() {
    let mourn = json!({"effects":[{"op":"draw-card"}]});
    let extra = json!({
        // Land, so that what is under it only gets wet when the Rubble is flooded.
        "egg":{"cardType":"site","elements":["earth"],"activatedProgram":hatch(true)},
        "sea":{"cardType":"site","elements":["water"],
            "siteAffinity":{"air":0,"earth":0,"fire":0,"water":3}},
        "digger":minion(&json!({"burrowing":true,"deathriteProgram":mourn})),
        "newt":minion(&json!({"burrowing":true,"submerge":true})),
    });
    let spells = ["digger", "newt", "plain", "plain"];
    scenario(&cards(&extra), &ATLAS, &spells, |session| {
        play_site(session, "egg", "C4")?;
        let digger = summon(session, "digger", "C4", Some("underground"))?;
        let newt = summon(session, "newt", "C4", Some("underground"))?;
        let atop = summon(session, "plain", "C4", None)?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "sea", "C3")?;
        let id = site(session, "C4")["instanceId"].clone();
        let events = transform(session)?;
        assert!(event(&events, "rubble-created").is_some());
        assert_eq!(state(session)["phase"], "ability-choice", "its Deathrite");
        assert_eq!(unit(session, &id)?["cardId"], "beast");
        assert_eq!(site(session, "C4")["rubble"], true);
        checkpoint(session);
        act(session, |d| d["kind"] == "choose-ability-draw")?;
        assert!(unit(session, &digger).is_none());
        assert_eq!(unit(session, &newt)?["region"], "underwater");
        let atop = unit(session, &atop)?;
        assert_eq!(atop["region"], "surface");
        assert_eq!(atop["location"], "C4");
        assert_eq!(player(session, "north")["avatar"]["location"], "C4");
        assert_eq!(state(session)["phase"], "main");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn dry_rubble_strands_what_lived_in_the_water_of_the_site() {
    let extra = json!({
        "egg":{"cardType":"site","elements":["water"],"activatedProgram":hatch(false)},
        "swimmer":minion(&json!({"submerge":true})),
    });
    let spells = ["swimmer", "plain", "plain"];
    scenario(&cards(&extra), &ATLAS, &spells, |session| {
        play_site(session, "egg", "C4")?;
        let swimmer = summon(session, "swimmer", "C4", Some("underwater"))?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "sea", "C3")?;
        assert!(unit(session, &swimmer).is_some());
        let events = transform(session)?;
        assert!(event(&events, "site-flooded").is_none());
        assert!(unit(session, &swimmer).is_none());
        checkpoint(session);
        Some(())
    });
}

/// The sea gives two water and the beast one.
#[test]
fn the_minion_keeps_giving_affinity_until_it_dies_and_is_the_site_again() {
    let extra = json!({
        "deep":with(minion(&json!({})),
            &json!({"thresholds":{"air":0,"earth":0,"fire":0,"water":3}})),
        "bolt":at_unit(&json!({"op":"damage","recipients":"target","amount":8})),
    });
    let spells = ["deep", "bolt", "deep", "plain"];
    let deep = |session: &Session| {
        session.legal_actions().unwrap().iter().any(|action| {
            action.descriptor["kind"] == "summon-minion" && action.descriptor["cardId"] == "deep"
        })
    };
    scenario(&cards(&extra), &ATLAS, &spells, |session| {
        let id = ready(session)?;
        if !deep(session) {
            return None;
        }
        transform(session)?;
        assert!(deep(session), "Rubble gives none, the beast gives one");
        let events = cast(session, "bolt", &id)?;
        assert_eq!(event(&events, "minion-died")?["instanceId"], id);
        assert!(!deep(session));
        let north = player(session, "north");
        let dead: Vec<_> = north["cemetery"]
            .as_array()?
            .iter()
            .filter(|card| card["instanceId"] == id)
            .collect();
        assert_eq!(dead.len(), 1);
        assert_eq!(dead[0]["cardId"], "egg");
        assert_eq!(north["mana"], 1);
        assert_eq!(site(session, "C4")["rubble"], true);
        checkpoint(session);
        Some(())
    });
}

#[test]
fn the_rubble_stays_flooded_until_a_site_replaces_it() {
    let spells = ["plain", "plain", "plain"];
    let wet = |session: &Session| {
        let state = state(session);
        state["siteFloods"].as_array().map_or(0, Vec::len)
    };
    scenario(&cards(&json!({})), &ATLAS, &spells, |session| {
        ready(session)?;
        let events = transform(session)?;
        assert_eq!(event(&events, "site-flooded")?["duration"], "lasting");
        assert_eq!(wet(session), 1);
        pass(session, "atlas")?;
        pass(session, "atlas")?;
        assert_eq!(wet(session), 1, "turns do not end it");
        checkpoint(session);
        play_site(session, "land", "C4")?;
        assert_eq!(wet(session), 0);
        assert!(site(session, "C4")["rubble"].is_null());
        checkpoint(session);
        Some(())
    });
}

#[test]
fn mana_already_spent_is_owed_after_the_site_is_gone() {
    let extra = json!({"dear":with(minion(&json!({})), &json!({"manaCost":2}))});
    let spells = ["dear", "dear", "plain"];
    scenario(&cards(&extra), &ATLAS, &spells, |session| {
        let id = ready(session)?;
        summon(session, "dear", "C3", None)?;
        transform(session)?;
        assert_eq!(player(session, "north")["mana"], 0);
        assert_eq!(player(session, "north")["manaDeficit"], 1);
        assert!(unit(session, &id).is_some());
        checkpoint(session);
        pass(session, "atlas")?;
        pass(session, "atlas")?;
        assert_eq!(player(session, "north")["mana"], 1, "one site is left");
        Some(())
    });
}

/// Whether the card would come back as the site is not settled, so the game stops there.
#[test]
fn returning_the_minion_to_hand_stops_as_unsupported() {
    let extra = json!({"recall":spell("magic", &json!({"returnTargetMinionToOwnerHand":true}))});
    let spells = ["recall", "recall", "plain"];
    scenario(&cards(&extra), &ATLAS, &spells, |session| {
        let id = ready(session)?;
        transform(session)?;
        let action = session
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|action| {
                action.descriptor["cardId"] == "recall"
                    && action.descriptor.to_string().contains(id.as_str().unwrap())
            })?;
        let error = session
            .step(ActionRequest {
                action_id: action.action_id.to_string(),
                seat: action.seat,
                state_version: action.state_version,
            })
            .expect_err("an unsettled return")
            .to_string();
        assert!(
            error.contains("returning a site that became a minion"),
            "{error}"
        );
        Some(())
    });
}

#[test]
fn other_forms_steps_costs_and_places_are_refused_at_load() {
    let refused = |extra: Value, atlas: &[&str], expected: &str| {
        let encoded = manifest(1, &cards(&extra), atlas, &["plain", "plain", "plain"]);
        let error = Game::from_manifest_json(&encoded)
            .expect_err("unsettled form admitted")
            .to_string();
        assert!(error.contains(expected), "{expected}: {error}");
    };
    let egg = |program: &Value| json!({"egg":{"cardType":"site","elements":["water"],"activatedProgram":program}});
    let steps = |effects: Value| egg(&json!({"program":{"effects":effects}}));
    let turn = json!({"op":"transform-self","form":"beast"});
    let rubble = json!({"op":"place-rubble","at":"source","flooded":true});
    for (effects, expected) in [
        (json!([turn]), "does only transform-self and then"),
        (json!([rubble, turn]), "does only transform-self and then"),
        (
            json!([turn, rubble, {"op":"draw-card"}]),
            "does only transform-self and then",
        ),
        (
            json!([turn, {"op":"place-rubble","at":"target"}]),
            "must be the word",
        ),
        (
            json!([turn, {"op":"place-rubble","at":"source","owner":"x"}]),
            "unknown field",
        ),
        (
            json!([{"op":"transform-self","form":"plain"}, rubble]),
            "must reference a minion form",
        ),
        (json!([{"op":"transform-self"}, rubble]), "missing field"),
        (json!([rubble]), "needs a cost or"),
    ] {
        refused(steps(effects), &ATLAS, expected);
    }
    for (field, value) in [
        ("cost", json!([{"cost":"sacrifice-self"}])),
        ("limit", json!("once-per-turn")),
    ] {
        let mut program = hatch(true);
        program[field] = value;
        refused(egg(&program), &ATLAS, "no cost or limit");
    }
    for (extra, expected) in [
        (json!({"charge":true}), "charge"),
        (json!({"token":true}), "token"),
        (json!({"manaCost":0}), "must be null"),
        (
            json!({"thresholds":{"air":0,"earth":0,"fire":0,"water":1}}),
            "must be zero",
        ),
    ] {
        refused(json!({"beast":with(beast(), &extra)}), &ATLAS, expected);
    }
    for field in ["elements", "subtypes"] {
        let mut form = beast();
        form.as_object_mut().unwrap().remove(field);
        refused(json!({"beast":form}), &ATLAS, "is required");
    }
    refused(
        json!({"twin":{"cardType":"site","elements":["water"],"activatedProgram":hatch(true)}}),
        &["egg", "sea", "land", "twin"],
        "belongs to more than one site",
    );
    refused(
        json!({"egg":{"cardType":"site","elements":["water"],"activatedProgram":hatch(true),
            "cannotBeMovedDestroyedOrModified":true}}),
        &ATLAS,
        "cannot be modified cannot transform",
    );
    let flood = json!([{"op":"choose-site","area":"adjacent-to-source"},
        {"op":"flood-site","site":"chosen","duration":"lasting"}]);
    refused(
        egg(&json!({"limit":"once-per-turn","program":{"effects":flood}})),
        &ATLAS,
        "lasting is only for new Rubble",
    );
    refused(
        json!({"plain":minion(&json!({"activatedProgram":{"cost":[{"cost":"tap"}],
            "program":{"effects":[turn, rubble]}}}))}),
        &ATLAS,
        "unsupported for activated programs",
    );
    let encoded = manifest(1, &cards(&json!({})), &ATLAS, &["plain", "plain", "beast"]);
    assert!(
        Game::from_manifest_json(&encoded).is_err(),
        "a form is no card"
    );
}
