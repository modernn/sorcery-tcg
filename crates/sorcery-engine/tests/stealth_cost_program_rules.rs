//! Abilities that cost the source its Stealth or work once per game, and destroying artifacts
//! and disabled minions together. Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, event, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

fn hidden(program: &Value) -> Value {
    minion(&json!({"stealth":true,"activatedProgram":{
        "cost":[{"cost":"break-stealth"}],"program":program}}))
}

fn nap() -> Value {
    json!({"effects":[{"op":"disable","duration":"until-your-next-turn","recipients":
        {"query":{"area":"source","relation":"nearby","kind":"minion","excludeSource":true}}}]})
}

fn sweep() -> Value {
    json!({"effects":[{"op":"destroy-cards","recipients":
        {"query":{"area":"near-source","kind":"artifact-or-disabled-minion"}}}]})
}

fn asleep(session: &Session, id: &Value) -> bool {
    unit(session, id).unwrap()["disableEffects"].is_array()
}

fn uses(session: &Session, id: &Value) -> usize {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .filter(|a| {
            a.descriptor["kind"] == "activate-program" && a.descriptor["sourceInstanceId"] == *id
        })
        .count()
}

#[test]
fn breaking_stealth_pays_once_and_does_not_tap() {
    scenario(
        &json!({"lurker":hidden(&nap())}),
        &["land"; 6],
        &["lurker", "plain", "lurker", "plain", "lurker", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let lurker = summon(session, "lurker", "C4", None)?;
            let near = summon(session, "plain", "C4", None)?;
            assert_eq!(
                uses(session, &lurker),
                1,
                "summoning sickness does not matter"
            );
            let (_, events) = act(session, |d| d["kind"] == "activate-program")?;
            assert_eq!(
                event(&events, "stealth-lost").unwrap()["instanceId"],
                lurker
            );
            let source = unit(session, &lurker).unwrap();
            assert_eq!(
                (&source["stealthed"], &source["tapped"]),
                (&json!(false), &json!(false))
            );
            assert!(asleep(session, &near));
            assert!(!asleep(session, &lurker));
            assert_eq!(uses(session, &lurker), 0, "no mark left to break");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn artifacts_and_disabled_minions_go_together() {
    scenario(
        &json!({"napper":hidden(&nap()), "wraith":hidden(&sweep()),
            "relic":spell("artifact", &json!({"grantsBearerPower":2}))}),
        &["land"; 6],
        &["napper", "wraith", "relic", "plain", "relic", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let napper = summon(session, "napper", "C4", None)?;
            let wraith = summon(session, "wraith", "C4", None)?;
            act(session, |d| d["kind"] == "cast-artifact")?;
            pass(session, "spellbook")?;
            play_site(session, "land", "C1")?;
            pass(session, "spellbook")?;
            let sleeper = summon(session, "plain", "C4", None)?;
            act(session, |d| {
                d["kind"] == "activate-program" && d["sourceInstanceId"] == napper
            })?;
            // The wraith is asleep too now, and a sleeping minion has no ability to use.
            assert_eq!(uses(session, &wraith), 0);
            assert_eq!(asleep(session, &sleeper), true);
            Some(())
        },
    );
    scenario(
        &json!({"napper":hidden(&nap()), "wraith":hidden(&sweep()),
            "relic":spell("artifact", &json!({"grantsBearerPower":2}))}),
        &["land"; 6],
        &["napper", "wraith", "relic", "plain", "relic", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let napper = summon(session, "napper", "C4", None)?;
            let sleeper = summon(session, "plain", "C4", None)?;
            act(session, |d| {
                d["kind"] == "activate-program" && d["sourceInstanceId"] == napper
            })?;
            pass(session, "spellbook")?;
            play_site(session, "land", "C1")?;
            // South's own relic and far away: untouched.
            let awake = summon(session, "plain", "C4", None)?;
            let wraith = summon(session, "wraith", "C4", None)?;
            act(session, |d| d["kind"] == "cast-artifact")?;
            let (_, events) = act(session, |d| {
                d["kind"] == "activate-program" && d["sourceInstanceId"] == wraith
            })?;
            assert!(unit(session, &sleeper).is_none());
            for kept in [&napper, &awake, &wraith] {
                assert!(unit(session, kept).is_some());
            }
            let gone = state(session)["realm"]["artifacts"]
                .as_array()
                .is_none_or(Vec::is_empty);
            assert_eq!(gone, event(&events, "artifact-destroyed").is_some());
            gone.then_some(())?;
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn once_per_game_lasts_past_the_turn() {
    let shooter = minion(
        &json!({"activatedProgram":{"limit":"once-per-game","program":{"effects":[
        {"op":"choose-direction"},{"op":"projectile","amount":1}]}}}),
    );
    scenario(
        &json!({"shooter":shooter}),
        &["land"; 6],
        &["shooter", "plain", "plain", "plain", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let shooter = summon(session, "shooter", "C4", None)?;
            act(session, |d| d["kind"] == "activate-program")?;
            while act(session, |d| {
                let kind = d["kind"].as_str().unwrap();
                kind.contains("direction") || kind.contains("projectile")
            })
            .is_some()
            {}
            assert_eq!(uses(session, &shooter), 0);
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            assert_eq!(
                uses(session, &shooter),
                0,
                "a new turn does not bring it back"
            );
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn only_a_minion_can_pay_with_stealth() {
    for bad in [
        json!({"cost":[{"cost":"break-stealth"},{"cost":"break-stealth"}],"program":nap()}),
        json!({"cost":[{"cost":"break-stealth"}],"program":{"effects":[{"op":"destroy-cards",
            "recipients":{"query":{"area":"realm","kind":"artifact-or-disabled-minion"}}}]}}),
        json!({"cost":[{"cost":"break-stealth"}],"program":{"effects":[{"op":"submerge",
            "recipients":{"query":{"area":"near-source","kind":"minion-or-artifact"}}}]}}),
    ] {
        let manifest = common::manifest(
            1,
            &json!({"bad":minion(&json!({"activatedProgram":bad}))}),
            &["land"; 6],
            &["bad", "plain", "plain", "plain", "plain", "plain"],
        );
        assert!(Session::new(&manifest).is_err(), "{bad}");
    }
}
