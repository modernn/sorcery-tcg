//! One spell put together from shared pieces: target a water site, choose a unit on it or beside
//! it, pull that unit there, then draw from either deck. Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, minion, pass, play_site, scenario, spell, state, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const MIXED: [&str; 6] = ["lake", "land", "lake", "land", "lake", "land"];

fn cards() -> Value {
    json!({"lake":{"cardType":"site","elements":["water"]},
        "tide":spell("magic", &json!({"effectProgram":{
            "selection":{"kind":"site","relation":"anywhere","terrain":"water"},
            "effects":[
                {"op":"choose-unit","relation":"adjacent","from":"target"},
                {"op":"pull","recipients":"chosen","toward":"target","through":"region"},
                {"op":"draw-card"}]}})),
        "ward":spell("magic", &json!({"wardNearbyMinionOrSite":true})),
        "plain":minion(&json!({"defense":9}))})
}

fn cast(session: &mut Session, cell: &str) -> Option<()> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == "tide" && d["targetLocation"]["cell"] == cell
    })
    .map(|_| ())
}

fn choose(session: &mut Session, id: &Value) -> Option<()> {
    act(session, |d| {
        d["kind"] == "choose-ability" && d["target"]["instanceId"] == *id
    })
    .map(|_| ())
}

fn library(session: &Session, zone: &str) -> usize {
    state(session)["players"]["north"][zone]
        .as_array()
        .expect("library")
        .len()
}

/// Draws from the named deck, by the caster's choice, and checks which one shrank.
fn draw(session: &mut Session, zone: &str) -> Option<()> {
    let before = [library(session, "atlas"), library(session, "spellbook")];
    let choices: Vec<_> = session.legal_actions().unwrap();
    assert_eq!(choices.len(), 2, "either deck: {choices:?}");
    act(session, |d| d["zone"] == zone)?;
    let after = [library(session, "atlas"), library(session, "spellbook")];
    let drawn = usize::from(zone == "spellbook");
    assert_eq!(after[drawn] + 1, before[drawn]);
    assert_eq!(after[1 - drawn], before[1 - drawn]);
    Some(())
}

const SPELLS: [&str; 5] = ["tide", "ward", "plain", "plain", "plain"];

#[test]
fn it_pulls_the_chosen_unit_onto_the_water_and_draws_from_either_deck() {
    for zone in ["atlas", "spellbook"] {
        scenario(&cards(), &MIXED, &SPELLS, |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "lake", "C3")?;
            let id = summon(session, "plain", "C4", None)?;
            cast(session, "C3")?;
            checkpoint(session);
            choose(session, &id)?;
            assert_eq!(unit(session, &id)?["location"], "C3");
            checkpoint(session);
            draw(session, zone)?;
            assert_eq!(state(session)["phase"], "main");
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn someone_already_there_can_be_chosen_and_the_draw_still_happens() {
    scenario(&cards(), &MIXED, &SPELLS, |session| {
        play_site(session, "lake", "C4")?;
        let id = summon(session, "plain", "C4", None)?;
        cast(session, "C4")?;
        choose(session, &id)?;
        assert_eq!(unit(session, &id)?["location"], "C4");
        draw(session, "atlas")
    });
}

#[test]
fn an_enemy_ward_stops_the_pull_but_not_the_draw() {
    scenario(&cards(), &MIXED, &SPELLS, |session| {
        play_site(session, "land", "C4")?;
        pass(session, "atlas")?;
        play_site(session, "lake", "C1")?;
        let id = summon(session, "plain", "C1", None)?;
        act(session, |d| {
            d["kind"] == "cast-magic"
                && d["cardId"] == "ward"
                && d.to_string().contains("ite")
                && !d.to_string().contains(id.as_str().unwrap())
        })?;
        pass(session, "atlas")?;
        assert!(state(session).to_string().contains("\"warded\":true"));
        cast(session, "C1")?;
        draw(session, "spellbook")?;
        assert!(!state(session).to_string().contains("\"warded\":true"));
        Some(())
    });
}

#[test]
fn a_caster_underwater_pulls_a_unit_onto_the_surface_and_needs_a_water_site() {
    let mut cards = cards();
    cards["diver"] = minion(&json!({"spellcaster":true,"submerge":true}));
    let spells = ["tide", "ward", "diver", "plain", "plain"];
    scenario(&cards, &MIXED, &spells, |session| {
        play_site(session, "land", "C4")?;
        assert!(cast(&mut session.clone(), "C4").is_none(), "land");
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "lake", "C3")?;
        let diver = summon(session, "diver", "C3", Some("underwater"))?;
        let ally = summon(session, "plain", "C4", None)?;
        act(session, |d| {
            d["kind"] == "cast-magic" && d["cardId"] == "tide" && d["casterInstanceId"] == diver
        })?;
        choose(session, &ally)?;
        let pulled = unit(session, &ally)?;
        assert_eq!(pulled["location"], "C3");
        assert_eq!(pulled["region"], "surface");
        draw(session, "atlas")?;
        checkpoint(session);
        Some(())
    });
}
