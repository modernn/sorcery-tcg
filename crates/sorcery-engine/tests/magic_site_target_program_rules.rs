//! Magic that targets a site, optionally only a water site.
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

const MIXED: [&str; 6] = ["lake", "land", "lake", "land", "lake", "land"];

fn lake() -> Value {
    json!({"cardType":"site","elements":["water"]})
}

/// One damage to each minion atop the target site, then a site draw.
fn bolt(terrain: &Value) -> Value {
    spell(
        "magic",
        &json!({"effectProgram":{
            "selection":{"kind":"site","relation":"anywhere","terrain":terrain},
            "effects":[
                {"op":"damage","amount":1,"recipients":{"query":
                    {"area":"location","kind":"minion"}}},
                {"op":"draw","zone":"atlas","count":1}]}}),
    )
}

/// The squares `card` can target now, for the caster given or for any.
fn targets(session: &Session, card: &str, caster: Option<&Value>) -> Vec<String> {
    let mut cells: Vec<_> = session
        .legal_actions()
        .unwrap()
        .iter()
        .map(|action| &action.descriptor)
        .filter(|d| d["kind"] == "cast-magic" && d["cardId"] == card)
        .filter(|d| caster.is_none_or(|id| d["casterInstanceId"] == *id))
        .map(|d| {
            assert_eq!(d["targetLocation"]["region"], "surface");
            d["targetLocation"]["cell"].as_str().unwrap().to_owned()
        })
        .collect();
    cells.sort();
    cells.dedup();
    cells
}

fn cast(session: &mut Session, card: &str, cell: &str) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card && d["targetLocation"]["cell"] == cell
    })
    .map(|(_, events)| events)
}

