//! Choosing a unit measured from the declared site rather than from the caster.
//! Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, event, manifest, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

const MIXED: [&str; 6] = ["lake", "land", "lake", "land", "lake", "land"];

const LONG: [&str; 10] = [
    "lake", "land", "lake", "land", "lake", "land", "lake", "land", "lake", "land",
];

/// One damage to a unit chosen near the target water site, then a site draw.
fn drag() -> Value {
    json!({"selection":{"kind":"site","relation":"anywhere","terrain":"water"},
        "effects":[
            {"op":"choose-unit","relation":"adjacent","from":"target"},
            {"op":"damage","amount":1,"recipients":"chosen"},
            {"op":"draw","zone":"atlas","count":1}]})
}

fn cards(extra: &Value) -> Value {
    common::with(
        json!({"lake":{"cardType":"site","elements":["water"]},
            "drag":spell("magic", &json!({"effectProgram":drag()}))}),
        extra,
    )
}

fn units(session: &Session) -> Vec<Value> {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .map(|action| {
            assert_eq!(action.descriptor["kind"], "choose-ability");
            action.descriptor["target"]["instanceId"].clone()
        })
        .collect()
}

fn avatar_id(session: &Session, seat: &str) -> Value {
    state(session)["players"][seat]["avatar"]["card"]["instanceId"].clone()
}

