//! One own step inside a body of water, as a site's Genesis.
//! Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, event, manifest, minion, pass, play_site, scenario, spell, state,
    summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

fn program() -> Value {
    json!({"selection":{"kind":"unit","relation":"source-body-of-water"},
        "effects":[{"op":"step","recipients":"target","within":"body-of-water","layer":"same"}]})
}

fn cards(extra: &Value) -> Value {
    json!({"lake":{"cardType":"site","elements":["water"]},
        "current":{"cardType":"site","elements":["water"],"genesisProgram":program()},
        "guest":minion(extra)})
}

const ATLAS: [&str; 6] = ["lake", "lake", "lake", "land", "current", "current"];
const SPELLS: [&str; 4] = ["guest", "guest", "plain", "plain"];

fn target(session: &mut Session, id: &Value) -> Option<Events> {
    act(session, |d| d.to_string().contains(id.as_str().unwrap())).map(|(_, events)| events)
}

fn stepped(events: &Events) -> usize {
    let steps = events.iter().filter(|(kind, _)| kind == "unit-stepped");
    steps.count()
}

fn squares(session: &Session) -> Vec<String> {
    let actions = session.legal_actions().unwrap();
    let mut cells: Vec<_> = actions
        .iter()
        .filter(|action| action.descriptor["kind"] == "choose-ability-location")
        .map(|action| {
            let location = &action.descriptor["location"];
            format!(
                "{} {}",
                location["cell"].as_str().unwrap(),
                location["region"].as_str().unwrap()
            )
        })
        .collect();
    cells.sort();
    cells
}

/// North holds water at C4 and C3 and South at C1; `guest` stands at C3 when `current` joins
/// at `cell`.
fn lake(session: &mut Session, region: Option<&str>, cell: &str) -> Option<(Value, Events)> {
    play_site(session, "lake", "C4")?;
    pass(session, "atlas")?;
    play_site(session, "lake", "C1")?;
    pass(session, "atlas")?;
    play_site(session, "lake", "C3")?;
    let guest = summon(session, "guest", "C3", region)?;
    pass(session, "atlas")?;
    pass(session, "atlas")?;
    let events = play_site(session, "current", cell)?;
    Some((guest, events))
}

