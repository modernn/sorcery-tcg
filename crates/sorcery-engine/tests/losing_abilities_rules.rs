//! Power, keywords, marks and abilities that a card in the realm takes from others.
//! Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, minion, pass, play_site, scenario, spell, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::{contract::Seat, session::Session};

const LAND: [&str; 6] = ["land"; 6];

fn lasting(effect: &Value) -> Value {
    json!({"effects":[effect]})
}

fn power(session: &Session, id: &Value) -> [u64; 2] {
    let view = session.public_view(Seat::North).unwrap();
    let unit = view["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["instanceId"] == *id)
        .unwrap()
        .clone();
    [&unit["attack"], &unit["defense"]].map(|stat| stat.as_u64().unwrap())
}

/// Other minions near the source.
fn others() -> Value {
    json!({"area":"source","relation":"nearby","kind":"minion","excludeSource":true})
}

/// C4 and C3 for North, C1 and C2 for South, North to play.
fn column(session: &mut Session, c3: &str) -> Option<()> {
    play_site(session, "land", "C4")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C1")?;
    pass(session, "atlas")?;
    play_site(session, c3, "C3")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C2")?;
    pass(session, "atlas").map(|_| ())
}

/// Where the minion can step to, flying or not.
fn reach(session: &Session, id: &Value) -> Vec<String> {
    let mut ends: Vec<_> = session
        .legal_actions()
        .unwrap()
        .iter()
        .map(|action| &action.descriptor)
        .filter(|d| d["kind"] == "move-and-attack" && d["unitInstanceId"] == *id)
        .filter_map(|d| {
            let path = d["path"].as_array().unwrap();
            (path.len() > 1).then(|| path.last().unwrap()["cell"].as_str().unwrap().to_owned())
        })
        .collect();
    ends.sort_unstable();
    ends.dedup();
    ends
}

fn holds(session: &Session, id: &Value, mark: &str) -> bool {
    unit(session, id).unwrap()[mark] == json!(true)
}

#[test]
fn lost_power_never_goes_below_zero_and_zero_does_not_kill() {
    let cards = json!({
        "witch":minion(&json!({"staticProgram":lasting(
            &json!({"op":"lose-power","amount":2,"recipients":others()}))})),
        "ogre":minion(&json!({"attack":5,"defense":5}))});
    scenario(
        &cards,
        &LAND,
        &["witch", "plain", "ogre", "witch", "plain", "ogre"],
        |session| {
            column(session, "land")?;
            let weak = summon(session, "plain", "C3", None)?;
            let ogre = summon(session, "ogre", "C4", None)?;
            assert_eq!(power(session, &ogre), [5, 5]);
            let witch = summon(session, "witch", "C4", None)?;
            assert_eq!(power(session, &weak), [0, 1]);
            assert_eq!(power(session, &ogre), [3, 3]);
            assert_eq!(power(session, &witch), [1, 3]);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn of_two_silencers_the_one_that_arrived_first_keeps_working() {
    for how in ["silenced", "disabled"] {
        let cards = json!({
            "sister":minion(&json!({"staticProgram":lasting(
                &json!({"op":"suppress","how":how,"recipients":others()}))})),
            "flier":minion(&json!({"airborne":true,"charge":true}))});
        scenario(
            &cards,
            &LAND,
            &["sister", "flier", "sister", "flier", "sister", "plain"],
            |session| {
                column(session, "land")?;
                // Alone it flies and has no summoning sickness.
                let flier = summon(session, "flier", "C3", None)?;
                assert!(!reach(session, &flier).is_empty());
                let first = summon(session, "sister", "C4", None)?;
                assert!(reach(session, &flier).is_empty());
                // The second is silenced itself, next to the first.
                summon(session, "sister", "C4", None)?;
                checkpoint(session);
                pass(session, "atlas")?;
                pass(session, "atlas")?;
                // Silenced things still walk, disabled ones do not; the first still acts.
                assert_eq!(reach(session, &flier).is_empty(), how == "disabled");
                assert!(!reach(session, &first).is_empty());
                Some(())
            },
        );
    }
}

#[test]
fn a_minion_without_charge_waits_a_turn() {
    let cards = json!({
        "den":{"cardType":"site","elements":["earth"],"staticProgram":lasting(
            &json!({"op":"lose-keyword","keyword":"charge","recipients":
                {"area":"source","relation":"nearby","kind":"minion"}}))},
        "runner":minion(&json!({"charge":true}))});
    for site in ["den", "land"] {
        scenario(
            &cards,
            &["den", "land", "land", "den", "land", "land"],
            &["runner", "plain", "runner", "plain", "runner", "plain"],
            |session| {
                column(session, site)?;
                let runner = summon(session, "runner", "C4", None)?;
                assert_eq!(reach(session, &runner).is_empty(), site == "den");
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn marks_are_stripped_for_good() {
    for mark in ["stealth", "ward"] {
        let cards = json!({
            "hunter":minion(&json!({"staticProgram":lasting(
                &json!({"op":"strip-mark","mark":mark,"recipients":others()}))})),
            "sneak":minion(&json!({mark:true}))});
        let held = if mark == "stealth" {
            "stealthed"
        } else {
            "warded"
        };
        scenario(
            &cards,
            &LAND,
            &["hunter", "sneak", "sneak", "hunter", "sneak", "plain"],
            |session| {
                column(session, "land")?;
                let near = summon(session, "sneak", "C3", None)?;
                let far = summon(session, "sneak", "C1", None)?;
                assert!(holds(session, &near, held) && holds(session, &far, held));
                summon(session, "hunter", "C4", None)?;
                assert!(!holds(session, &near, held));
                assert!(holds(session, &far, held));
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn entering_breaks_every_ward_near_once() {
    let cards = json!({
        "tower":{"cardType":"site","elements":["fire"],
            "genesisProgram":{"effects":[{"op":"break-wards-nearby"}]}},
        "saint":minion(&json!({"ward":true}))});
    scenario(
        &cards,
        &["tower", "land", "land", "tower", "land", "land"],
        &["saint", "plain", "saint", "plain", "saint", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let near = summon(session, "saint", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let far = summon(session, "saint", "C1", None)?;
            pass(session, "atlas")?;
            play_site(session, "tower", "C3")?;
            assert!(!holds(session, &near, "warded"));
            assert!(holds(session, &far, "warded"));
            // It happens once: a Ward that arrives later stays.
            let later = summon(session, "saint", "C3", None)?;
            assert!(holds(session, &later, "warded"));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_silenced_site_ahead_loses_what_it_does() {
    let cards = json!({
        "field":{"cardType":"site","elements":["air"],"staticProgram":lasting(
            &json!({"op":"suppress-site","sites":"ahead-of-source","how":"silenced"}))},
        "den":{"cardType":"site","elements":["earth"],"staticProgram":lasting(
            &json!({"op":"lose-keyword","keyword":"charge","recipients":
                {"area":"source","relation":"nearby","kind":"minion"}}))},
        "runner":minion(&json!({"charge":true}))});
    for first in ["field", "land"] {
        scenario(
            &cards,
            &["field", "land", "den", "field", "land", "den"],
            &["runner", "plain", "runner", "plain", "runner", "plain"],
            |session| {
                play_site(session, first, "C4")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                pass(session, "atlas")?;
                play_site(session, "den", "C3")?;
                let runner = summon(session, "runner", "C3", None)?;
                assert_eq!(reach(session, &runner).is_empty(), first == "land");
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn an_avatar_with_a_lasting_bow_shoots() {
    let cards = json!({
        "bow":spell("artifact", &json!({"staticProgram":{"effects":[
            {"op":"grant-ranged","steps":3,"recipients":"bearer"}]}}))});
    for bow in [true, false] {
        scenario(
            &cards,
            &LAND,
            &["bow", "plain", "plain", "bow", "plain", "plain"],
            |session| {
                column(session, "land")?;
                if bow {
                    act(session, |d| {
                        d["kind"] == "cast-artifact" && d.to_string().contains("avatar")
                    })?;
                }
                let shots = session
                    .legal_actions()
                    .unwrap()
                    .iter()
                    .filter(|action| {
                        let kind = action.descriptor["kind"].to_string();
                        kind.contains("shoot") || kind.contains("ranged")
                    })
                    .count();
                assert_eq!(shots > 0, bow);
                checkpoint(session);
                Some(())
            },
        );
    }
}
