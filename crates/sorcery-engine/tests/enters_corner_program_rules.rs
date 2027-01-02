//! A minion that triggers when it enters a corner of the realm, once for each corner.
//! Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, event, manifest, minion, pass, play_site, scenario, spell, state,
    summon, unit, with,
};
use serde_json::{Value, json};
use sorcery_engine::checkpoint::{create_game_checkpoint, resume_game_checkpoint};
use sorcery_engine::contract::ActionRequest;
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

fn ability() -> Value {
    json!({"who":"self","place":"corner","limit":"first-per-place","program":{
        "effects":[{"op":"may","then":1},{"op":"draw-card"}]}})
}

fn walker(extra: &Value) -> Value {
    minion(&with(
        json!({"charge":true,"atEntersPlaceProgram":ability()}),
        extra,
    ))
}

const SPELLS: [&str; 5] = ["walker", "walker", "plain", "plain", "plain"];

fn hand(session: &Session, seat: &str) -> usize {
    let player = &state(session)["players"][seat]["hand"];
    ["atlas", "spellbook"]
        .iter()
        .map(|zone| player[*zone].as_array().map_or(0, Vec::len))
        .sum()
}

fn may(session: &mut Session, accept: bool) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "choose-ability-may" && d["accept"] == accept
    })
    .map(|(_, events)| events)
}

/// Accepts, and draws from the spellbook.
fn draw(session: &mut Session) -> Option<()> {
    may(session, true)?;
    let (_, events) = act(session, |d| d.to_string().contains("spellbook"))?;
    event(&events, "spell-drawn").map(|_| ())
}

fn walk(session: &mut Session, id: &Value, path: &[&str]) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "move-and-attack"
            && d["unitInstanceId"] == *id
            && d["path"].as_array().unwrap().len() == path.len()
            && d["path"]
                .as_array()
                .unwrap()
                .iter()
                .zip(path)
                .all(|(step, cell)| step["cell"] == *cell)
    })
    .map(|(_, events)| events)
}

fn tow() -> Value {
    spell(
        "magic",
        &json!({"effectProgram":{"selection":{"kind":"site","relation":"anywhere"},"effects":[
            {"op":"choose-unit","relation":"anywhere"},
            {"op":"pull","recipients":"chosen","toward":"target","through":"region"},
            {"op":"draw","zone":"atlas","count":1}]}}),
    )
}

/// Pulls the minion to A4.
fn cast_tow(session: &mut Session, id: &Value) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == "tow" && d["targetLocation"]["cell"] == "A4"
    })?;
    act(session, |d| {
        d["kind"] == "choose-ability" && d["target"]["instanceId"] == *id
    })
    .map(|(_, events)| events)
}

fn go_on(session: &mut Session) -> Option<Events> {
    act(session, |d| d["kind"] == "continue-basic-movement").map(|(_, events)| events)
}

/// North holds C4, B4 and A4, South C1; a turn of North begins.
fn row(session: &mut Session) -> Option<()> {
    for (north, south) in [("C4", "C1"), ("B4", "C2"), ("A4", "B1")] {
        play_site(session, "land", north)?;
        pass(session, "atlas")?;
        play_site(session, "land", south)?;
        pass(session, "atlas")?;
    }
    Some(())
}