#[test]
fn the_controller_picks_one_step_in_the_same_layer() {
    for (extra, region, layer) in [
        (json!({}), None, "surface"),
        (json!({"submerge":true}), Some("underwater"), "underwater"),
    ] {
        scenario(&cards(&extra), &ATLAS, &SPELLS, |session| {
            // C2 joins C4, C3 and C1 into one body of water.
            let (guest, _) = lake(session, region, "C2")?;
            let events = target(session, &guest)?;
            assert_eq!(stepped(&events), 0);
            assert_eq!(
                squares(session),
                [format!("C2 {layer}"), format!("C4 {layer}")],
                "no staying, no other layer, no land"
            );
            checkpoint(session);
            let (_, events) = act(session, |d| {
                d["kind"] == "choose-ability-location" && d["location"]["cell"] == "C2"
            })?;
            assert_eq!(event(&events, "unit-stepped")?["to"]["cell"], "C2");
            let guest = unit(session, &guest)?;
            assert_eq!(guest["location"], "C2");
            assert_eq!(guest["region"], layer);
            assert_eq!(state(session)["phase"], "main");
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn a_step_in_any_layer_follows_the_units_own_abilities() {
    for (extra, deep) in [(json!({}), false), (json!({"submerge":true}), true)] {
        let mut all = cards(&extra);
        all["current"]["genesisProgram"]["effects"][0]["layer"] = json!("any");
        scenario(&all, &ATLAS, &SPELLS, |session| {
            let (guest, _) = lake(session, None, "C2")?;
            target(session, &guest)?;
            let mut expected = vec!["C2 surface", "C4 surface"];
            if deep {
                expected.insert(1, "C3 underwater");
            }
            assert_eq!(squares(session), expected);
            checkpoint(session);
            act(session, |d| {
                d["kind"] == "choose-ability-location"
                    && d["location"]["region"] == if deep { "underwater" } else { "surface" }
            })?;
            assert_eq!(
                unit(session, &guest)?["region"],
                if deep { "underwater" } else { "surface" }
            );
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn an_avatar_and_an_enemy_can_step() {
    scenario(&cards(&json!({})), &ATLAS, &SPELLS, |session| {
        lake(session, None, "C2")?;
        let avatar = state(session)["players"]["south"]["avatar"]["card"]["instanceId"].clone();
        // The Avatar at C1 has one way to go.
        let events = target(session, &avatar)?;
        assert_eq!(stepped(&events), 1);
        assert_eq!(
            state(session)["players"]["south"]["avatar"]["location"],
            "C2"
        );
        checkpoint(session);
        Some(())
    });
}

#[test]
fn an_immobile_unit_stays_and_a_flyer_may_go_diagonally() {
    scenario(
        &cards(&json!({"immobile":true})),
        &ATLAS,
        &SPELLS,
        |session| {
            let (guest, _) = lake(session, None, "C2")?;
            let events = target(session, &guest)?;
            assert_eq!(stepped(&events), 0);
            assert_eq!(unit(session, &guest)?["location"], "C3");
            assert_eq!(state(session)["phase"], "main");
            Some(())
        },
    );
    scenario(
        &cards(&json!({"airborne":true})),
        &ATLAS,
        &SPELLS,
        |session| {
            let (guest, _) = lake(session, None, "B4")?;
            target(session, &guest)?;
            assert_eq!(squares(session), ["B4 surface", "C4 surface"]);
            Some(())
        },
    );
}

#[test]
fn a_unit_outside_the_water_is_no_target() {
    scenario(&cards(&json!({})), &ATLAS, &SPELLS, |session| {
        play_site(session, "land", "C4")?;
        let guest = summon(session, "guest", "C4", None)?;
        pass(session, "atlas")?;
        play_site(session, "lake", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "current", "C3")?;
        // Nobody is in the water, so nothing is asked.
        assert_eq!(state(session)["phase"], "main");
        assert_eq!(unit(session, &guest)?["location"], "C4");
        Some(())
    });
}

#[test]
fn an_enemy_ward_stops_the_step() {
    scenario(&cards(&json!({"ward":true})), &ATLAS, &SPELLS, |session| {
        play_site(session, "lake", "C4")?;
        pass(session, "atlas")?;
        play_site(session, "lake", "C1")?;
        let guest = summon(session, "guest", "C1", None)?;
        pass(session, "atlas")?;
        play_site(session, "lake", "C3")?;
        pass(session, "atlas")?;
        pass(session, "atlas")?;
        play_site(session, "current", "C2")?;
        let events = target(session, &guest)?;
        assert_eq!(stepped(&events), 0);
        let guest = unit(session, &guest)?;
        assert_eq!(guest["location"], "C1");
        assert_eq!(guest["warded"], false);
        Some(())
    });
}

#[test]
fn a_step_loads_only_as_a_site_genesis() {
    let load = |field: &str, base: Value, program: &Value| {
        let mut card = base;
        card[field] = program.clone();
        let site = card["cardType"] == "site";
        let atlas = if site { ["mover"; 4] } else { ["land"; 4] };
        let spells = if site { ["plain"; 4] } else { ["mover"; 4] };
        let mut all = json!({ "mover": card });
        if site {
            all.as_object_mut().unwrap().remove("land");
        }
        let text = manifest(1, &all, &atlas, &spells);
        Game::from_manifest_json(&text)
            .map(|_| ())
            .map_err(|error| error.to_string())
    };
    let site = || json!({"cardType":"site","elements":["water"]});
    let refused = |field: &str, base: Value, program: &Value| {
        let error = load(field, base, program).unwrap_err();
        assert!(error.contains(field), "{error}");
        error
    };
    for (path, value) in [
        ("layer", json!("other")),
        ("layer", Value::Null),
        ("within", json!("realm")),
        ("recipients", json!("source")),
        ("recipients", json!("chosen")),
        ("may", json!(true)),
    ] {
        let mut bad = program();
        bad["effects"][0][path] = value;
        refused("genesisProgram", site(), &bad);
    }
    for field in ["layer", "within", "recipients"] {
        let mut bad = program();
        bad["effects"][0].as_object_mut().unwrap().remove(field);
        refused("genesisProgram", site(), &bad);
    }
    let mut far = program();
    far["selection"]["relation"] = json!("anywhere");
    let error = refused("genesisProgram", site(), &far);
    assert!(error.contains("body of water"), "{error}");
    let mut optional = program();
    optional["optionalSelection"] = json!(true);
    refused("genesisProgram", site(), &optional);
    let mut more = program();
    more["effects"] = json!([program()["effects"][0], program()["effects"][0]]);
    refused("genesisProgram", site(), &more);
    for field in [
        "genesisProgram",
        "atStartOfControllerTurnProgram",
        "atEndOfControllerTurnProgram",
        "deathriteProgram",
    ] {
        refused(field, minion(&json!({})), &program());
    }
    let error = refused("effectProgram", spell("magic", &json!({})), &program());
    assert!(error.contains("source-body-of-water"), "{error}");
    let choose = json!({"effects":[{"op":"choose-unit","relation":"source-body-of-water"},
        {"op":"untap","recipients":"chosen"}]});
    refused("effectProgram", spell("magic", &json!({})), &choose);
}
