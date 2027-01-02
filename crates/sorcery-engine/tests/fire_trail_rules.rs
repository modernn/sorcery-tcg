//! A unit that burns what it leaves behind this turn. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn cards() -> Value {
    json!({
        "runner":minion(&json!({"charge":true,"defense":5})),
        "blaze":spell("magic",&json!({"effectProgram":{"effects":[
            {"op":"choose-unit","relation":"anywhere","alliedOnly":true},
            {"op":"grant","recipients":"chosen","modifier":"movement","amount":2,
                "duration":"this-turn"},
            {"op":"fire-trail","recipients":"chosen","amount":2}]}}))})
}

fn ignite(session: &mut Session, id: &Value) -> Option<()> {
    act(session, |d| d["cardId"] == "blaze")?;
    act(session, |d| {
        d["kind"] == "choose-ability" && d["target"]["instanceId"] == *id
    })
    .map(|_| ())
}

fn walk(session: &mut Session, id: &Value, path: &[&str]) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "move-and-attack"
            && d["unitInstanceId"] == *id
            && d["path"].as_array().is_some_and(|way| {
                way.iter()
                    .map(|at| at["cell"].as_str())
                    .eq(path.iter().map(|cell| Some(*cell)))
            })
    })
    .map(|(_, events)| events)
}

fn burns(events: &Events) -> usize {
    events
        .iter()
        .filter(|(kind, _)| kind == "fire-trail-damage-allocated")
        .count()
}

fn damage(session: &Session, id: &Value) -> i64 {
    unit(session, id).map_or(-1, |unit| unit["damage"].as_i64().unwrap_or(0))
}

/// North holds C4 and C3, each with a bystander.
fn open(session: &mut Session) -> Option<(Value, Value)> {
    play_site(session, "land", "C4")?;
    let home = summon(session, "plain", "C4", None)?;
    pass(session, "spellbook")?;
    play_site(session, "land", "C1")?;
    pass(session, "spellbook")?;
    play_site(session, "land", "C3")?;
    let next = summon(session, "plain", "C3", None)?;
    Some((home, next))
}

#[test]
fn a_walk_burns_every_square_it_left_once_and_before_an_attack() {
    scenario(
        &cards(),
        &LAND,
        &["runner", "blaze", "plain", "plain", "plain", "plain"],
        |session| {
            let (home, next) = open(session)?;
            let runner = summon(session, "runner", "C4", None)?;
            ignite(session, &runner)?;
            checkpoint(session);
            let events = walk(session, &runner, &["C4", "C3", "C4"])?;
            assert_eq!(burns(&events), 4, "the Avatar at home too, each unit once");
            assert_eq!(damage(session, &home), 2);
            assert_eq!(damage(session, &next), 2);
            assert_eq!(
                damage(session, &runner),
                2,
                "it came back to burning ground"
            );
            assert!(state(session)["fireTrails"][0]["left"] == json!([]));
            checkpoint(session);
            act(session, |d| d["kind"] == "continue-basic-movement")?;
            act(session, |d| d["kind"] == "decline-attack")?;
            pass(session, "spellbook")?;
            assert!(state(session)["fireTrails"].is_null());
            Some(())
        },
    );
}

#[test]
fn an_avatar_burns_what_it_leaves_and_not_itself() {
    scenario(
        &cards(),
        &LAND,
        &["blaze", "blaze", "runner", "plain", "plain", "plain"],
        |session| {
            let (home, next) = open(session)?;
            pass(session, "spellbook")?;
            pass(session, "spellbook")?;
            let avatar = state(session)["players"]["north"]["avatar"]["card"]["instanceId"].clone();
            ignite(session, &avatar)?;
            ignite(session, &avatar)?;
            let events = walk(session, &avatar, &["C4", "C3"])?;
            assert_eq!(burns(&events), 0, "its controller orders two fires");
            let (_, events) = act(session, |d| d["kind"] == "order-triggers")?;
            assert_eq!(burns(&events), 2, "two spells, two fires");
            assert!(unit(session, &home).is_none());
            assert_eq!(damage(session, &next), 0);
            assert_eq!(state(session)["players"]["north"]["avatar"]["life"], 20);
            checkpoint(session);
            act(session, |d| d["kind"] == "decline-attack")?;
            Some(())
        },
    );
}

#[test]
fn being_burrowed_by_an_effect_leaves_the_surface() {
    let mut cards = cards();
    cards["dig"] = spell("magic", &json!({"burrowTargetMinionOrArtifact":true}));
    scenario(
        &cards,
        &LAND,
        &["runner", "blaze", "dig", "plain", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let runner = summon(session, "runner", "C4", None)?;
            ignite(session, &runner)?;
            let (_, events) = act(session, |d| {
                d["cardId"] == "dig" && d.to_string().contains(runner.as_str().unwrap())
            })?;
            assert!(burns(&events) >= 1);
            Some(())
        },
    );
}