#[test]
fn whoever_stands_on_or_beside_the_target_can_be_chosen_wherever_the_caster_is() {
    let cards = cards(&json!({"hidden":minion(&json!({"stealth":true})),
        "swimmer":minion(&json!({"submerge":true}))}));
    scenario(
        &cards,
        &MIXED,
        &["drag", "hidden", "swimmer", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "lake", "C1")?;
            let hidden = summon(session, "hidden", "C1", None)?;
            let below = summon(session, "swimmer", "C1", Some("underwater"))?;
            let far = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            act(session, |d| {
                d["kind"] == "cast-magic" && d["targetLocation"]["cell"] == "C1"
            })?;
            // Neither targeted nor near North's Avatar, who casts from C4.
            let offered = units(session);
            assert_eq!(offered.len(), 2);
            assert!(offered.contains(&hidden));
            assert!(offered.contains(&avatar_id(session, "south")));
            checkpoint(session);
            let (_, events) = act(session, |d| {
                d["kind"] == "choose-ability" && d["target"]["instanceId"] == hidden
            })?;
            assert!(event(&events, "site-drawn").is_some());
            assert_eq!(unit(session, &hidden)?["damage"], 1);
            for other in [&below, &far] {
                assert_eq!(unit(session, other)?["damage"], 0);
            }
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_neighbouring_square_counts_and_a_diagonal_one_does_not() {
    scenario(
        &cards(&json!({})),
        &LONG,
        &["drag", "plain", "plain"],
        |session| {
            play_site(session, "lake", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C2")?;
            pass(session, "atlas")?;
            play_site(session, "land", "B3")?;
            let beside = summon(session, "plain", "C3", None)?;
            let diagonal = summon(session, "plain", "B3", None)?;
            act(session, |d| {
                d["kind"] == "cast-magic" && d["targetLocation"]["cell"] == "C4"
            })?;
            let offered = units(session);
            assert!(offered.contains(&beside));
            // The caster on the target itself is a legal choice.
            assert!(offered.contains(&avatar_id(session, "north")));
            assert!(!offered.contains(&diagonal));
            Some(())
        },
    );
}

#[test]
fn a_protected_target_leaves_nobody_to_choose_and_the_rest_goes_on() {
    let cards = cards(&json!({
        "bless":spell("magic", &json!({"wardNearbyMinionOrSite":true}))}));
    scenario(&cards, &MIXED, &["drag", "bless", "plain"], |session| {
        play_site(session, "lake", "C4")?;
        let site = state(session)["realm"]["sites"]["C4"]["instanceId"].clone();
        act(session, |d| {
            d["kind"] == "cast-magic"
                && d["cardId"] == "bless"
                && d.to_string().contains(site.as_str().unwrap())
        })?;
        let mine = summon(session, "plain", "C4", None)?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        let (_, events) = act(session, |d| {
            d["kind"] == "cast-magic" && d["targetLocation"]["cell"] == "C4"
        })?;
        assert!(event(&events, "ward-broken").is_some());
        assert!(event(&events, "site-drawn").is_some());
        assert_eq!(state(session)["phase"], "main");
        assert_eq!(unit(session, &mine)?["damage"], 0);
        checkpoint(session);
        Some(())
    });
}

#[test]
fn an_empty_neighbourhood_asks_nothing() {
    scenario(
        &cards(&json!({})),
        &LONG,
        &["drag", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C2")?;
            pass(session, "atlas")?;
            play_site(session, "land", "B3")?;
            pass(session, "atlas")?;
            play_site(session, "lake", "B2")?;
            pass(session, "atlas")?;
            let (_, events) = act(session, |d| {
                d["kind"] == "cast-magic" && d["targetLocation"]["cell"] == "B2"
            })?;
            assert!(event(&events, "site-drawn").is_some());
            assert_eq!(state(session)["phase"], "main");
            Some(())
        },
    );
}

#[test]
fn admission_needs_a_declared_place_and_a_distance() {
    let loads = |change: &dyn Fn(&mut Value)| {
        let mut program = drag();
        change(&mut program);
        let cards = json!({"drag":spell("magic", &json!({"effectProgram":program}))});
        Game::from_manifest_json(&manifest(
            1,
            &cards,
            &["land"; 6],
            &["drag", "plain", "plain"],
        ))
        .is_ok()
    };
    assert!(loads(&|_| ()));
    assert!(loads(
        &|program| program["selection"] = json!({"kind":"location","relation":"nearby"})
    ));
    for selection in [
        Value::Null,
        json!({"kind":"unit","unitKind":null,"relation":"nearby"}),
    ] {
        assert!(!loads(&|program| program["selection"] = selection.clone()));
    }
    for (key, value) in [
        ("relation", json!("anywhere")),
        ("from", json!("chosen")),
        ("from", Value::Null),
        ("from", json!({"target":null})),
        ("near", json!("target")),
    ] {
        assert!(
            !loads(&|program| program["effects"][0][key] = value.clone()),
            "{key} {value}"
        );
    }
}

#[test]
fn only_magic_and_activated_programs_measure_from_the_target() {
    let mut program = drag();
    program["selection"] = json!({"kind":"location","relation":"nearby"});
    let loads = |extra: Value| {
        let cards = json!({"bearer":minion(&extra)});
        Game::from_manifest_json(&manifest(
            1,
            &cards,
            &["land"; 6],
            &["bearer", "plain", "plain"],
        ))
        .is_ok()
    };
    assert!(loads(
        json!({"activatedProgram":{"cost":[{"cost":"tap"}],"program":program}})
    ));
    for entry in [
        "genesisProgram",
        "deathriteProgram",
        "atEndOfControllerTurnProgram",
    ] {
        assert!(!loads(json!({entry:program})), "{entry}");
    }
}

#[test]
fn flyers_count_and_an_earlier_choice_is_forgotten() {
    // The first choice hurts the caster; the second must not fall back on it.
    let twice = json!({"selection":{"kind":"site","relation":"anywhere","terrain":"water"},
        "effects":[
            {"op":"choose-unit","relation":"anywhere","kind":"avatar","alliedOnly":true},
            {"op":"damage","amount":1,"recipients":"chosen"},
            {"op":"choose-unit","relation":"adjacent","from":"target","kind":"minion"},
            {"op":"damage","amount":2,"recipients":"chosen"}]});
    let cards = json!({"lake":{"cardType":"site","elements":["water"]},
        "twice":spell("magic", &json!({"effectProgram":twice})),
        "bird":minion(&json!({"airborne":true}))});
    for with_bird in [true, false] {
        scenario(&cards, &MIXED, &["twice", "bird", "plain"], |session| {
            play_site(session, "lake", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            let bird = if with_bird {
                Some(summon(session, "bird", "C4", None)?)
            } else {
                None
            };
            act(session, |d| {
                d["kind"] == "cast-magic" && d["targetLocation"]["cell"] == "C4"
            })?;
            let north = avatar_id(session, "north");
            assert_eq!(units(session), [north]);
            act(session, |d| d["kind"] == "choose-ability")?;
            if let Some(bird) = bird {
                assert_eq!(units(session), [bird.clone()]);
                act(session, |d| d["kind"] == "choose-ability")?;
                assert_eq!(unit(session, &bird)?["damage"], 2);
            }
            assert_eq!(state(session)["phase"], "main");
            assert_eq!(state(session)["players"]["north"]["avatar"]["life"], 19);
            checkpoint(session);
            Some(())
        });
    }
}

/// The TypeScript loader reads the same file in choose-unit-near-target-program.test.ts.
#[test]
fn the_shared_magic_programs_are_accepted_and_refused_as_in_typescript() {
    let shared: Value = serde_json::from_str(include_str!(
        "../../../tests/engine/fixtures/magic-program-admission.json"
    ))
    .unwrap();
    for (verdict, wanted) in [("accepted", true), ("refused", false)] {
        for (name, program) in shared[verdict].as_object().unwrap() {
            let cards = json!({"drag":spell("magic", &json!({"effectProgram":program}))});
            let loaded = Game::from_manifest_json(&manifest(
                1,
                &cards,
                &["land"; 6],
                &["drag", "plain", "plain"],
            ));
            assert_eq!(loaded.is_ok(), wanted, "{name}: {:?}", loaded.err());
        }
    }
}

#[test]
fn a_large_unit_is_offered_once_however_many_of_its_squares_are_near() {
    let cards = cards(&json!({"whale":minion(&json!({"occupiesSquareArea":2}))}));
    scenario(&cards, &LONG, &["drag", "whale", "plain"], |session| {
        play_site(session, "lake", "C4")?;
        for (theirs, mine) in [("C1", "C3"), ("C2", "B4"), ("B1", "B3")] {
            pass(session, "atlas")?;
            play_site(session, "land", theirs)?;
            pass(session, "atlas")?;
            play_site(session, "land", mine)?;
        }
        let (whale, _) = act(session, |d| {
            d["kind"] == "summon-minion" && d["cardId"] == "whale" && d["cells"][3] == "C4"
        })?;
        act(session, |d| {
            d["kind"] == "cast-magic" && d["targetLocation"]["cell"] == "C4"
        })?;
        let offered = units(session);
        let whale = &whale["cardInstanceId"];
        assert_eq!(offered.iter().filter(|id| *id == whale).count(), 1);
        act(session, |d| d["target"]["instanceId"] == *whale)?;
        assert_eq!(unit(session, whale)?["damage"], 1);
        checkpoint(session);
        Some(())
    });
}

#[test]
fn the_casters_own_ward_does_not_protect_the_place() {
    let cards = cards(&json!({
        "bless":spell("magic", &json!({"wardNearbyMinionOrSite":true}))}));
    scenario(&cards, &MIXED, &["drag", "bless", "plain"], |session| {
        play_site(session, "lake", "C4")?;
        let site = state(session)["realm"]["sites"]["C4"]["instanceId"].clone();
        act(session, |d| {
            d["cardId"] == "bless" && d.to_string().contains(site.as_str().unwrap())
        })?;
        let mine = summon(session, "plain", "C4", None)?;
        act(session, |d| {
            d["kind"] == "cast-magic" && d["targetLocation"]["cell"] == "C4"
        })?;
        assert!(units(session).contains(&mine));
        let (_, events) = act(session, |d| d["target"]["instanceId"] == mine)?;
        assert!(event(&events, "ward-broken").is_none());
        assert_eq!(unit(session, &mine)?["damage"], 1);
        Some(())
    });
}