#[test]
fn the_end_of_a_walk_triggers_before_the_attack_and_only_once_per_corner() {
    let cards = json!({"walker":walker(&json!({}))});
    scenario(&cards, &["land"; 10], &SPELLS, |session| {
        row(session)?;
        let walker = summon(session, "walker", "B4", None)?;
        assert_eq!(state(session)["phase"], "main", "no corner yet");
        walk(session, &walker, &["B4", "A4"])?;
        let before = hand(session, "north");
        assert_eq!(state(session)["phase"], "ability-choice");
        checkpoint(session);
        draw(session)?;
        assert_eq!(hand(session, "north"), before + 1);
        assert_eq!(state(session)["phase"], "movement");
        checkpoint(session);
        go_on(session)?;
        assert_eq!(state(session)["phase"], "attack");
        assert_eq!(unit(session, &walker)?["location"], "A4");
        act(session, |d| d["kind"] == "decline-attack")?;
        pass(session, "atlas")?;
        pass(session, "atlas")?;
        walk(session, &walker, &["A4", "B4"])?;
        act(session, |d| d["kind"] == "decline-attack")?;
        pass(session, "atlas")?;
        pass(session, "atlas")?;
        // The same corner a second time: nothing, so the attack opens at once.
        walk(session, &walker, &["B4", "A4"])?;
        assert_eq!(state(session)["phase"], "attack");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_corner_on_the_way_triggers_before_the_next_step() {
    let cards = json!({"walker":walker(&json!({"movementBonus":1}))});
    scenario(&cards, &["land"; 10], &SPELLS, |session| {
        row(session)?;
        play_site(session, "land", "A3")?;
        let walker = summon(session, "walker", "B4", None)?;
        walk(session, &walker, &["B4", "A4", "A3"])?;
        assert_eq!(unit(session, &walker)?["location"], "A4");
        let events = may(session, false)?;
        assert!(event(&events, "spell-drawn").is_none());
        checkpoint(session);
        go_on(session)?;
        assert_eq!(unit(session, &walker)?["location"], "A3");
        go_on(session)?;
        assert_eq!(state(session)["phase"], "attack");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_defender_that_enters_a_corner_triggers_before_it_joins() {
    let cards = json!({"walker":walker(&json!({})),
        "raider":minion(&json!({"charge":true}))});
    let spells = ["walker", "walker", "raider", "raider", "plain"];
    scenario(&cards, &["land"; 10], &spells, |session| {
        row(session)?;
        let walker = summon(session, "walker", "B4", None)?;
        summon(session, "plain", "A4", None)?;
        pass(session, "atlas")?;
        let raider = summon(session, "raider", "A4", None)?;
        walk(session, &raider, &["A4"])?;
        act(session, |d| {
            d["kind"] == "declare-attack" && d["target"]["kind"] == "minion"
        })?;
        act(session, |d| {
            d["kind"] == "defend" && d["unitInstanceId"] == walker
        })?;
        assert_eq!(state(session)["decisionSeat"], "north");
        may(session, false)?;
        assert_eq!(state(session)["phase"], "movement");
        checkpoint(session);
        let events = go_on(session)?;
        assert_eq!(event(&events, "defender-joined")?["to"]["cell"], "A4");
        assert_eq!(state(session)["phase"], "defend");
        act(session, |d| d["kind"] == "close-defend")?;
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_deathrite_from_the_same_step_resolves_first() {
    let zap = spell(
        "magic",
        &json!({"effectProgram":{
            "selection":{"kind":"unit","relation":"anywhere","unitKind":"minion"},
            "effects":[{"op":"damage","recipients":"target","amount":1}]}}),
    );
    // The walker's nearby bonus keeps the damaged ally alive until it walks away.
    let aid = json!({"staticProgram":{"effects":[{"op":"mod-power","amount":1,"recipients":{
        "area":"source","relation":"nearby","controller":"allied","kind":"minion",
        "excludeSource":true}}]}});
    for deathrite in [
        json!({"deathriteProgram":{"effects":[{"op":"draw","zone":"spellbook","count":1}]}}),
        json!({"deathriteDamageEachUnitHere":1}),
    ] {
        let cards = json!({"walker":walker(&aid), "zap":zap,
            "frail":minion(&with(json!({"defense":1}), &deathrite))});
        let spells = ["walker", "walker", "frail", "zap", "plain"];
        scenario(&cards, &["land"; 10], &spells, |session| {
            row(session)?;
            let walker = summon(session, "walker", "B4", None)?;
            let frail = summon(session, "frail", "C4", None)?;
            act(session, |d| {
                d["kind"] == "cast-magic"
                    && d["cardId"] == "zap"
                    && d["target"]["instanceId"] == frail
            })?;
            unit(session, &frail)?;
            let before = hand(session, "north");
            let events = walk(session, &walker, &["B4", "A4"])?;
            assert!(event(&events, "minion-died").is_some());
            let drawn = usize::from(deathrite.get("deathriteProgram").is_some());
            assert_eq!(hand(session, "north"), before + drawn);
            assert_eq!(state(session)["phase"], "ability-choice");
            checkpoint(session);
            may(session, false)?;
            go_on(session)?;
            assert_eq!(state(session)["phase"], "attack");
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn a_two_step_spell_stops_only_when_a_corner_may_have_been_passed() {
    let cards = json!({"walker":walker(&json!({})),
        "march":spell("magic", &json!({"allyTakesUpToTwoSteps":true}))});
    let spells = ["walker", "walker", "march", "march", "plain"];
    scenario(&cards, &["land"; 10], &spells, |session| {
        row(session)?;
        play_site(session, "land", "A3")?;
        let walker = summon(session, "walker", "B4", None)?;
        let saved = create_game_checkpoint(session).unwrap();
        let mut results = std::collections::BTreeMap::new();
        for action in session.legal_actions().unwrap() {
            let d = &action.descriptor;
            if d["cardId"] != "march" || d["ally"]["instanceId"] != walker {
                continue;
            }
            let to = d["allyDestination"]["cell"].as_str().unwrap().to_owned();
            let mut copy = resume_game_checkpoint(&saved).unwrap();
            let result = copy.step(ActionRequest {
                action_id: action.action_id.to_string(),
                seat: action.seat,
                state_version: action.state_version,
            });
            results.insert(to, result.is_ok());
        }
        if results.is_empty() {
            return None;
        }
        assert!(results["A4"] && results["C4"], "one step: {results:?}");
        assert!(!results["A3"], "through A4: {results:?}");
        Some(())
    });
}

#[test]
fn a_silenced_minion_does_not_trigger() {
    let cards = json!({"walker":walker(&json!({})), "tow":tow(),
        "hush":spell("magic", &json!({"silenceAndTapNearbyMinionThenMayDrawSpell":true}))});
    let spells = ["walker", "walker", "tow", "hush", "plain"];
    scenario(&cards, &["land"; 10], &spells, |session| {
        row(session)?;
        let walker = summon(session, "walker", "B4", None)?;
        act(session, |d| {
            d["kind"] == "cast-magic"
                && d["cardId"] == "hush"
                && d["target"]["instanceId"] == walker
        })?;
        let events = cast_tow(session, &walker)?;
        assert!(event(&events, "site-drawn").is_some());
        assert_eq!(unit(session, &walker)?["location"], "A4");
        assert_eq!(state(session)["phase"], "main");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn being_summoned_to_a_corner_enters_it() {
    let cards = json!({"walker":walker(&json!({}))});
    scenario(&cards, &["land"; 10], &SPELLS, |session| {
        row(session)?;
        summon(session, "walker", "A4", None)?;
        let before = hand(session, "north");
        draw(session)?;
        assert_eq!(hand(session, "north"), before + 1);
        assert_eq!(state(session)["phase"], "main");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_pull_into_a_corner_triggers_before_the_spell_goes_on() {
    let cards = json!({"walker":walker(&json!({})), "tow":tow()});
    let spells = ["walker", "walker", "tow", "tow", "plain"];
    scenario(&cards, &["land"; 10], &spells, |session| {
        row(session)?;
        let walker = summon(session, "walker", "B4", None)?;
        let events = cast_tow(session, &walker)?;
        assert!(event(&events, "unit-pulled").is_some());
        assert!(event(&events, "site-drawn").is_none(), "the trigger first");
        checkpoint(session);
        let events = may(session, false)?;
        assert!(event(&events, "site-drawn").is_some());
        assert!(event(&events, "magic-resolved").is_some());
        assert_eq!(state(session)["phase"], "main");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn an_entry_ability_loads_only_as_worked_out() {
    let load = |card: Value| {
        let cards = json!({"walker":card});
        Game::from_manifest_json(&manifest(1, &cards, &["land"; 4], &SPELLS))
            .map(|_| ())
            .map_err(|error| error.to_string())
    };
    load(walker(&json!({}))).unwrap();
    for (field, value) in [
        ("who", json!("minion")),
        ("who", Value::Null),
        ("place", json!("affected-water-site")),
        ("limit", json!("every-time")),
        ("limit", json!({"first-per-place":null})),
        ("program", json!({"effects":[{"op":"heal","amount":1}]})),
        ("program", json!({"effects":[]})),
        (
            "program",
            json!({"effects":[{"op":"draw","zone":"atlas","count":33}]}),
        ),
        ("once", json!(true)),
    ] {
        let mut card = walker(&json!({}));
        card["atEntersPlaceProgram"][field] = value.clone();
        let error = load(card).unwrap_err();
        assert!(
            error.contains("atEntersPlaceProgram"),
            "{field} {value}: {error}"
        );
    }
    let error = load(walker(&json!({"genesisDrawSpells":1}))).unwrap_err();
    assert!(error.contains("Genesis"), "{error}");
    for field in ["who", "place", "limit", "program"] {
        let mut card = walker(&json!({}));
        card["atEntersPlaceProgram"]
            .as_object_mut()
            .unwrap()
            .remove(field);
        assert!(load(card).is_err(), "{field}");
    }
}

#[test]
fn whoever_controls_it_as_soon_as_it_enters_draws() {
    let mortals = json!({"area":{"realm":{}},"kind":"minion","subtype":"Mortal"});
    let king = minion(&json!({"subtypes":["Mortal"],"staticProgram":{"effects":[
        {"op":"gain-control","recipients":mortals}]}}));
    scenario(
        &json!({
            "walker":walker(&json!({"subtypes":["Mortal"],"summonToAnySite":true})),
            "king":king, "plain":minion(&json!({"subtypes":["Beast"]})),
        }),
        &["land"; 6],
        &["walker", "king", "walker", "king", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "B4")?;
            pass(session, "atlas")?;
            pass(session, "atlas")?;
            play_site(session, "land", "A4")?;
            summon(session, "king", "A4", None)?;
            pass(session, "atlas")?;
            let walker = summon(session, "walker", "A4", None)?;
            assert_eq!(unit(session, &walker)?["controller"], "north");
            checkpoint(session);
            let (north, south) = (hand(session, "north"), hand(session, "south"));
            draw(session)?;
            assert_eq!(hand(session, "north"), north + 1);
            assert_eq!(hand(session, "south"), south);
            Some(())
        },
    );
}