#[test]
fn only_water_is_a_target_and_a_flood_makes_water() {
    let cards = json!({"flood":spell("aura", &json!({"affectedSitesAreFlooded":true})),
        "lake":lake(), "bolt":bolt(&json!("water")),
        "wreck":spell("magic", &json!({"destroyTargetSite":true}))});
    for rubble in [false, true] {
        scenario(
            &cards,
            &MIXED,
            &["bolt", "wreck", "flood", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                pass(session, "atlas")?;
                play_site(session, "lake", "C1")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C3")?;
                if rubble {
                    act(session, |d| {
                        d["kind"] == "cast-magic"
                            && d["cardId"] == "wreck"
                            && d["targetLocation"]["cell"] == "C3"
                    })?;
                }
                assert_eq!(targets(session, "bolt", None), ["C1"], "at any distance");
                act(session, |d| {
                    d["kind"] == "cast-aura"
                        && d["cells"].to_string().contains("C3")
                        && !d["cells"].to_string().contains("C4")
                })?;
                assert_eq!(targets(session, "bolt", None), ["C1", "C3"]);
                let events = cast(session, "bolt", "C3")?;
                assert!(event(&events, "site-drawn").is_some());
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn it_hits_only_what_stands_on_the_target() {
    let cards = json!({"lake":lake(), "bolt":bolt(&json!("water")),
        "swimmer":minion(&json!({"submerge":true}))});
    scenario(&cards, &MIXED, &["bolt", "swimmer", "plain"], |session| {
        play_site(session, "lake", "C4")?;
        let atop = summon(session, "plain", "C4", None)?;
        let below = summon(session, "swimmer", "C4", Some("underwater"))?;
        cast(session, "bolt", "C4")?;
        assert!(unit(session, &atop).is_none_or(|unit| unit["damage"] == 1));
        assert_eq!(unit(session, &below)?["damage"], 0);
        checkpoint(session);
        Some(())
    });
}

#[test]
fn an_enemy_ward_stops_the_damage_but_not_the_draw() {
    let cards = json!({"lake":lake(), "bolt":bolt(&json!("water")),
        "bless":spell("magic", &json!({"wardNearbyMinionOrSite":true}))});
    for enemy in [true, false] {
        scenario(&cards, &MIXED, &["bolt", "bless", "plain"], |session| {
            play_site(session, "lake", "C4")?;
            let site = state(session)["realm"]["sites"]["C4"]["instanceId"].clone();
            act(session, |d| {
                d["kind"] == "cast-magic"
                    && d["cardId"] == "bless"
                    && d.to_string().contains(site.as_str().unwrap())
            })?;
            let mine = summon(session, "plain", "C4", None)?;
            if enemy {
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
            }
            let events = cast(session, "bolt", "C4")?;
            assert_eq!(event(&events, "ward-broken").is_some(), enemy);
            assert!(event(&events, "site-drawn").is_some());
            assert_eq!(
                unit(session, &mine).is_some_and(|unit| unit["damage"] == 0),
                enemy
            );
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn a_caster_below_the_surface_reaches_only_sites_with_its_layer() {
    let caster = |field: &str| minion(&json!({"spellcaster":true, field:true}));
    let cards = json!({"lake":lake(), "bolt":bolt(&Value::Null),
        "diver":caster("submerge"), "digger":caster("burrowing"), "walker":caster("voidwalk")});
    for (card, cell, region, reached) in [
        ("diver", "C4", "underwater", &["C4"][..]),
        ("digger", "C3", "underground", &["C1", "C3"]),
        ("walker", "B4", "void", &[]),
    ] {
        scenario(
            &cards,
            &MIXED,
            &["bolt", "diver", "digger", "walker", "plain"],
            |session| {
                play_site(session, "lake", "C4")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C3")?;
                let id = summon(session, card, cell, Some(region))?;
                let avatar = &state(session)["players"]["north"]["avatar"]["card"]["instanceId"];
                let from_top = targets(session, "bolt", Some(avatar));
                if from_top.is_empty() {
                    return None;
                }
                assert_eq!(from_top, ["C1", "C3", "C4"], "both terrains");
                assert_eq!(targets(session, "bolt", Some(&id)), reached);
                Some(())
            },
        );
    }
}

#[test]
fn a_measured_reach_is_counted_through_the_casters_own_layer() {
    let mut reach = bolt(&Value::Null);
    reach["effectProgram"]["selection"]["relation"] = json!({"measured":2});
    let cards = json!({"lake":lake(), "bolt":reach,
        "diver":minion(&json!({"spellcaster":true, "submerge":true}))});
    for (middle, reached) in [("land", &["C4"][..]), ("lake", &["C2", "C3", "C4"])] {
        scenario(&cards, &MIXED, &["bolt", "diver", "plain"], |session| {
            play_site(session, "lake", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, middle, "C3")?;
            pass(session, "atlas")?;
            pass(session, "atlas")?;
            play_site(session, "lake", "C2")?;
            let id = summon(session, "diver", "C4", Some("underwater"))?;
            let avatar = &state(session)["players"]["north"]["avatar"]["card"]["instanceId"];
            let from_top = targets(session, "bolt", Some(avatar));
            if from_top.is_empty() {
                return None;
            }
            assert_eq!(from_top, ["C2", "C3", "C4"]);
            assert_eq!(targets(session, "bolt", Some(&id)), reached);
            Some(())
        });
    }
}

#[test]
fn admission_refuses_unknown_words_and_places_without_a_caster() {
    let loads = |cards: &Value, spells: &[&str], atlas: &str| {
        Game::from_manifest_json(&manifest(1, cards, &[atlas; 6], spells)).is_ok()
    };
    let magic = |selection: Value| {
        json!({"bolt":spell("magic", &json!({"effectProgram":{"selection":selection,
            "effects":[{"op":"draw","zone":"atlas","count":1}]}}))})
    };
    let spells = ["bolt", "plain", "plain"];
    let ok = json!({"kind":"site","relation":"anywhere","terrain":"water"});
    assert!(loads(&magic(ok.clone()), &spells, "land"));
    assert!(loads(
        &magic(json!({"kind":"site","relation":"nearby"})),
        &spells,
        "land"
    ));
    for bad in [
        json!({"kind":"site","relation":"anywhere","terrain":"land"}),
        json!({"kind":"site","relation":"anywhere","terrain":{"water":null}}),
        json!({"kind":"site","relation":"anywhere","wet":true}),
        json!(["site", "anywhere"]),
        json!({"kind":"location","relation":"anywhere","terrain":"water"}),
    ] {
        assert!(!loads(&magic(bad.clone()), &spells, "land"), "{bad}");
    }
    for query in [
        json!({"area":{"location":null},"kind":"minion"}),
        json!({"area":"location","kind":{"minion":null}}),
        json!({"area":"location","kind":"minion","controller":{"any":null}}),
    ] {
        let mut odd = magic(ok.clone());
        odd["bolt"]["effectProgram"]["effects"][0] =
            json!({"op":"damage","amount":1,"recipients":{"query":query}});
        assert!(!loads(&odd, &spells, "land"), "{odd}");
    }
    let program = json!({"selection":ok,"effects":[{"op":"damage","amount":1,
        "recipients":{"query":{"area":"location","kind":"minion"}}}]});
    for field in ["genesisProgram", "deathriteProgram"] {
        let cards = json!({"bolt":minion(&json!({field:program}))});
        assert!(!loads(&cards, &spells, "land"), "{field}");
    }
    for (terrain, expected) in [(Value::Null, true), (json!("water"), false)] {
        let mut dune = json!({"land":{"cardType":"site","elements":["fire"],
            "genesisProgram":program}});
        dune["land"]["genesisProgram"]["selection"]["terrain"] = terrain;
        assert_eq!(
            loads(&dune, &["plain"; 3], "land"),
            expected,
            "site Genesis"
        );
    }
}

#[test]
fn the_rest_of_the_spell_happens_after_its_caster_dies() {
    let mut twice = bolt(&Value::Null);
    let hit = twice["effectProgram"]["effects"][0].clone();
    twice["effectProgram"]["effects"]
        .as_array_mut()
        .unwrap()
        .insert(0, hit);
    let cards = json!({"bolt":twice, "witch":minion(&json!({"defense":1,"spellcaster":true,
        "deathriteProgram":{"effects":[{"op":"draw-card"}]}}))});
    scenario(
        &cards,
        &["land"; 6],
        &["bolt", "witch", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let witch = summon(session, "witch", "C4", None)?;
            let other = summon(session, "plain", "C4", None)?;
            act(session, |d| {
                d["kind"] == "cast-magic" && d["casterInstanceId"] == witch
            })?;
            checkpoint(session);
            let (_, events) = act(session, |d| d["kind"] == "choose-ability-draw")?;
            assert_eq!(unit(session, &other)?["damage"], 2);
            assert!(event(&events, "site-drawn").is_some());
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_dried_site_is_no_longer_a_water_target() {
    let cards = json!({"lake":lake(), "bolt":bolt(&json!("water")),
        "drought":spell("aura", &json!({
            "affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold":true}))});
    scenario(
        &cards,
        &["lake", "lake", "lake", "lake", "lake", "land"],
        &["bolt", "drought", "plain"],
        |session| {
            play_site(session, "lake", "C4")?;
            assert_eq!(targets(session, "bolt", None), ["C4"]);
            act(session, |d| {
                d["kind"] == "cast-aura" && d["cells"].to_string().contains("C4")
            })?;
            assert!(targets(session, "bolt", None).is_empty());
            Some(())
        },
    );
}
