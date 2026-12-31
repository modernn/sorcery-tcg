//! A minion that triggers when it enters a corner of the realm, once for each corner.
//! Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, event, manifest, minion, pass, play_site, scenario, spell, state,
    summon, unit, with,
};
use serde_json::{Value, json};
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
    for field in ["who", "place", "limit", "program"] {
        let mut card = walker(&json!({}));
        card["atEntersPlaceProgram"]
            .as_object_mut()
            .unwrap()
            .remove(field);
        assert!(load(card).is_err(), "{field}");
    }
}
