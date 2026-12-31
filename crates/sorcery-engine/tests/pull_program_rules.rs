//! Pulls as card data: one forced step for every unit at once.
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

fn lake() -> Value {
    json!({"cardType":"site","elements":["water"]})
}

/// Pulls one chosen unit toward the target site, then draws a site.
fn tow() -> Value {
    spell(
        "magic",
        &json!({"effectProgram":{
            "selection":{"kind":"site","relation":"anywhere"},
            "effects":[
                {"op":"choose-unit","relation":"anywhere"},
                {"op":"pull","recipients":"chosen","toward":"target","through":"region"},
                {"op":"draw","zone":"atlas","count":1}]}}),
    )
}

fn at(session: &Session, id: &Value) -> (String, String) {
    let unit = unit(session, id).expect("unit in the realm");
    (
        unit["location"].as_str().unwrap().to_owned(),
        unit["region"].as_str().unwrap().to_owned(),
    )
}

fn surface(cell: &str) -> (String, String) {
    (cell.to_owned(), "surface".to_owned())
}

fn pulled(events: &Events) -> usize {
    events
        .iter()
        .filter(|(kind, _)| kind == "unit-pulled")
        .count()
}

/// Casts `tow` at `site` and picks the unit; the pull itself then resolves.
fn cast_tow(session: &mut Session, site: &str, chosen: &Value) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == "tow" && d["targetLocation"]["cell"] == site
    })?;
    act(session, |d| {
        d["kind"] == "choose-ability" && d["target"]["instanceId"] == *chosen
    })
    .map(|(_, events)| events)
}

