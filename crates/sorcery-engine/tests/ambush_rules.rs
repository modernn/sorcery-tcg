//! A burrowed minion that comes up where an enemy enters. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, minion, pass, play_site, scenario, summon, unit};
use serde_json::json;
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn answer(session: &mut Session, accept: bool) -> Option<()> {
    act(session, |d| {
        d["kind"] == "choose-ability-may" && d["accept"] == accept
    })
    .map(|_| ())
}

#[test]
fn it_may_come_up_under_every_enemy_that_enters() {
    let lurker = minion(&json!({"burrowing":true,"atEntersPlaceProgram":{
        "who":"enemy","place":"own-site-nearby","limit":"every-time",
        "program":{"effects":[{"op":"may","then":1},{"op":"emerge"}]}}}));
    scenario(
        &json!({"lurker":lurker}),
        &LAND,
        &["lurker", "plain", "plain", "plain", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "spellbook")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            let lurker = summon(session, "lurker", "C3", Some("underground"))?;
            pass(session, "atlas")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C2")?;
            summon(session, "plain", "C2", None)?;
            assert!(
                act(session, |d| d["kind"] == "choose-ability-may").is_none(),
                "an ally"
            );
            pass(session, "spellbook")?;
            summon(session, "plain", "C1", None)?;
            assert!(
                act(session, |d| d["kind"] == "choose-ability-may").is_none(),
                "an enemy site"
            );
            let guest = summon(session, "plain", "C2", None)?;
            checkpoint(session);
            answer(session, false)?;
            assert_eq!(unit(session, &lurker)?["region"], "underground");
            act(session, |d| {
                d["kind"] == "move-and-attack"
                    && d["from"]["cell"] == "C1"
                    && d["to"]["cell"] == "C2"
            })?;
            answer(session, true)?;
            let up = unit(session, &lurker)?;
            assert_eq!(
                (&up["region"], &up["location"]),
                (&json!("surface"), &json!("C2"))
            );
            checkpoint(session);
            act(session, |d| {
                d["kind"] == "declare-attack" && d["target"]["instanceId"] == lurker
            })?;
            assert!(unit(session, &guest).is_some());
            Some(())
        },
    );
}

#[test]
fn an_enemy_that_comes_up_on_the_same_site_enters_it() {
    let lurker = minion(&json!({"burrowing":true,"atEntersPlaceProgram":{
        "who":"enemy","place":"own-site-nearby","limit":"every-time",
        "program":{"effects":[{"op":"may","then":1},{"op":"emerge"}]}}}));
    scenario(
        &json!({"lurker":lurker,"mole":minion(&json!({"burrowing":true}))}),
        &LAND,
        &["lurker", "mole", "mole", "plain", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "spellbook")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            let lurker = summon(session, "lurker", "C3", Some("underground"))?;
            pass(session, "spellbook")?;
            let mole = summon(session, "mole", "C3", Some("underground"))?;
            assert!(act(session, |d| d["kind"] == "choose-ability-may").is_none());
            pass(session, "atlas")?;
            pass(session, "atlas")?;
            act(session, |d| {
                d["kind"] == "move-and-attack"
                    && d["unitInstanceId"] == mole
                    && d["to"] == json!({"cell":"C3","region":"surface"})
            })?;
            answer(session, true)?;
            assert_eq!(unit(session, &lurker)?["region"], "surface");
            Some(())
        },
    );
}

#[test]
fn a_question_on_the_way_pauses_a_drag_which_then_goes_on() {
    let lurker = minion(&json!({"burrowing":true,"atEntersPlaceProgram":{
        "who":"enemy","place":"own-site-nearby","limit":"every-time",
        "program":{"effects":[{"op":"may","then":1},{"op":"emerge"}]}}}));
    let hook = minion(&json!({"shootsDragProjectile":true,"charge":true}));
    scenario(
        &json!({"lurker":lurker,"hook":hook}),
        &LAND,
        &["lurker", "hook", "plain", "hook", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "spellbook")?;
            play_site(session, "land", "C1")?;
            let prey = summon(session, "plain", "C1", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            summon(session, "lurker", "C3", Some("underground"))?;
            pass(session, "spellbook")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C2")?;
            let hook = summon(session, "hook", "C3", None)?;
            act(session, |d| {
                d["kind"] == "shoot-drag-projectile"
                    && d["shooterInstanceId"] == hook
                    && d["hit"]["instanceId"] == prey
                    && d["fightOnArrival"] == false
            })?;
            assert_eq!(unit(session, &prey)?["location"], "C2");
            checkpoint(session);
            answer(session, false)?;
            assert_eq!(unit(session, &prey)?["location"], "C3");
            answer(session, false)?;
            assert!(act(session, |d| d["kind"] == "end-turn").is_some());
            Some(())
        },
    );
}
