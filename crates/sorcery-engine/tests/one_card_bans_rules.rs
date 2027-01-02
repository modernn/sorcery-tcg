//! Continuous bans that only a card or two have. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, event, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn bans(what: &str) -> Value {
    json!({"effects":[{"op":"special","what":what}]})
}

fn guard(what: &str) -> Value {
    minion(&json!({"burrowing":true,"staticProgram":bans(what)}))
}

fn ground(what: &str) -> Value {
    json!({"cardType":"site","elements":["earth"],"staticProgram":bans(what)})
}

fn can(session: &Session, wanted: impl Fn(&Value) -> bool) -> bool {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .any(|action| wanted(&action.descriptor))
}

fn can_summon(session: &Session, card: &str, cell: &str) -> bool {
    can(session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == card && d["cell"] == cell
    })
}

fn walk(session: &mut Session, id: &Value, to: &str) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "move-and-attack" && d["unitInstanceId"] == *id && d["to"]["cell"] == to
    })
    .map(|(_, events)| events)
}

fn cast(session: &mut Session, card: &str, key: &str, value: &Value) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card && d[key] == *value
    })
    .map(|(_, events)| events)
}

#[test]
fn nobody_is_summoned_to_a_waste_or_in_front_of_it() {
    let cards = json!({"waste":ground("bar-summons-ahead")});
    scenario(
        &cards,
        &["waste", "land", "waste", "land", "waste", "land"],
        &["plain"; 6],
        |session| {
            play_site(session, "land", "C4")?;
            let walker = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "waste", "C1")?;
            assert!(!can_summon(session, "plain", "C1"));
            assert!(can_summon(session, "plain", "C4"));
            pass(session, "atlas")?;
            play_site(session, "waste", "C3")?;
            assert!(!can_summon(session, "plain", "C3"));
            assert!(can_summon(session, "plain", "C4"));
            walk(session, &walker, "C3")?;
            act(session, |d| d["kind"] == "decline-attack");
            pass(session, "atlas")?;
            // In front of the waste on the first row, seen from its own side.
            play_site(session, "land", "C2")?;
            assert!(!can_summon(session, "plain", "C2"));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_loner_keeps_its_own_side_out() {
    let cards = json!({"loner":guard("bar-allies")});
    scenario(
        &cards,
        &LAND,
        &["loner", "plain", "loner", "plain", "loner", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let friend = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            summon(session, "loner", "C3", Some("underground"))?;
            assert!(!can_summon(session, "plain", "C3"));
            assert!(walk(session, &friend, "C3").is_none());
            pass(session, "atlas")?;
            assert!(can_summon(session, "plain", "C3"));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn guarded_sites_stand() {
    for what in ["fix-own-site", "spare-near-sites"] {
        let cards = json!({"guard":guard(what),
            "raze":spell("magic", &json!({"destroyTargetSite":true}))});
        scenario(
            &cards,
            &LAND,
            &["guard", "raze", "guard", "raze", "plain", "raze"],
            |session| {
                play_site(session, "land", "C4")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                summon(session, "guard", "C1", None)?;
                pass(session, "atlas")?;
                let target = state(session)["realm"]["sites"]["C1"]["instanceId"].clone();
                let events = cast(session, "raze", "targetSiteInstanceId", &target)?;
                event(&events, "site-destruction-prevented").unwrap();
                pass(session, "atlas")?;
                // Its own side can still destroy a site that is only spared by the enemy.
                let events = cast(session, "raze", "targetSiteInstanceId", &target)?;
                assert_eq!(
                    event(&events, "site-destroyed").is_some(),
                    what == "spare-near-sites"
                );
                checkpoint(session);
                Some(())
            },
        );
    }
}

fn paths(session: &Session) -> Vec<Value> {
    let actions = session.legal_actions().unwrap();
    actions
        .iter()
        .filter(|action| action.descriptor["kind"] == "shoot-projectile")
        .filter(|action| action.descriptor["direction"] == "south")
        .map(|action| {
            json!([
                action.descriptor["path"].as_array().unwrap().len(),
                action.descriptor["hit"].is_null()
            ])
        })
        .collect()
}

#[test]
fn shots_stop_before_a_thicket_and_before_an_enemy_knight() {
    let cards = json!({"copse":ground("stop-projectiles"),
        "knight":guard("stop-enemy-projectiles"),
        "archer":minion(&json!({"ranged":true,"charge":true}))});
    let run = |copse: bool, at: &'static str, expected: Value| {
        scenario(
            &cards,
            &["copse", "land", "copse", "land", "copse", "land"],
            &["knight", "archer", "knight", "archer", "plain", "archer"],
            |session| {
                play_site(session, "land", "C4")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                pass(session, "atlas")?;
                play_site(session, if copse { "copse" } else { "land" }, "C3")?;
                pass(session, "atlas")?;
                summon(session, if copse { "plain" } else { "knight" }, at, None)?;
                pass(session, "spellbook")?;
                summon(session, "archer", "C4", None)?;
                assert_eq!(paths(session), [expected.clone()]);
                checkpoint(session);
                Some(())
            },
        );
    };
    run(true, "C3", json!([1, true]));
    run(false, "C3", json!([1, true]));
    run(false, "C4", json!([1, true]));
}

#[test]
fn the_first_attack_from_a_thicket_cannot_be_defended() {
    let cards = json!({"thicket":ground("undefended-first-attack"),
        "runner":minion(&json!({"charge":true}))});
    scenario(
        &cards,
        &["thicket", "land", "thicket", "land", "land", "land"],
        &["runner", "runner", "plain", "plain", "runner", "plain"],
        |session| {
            play_site(session, "thicket", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            pass(session, "spellbook")?;
            let prey = summon(session, "plain", "C3", None)?;
            summon(session, "plain", "C3", None)?;
            pass(session, "spellbook")?;
            for first in [true, false] {
                let runner = summon(session, "runner", "C4", None)?;
                walk(session, &runner, "C3")?;
                checkpoint(session);
                act(session, |d| {
                    d["kind"] == "declare-attack" && d["target"]["instanceId"] == prey
                })?;
                assert_eq!(state(session)["phase"] == "defend", !first);
            }
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_fence_keeps_the_void_out_of_its_land() {
    let cards = json!({"fence":ground("bar-void-exit"),
        "ghost":minion(&json!({"voidwalk":true}))});
    scenario(
        &cards,
        &["fence", "land", "land", "land", "land", "fence"],
        &["ghost", "plain", "ghost", "plain", "ghost", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let ghost = summon(session, "ghost", "B4", Some("void"))?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            let enters = |session: &Session| {
                can(session, |d| {
                    d["kind"] == "move-and-attack"
                        && d["unitInstanceId"] == ghost
                        && d["to"]["region"] == "surface"
                })
            };
            assert!(enters(session));
            play_site(session, "fence", "C3")?;
            assert!(!enters(session));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn allies_near_the_driftwood_stay_dry() {
    let cards = json!({"land":{"cardType":"site","elements":["water"]},
        "drift":guard("keep-near-allies-dry"),
        "sink":spell("magic", &json!({"submergeTargetMinion":true}))});
    scenario(
        &cards,
        &LAND,
        &["drift", "plain", "sink", "drift", "plain", "sink"],
        |session| {
            play_site(session, "land", "C4")?;
            let plain = summon(session, "plain", "C4", None)?;
            summon(session, "drift", "C4", None)?;
            act(session, |d| {
                d["kind"] == "cast-magic" && d["target"]["instanceId"] == plain
            })?;
            assert_eq!(unit(session, &plain)?["region"], "surface");
            checkpoint(session);
            Some(())
        },
    );
}