#[test]
fn a_spell_pulls_the_chosen_unit_one_square() {
    let cards = json!({"lake":lake(), "tow":tow()});
    let atlas = ["lake", "lake", "lake", "lake", "lake", "land"];
    scenario(
        &cards,
        &atlas,
        &["tow", "tow", "plain", "plain"],
        |session| {
            play_site(session, "lake", "C4")?;
            let plain = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "lake", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "lake", "C3")?;
            let events = cast_tow(session, "C3", &plain)?;
            let event = event(&events, "unit-pulled")?;
            assert_eq!(event["from"], json!({"cell":"C4","region":"surface"}));
            assert_eq!(event["to"], json!({"cell":"C3","region":"surface"}));
            assert!(events.iter().any(|(kind, _)| kind == "site-drawn"));
            assert_eq!(at(session, &plain), surface("C3"));
            // Already there: nothing moves and the rest still happens.
            let events = cast_tow(session, "C3", &plain)?;
            assert_eq!(pulled(&events), 0);
            assert!(events.iter().any(|(kind, _)| kind == "site-drawn"));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn an_avatar_can_be_pulled() {
    let cards = json!({"lake":lake(), "tow":tow()});
    scenario(
        &cards,
        &["lake", "lake", "lake", "lake", "lake", "land"],
        &["tow", "plain", "plain"],
        |session| {
            play_site(session, "lake", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "lake", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "lake", "C3")?;
            let avatar = state(session)["players"]["north"]["avatar"]["card"]["instanceId"].clone();
            let events = cast_tow(session, "C3", &avatar)?;
            assert_eq!(pulled(&events), 1);
            assert_eq!(
                state(session)["players"]["north"]["avatar"]["location"],
                "C3"
            );
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_guarded_pass_stops_a_pull() {
    let cards = json!({"tow":tow(), "pass":{"cardType":"site","elements":["earth"],
            "blocksGroundMinionEntryWhileMinionAtop":true},
        "bird":minion(&json!({"airborne":true}))});
    let atlas = ["land", "pass", "land", "pass"];
    for (card, moves) in [("plain", 0), ("bird", 1)] {
        scenario(
            &cards,
            &atlas,
            &["tow", "bird", "plain", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                let unit = summon(session, card, "C4", None)?;
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                pass(session, "spellbook")?;
                play_site(session, "pass", "C3")?;
                summon(session, "plain", "C3", None)?;
                let events = cast_tow(session, "C3", &unit)?;
                assert_eq!(pulled(&events), moves);
                assert!(events.iter().any(|(kind, _)| kind == "site-drawn"));
                Some(())
            },
        );
    }
}

#[test]
fn an_enemy_ward_on_the_target_stops_only_the_pull() {
    let cards = json!({"tow":tow(),
        "bless":spell("magic", &json!({"wardNearbyMinionOrSite":true}))});
    for enemy in [true, false] {
        scenario(
            &cards,
            &["land"; 6],
            &["tow", "bless", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                let plain = summon(session, "plain", "C4", None)?;
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C3")?;
                let site = state(session)["realm"]["sites"]["C3"]["instanceId"].clone();
                act(session, |d| {
                    d["kind"] == "cast-magic"
                        && d["cardId"] == "bless"
                        && d.to_string().contains(site.as_str().unwrap())
                })?;
                if enemy {
                    pass(session, "atlas")?;
                }
                let events = cast_tow(session, "C3", &plain)?;
                assert_eq!(pulled(&events), usize::from(!enemy));
                assert!(event(&events, "site-drawn").is_some());
                let cell = if enemy { "C4" } else { "C3" };
                assert_eq!(at(session, &plain), surface(cell));
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_pull_loads_only_where_it_is_worked_out() {
    let load = |field: &str, base: Value, program: &Value| {
        let mut card = base;
        card[field] = program.clone();
        let (atlas, spell) = if card["cardType"] == "site" {
            ("mover", "plain")
        } else {
            ("land", "mover")
        };
        let mut cards = json!({ "mover": card });
        if atlas == "mover" {
            cards["land"] = Value::Null;
            cards.as_object_mut().unwrap().remove("land");
        }
        let spells = [spell, spell, "plain", "plain"];
        let atlas = [atlas, atlas, "land", "land"];
        Game::from_manifest_json(&manifest(1, &cards, &atlas, &spells))
            .map(|_| ())
            .map_err(|error| error.to_string())
    };
    let good = tow()["effectProgram"].clone();
    let magic = || spell("magic", &json!({}));
    load("effectProgram", magic(), &good).unwrap();
    for (field, value) in [
        ("toward", json!("source")),
        ("toward", json!("chosen")),
        ("toward", json!({"target":null})),
        ("through", json!("straight")),
        ("through", Value::Null),
        ("recipients", json!("source")),
        ("recipients", json!("target")),
        ("far", json!(true)),
    ] {
        let mut bad = good.clone();
        bad["effects"][1][field] = value;
        assert!(load("effectProgram", magic(), &bad).is_err(), "{field}");
    }
    for field in ["toward", "through", "recipients"] {
        let mut bad = good.clone();
        bad["effects"][1].as_object_mut().unwrap().remove(field);
        assert!(load("effectProgram", magic(), &bad).is_err(), "{field}");
    }
    let mut bad = good.clone();
    bad["selection"] = json!({"kind":"location","relation":"anywhere"});
    let error = load("effectProgram", magic(), &bad).unwrap_err();
    assert!(error.contains("requires site selection"), "{error}");
    let toward_source = json!({"effects":[{"op":"pull","toward":"source","through":"region",
        "recipients":{"query":{"area":"source","kind":"minion"}}}]});
    for field in [
        "genesisProgram",
        "atStartOfControllerTurnProgram",
        "atEndOfControllerTurnProgram",
        "deathriteProgram",
    ] {
        let error = load(field, minion(&json!({})), &toward_source).unwrap_err();
        assert!(error.contains("pull"), "{field}: {error}");
    }
    let site = json!({"cardType":"site","elements":["water"]});
    assert!(load("genesisProgram", site, &toward_source).is_err());
}

/// One of the large minion's squares could also lead over an empty corner to the target.
#[test]
fn a_large_unit_beside_the_target_ignores_ways_through_the_void() {
    let cards = json!({"tow":tow(), "lake":lake(),
        "whale":minion(&json!({"occupiesSquareArea":2}))});
    let atlas = [
        "land", "land", "land", "land", "lake", "land", "land", "land",
    ];
    scenario(&cards, &atlas, &["tow", "whale", "plain"], |session| {
        play_site(session, "land", "C4")?;
        for (site, cell, theirs) in [
            ("land", "C3", "C1"),
            ("land", "B3", "B1"),
            ("land", "B4", "D1"),
            ("lake", "D3", "A1"),
        ] {
            pass(session, "atlas")?;
            play_site(session, "land", theirs).or_else(|| play_site(session, "lake", theirs))?;
            pass(session, "atlas")?;
            play_site(session, site, cell)?;
        }
        let whale = act(session, |d| {
            d["kind"] == "summon-minion" && d["cardId"] == "whale"
        })?
        .0["cardInstanceId"]
            .clone();
        let before = at(session, &whale);
        let events = cast_tow(session, "D3", &whale)?;
        // The square beside D3 can't bring the whole minion along: D4 has no site.
        assert_eq!(pulled(&events), 0);
        assert_eq!(at(session, &whale), before);
        checkpoint(session);
        Some(())
    });
}

/// B4 is land, so it is a site the straight way crosses, not the void.
#[test]
#[should_panic(expected = "a pull whose straight and connected routes differ is unresolved")]
fn an_underwater_pull_does_not_ignore_a_way_under_land() {
    let cards = json!({"tow":tow(), "lake":lake(), "fish":minion(&json!({"submerge":true}))});
    let atlas = [
        "lake", "lake", "lake", "land", "land", "land", "land", "land",
    ];
    scenario(&cards, &atlas, &["tow", "fish", "plain"], |session| {
        play_site(session, "lake", "C4")?;
        for (site, cell, theirs) in [
            ("lake", "C3", "C1"),
            ("land", "B4", "C2"),
            ("lake", "B3", "B1"),
        ] {
            pass(session, "atlas")?;
            play_site(session, "land", theirs).or_else(|| play_site(session, "lake", theirs))?;
            pass(session, "atlas")?;
            play_site(session, site, cell)?;
        }
        let fish = summon(session, "fish", "C4", Some("underwater"))?;
        cast_tow(session, "B3", &fish).map(|_| ())
    });
}
