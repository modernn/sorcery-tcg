//! Joined realm edges, a minion that attacks unharmed, one that wakes at its first wound, an Aura
//! that disables what stands atop, and a site that evens out affinity. Definitions are synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, event, manifest, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

fn legal(session: &Session, predicate: impl Fn(&Value) -> bool) -> Vec<Value> {
    session
        .legal_actions()
        .unwrap()
        .into_iter()
        .map(|action| action.descriptor.clone())
        .filter(|descriptor| predicate(descriptor))
        .collect()
}

fn steps(session: &Session, id: &Value) -> Vec<String> {
    let mut cells: Vec<_> = legal(session, |d| {
        d["kind"] == "move-and-attack" && d["unitInstanceId"] == *id
    })
    .iter()
    .map(|d| d["to"]["cell"].as_str().unwrap().to_owned())
    .collect();
    cells.sort();
    cells.dedup();
    cells
}

/// Moves `attacker` to `cell`, attacks `target` there and lets the fight or strike happen.
fn attack(
    session: &mut Session,
    attacker: &Value,
    cell: &str,
    target: &Value,
) -> Option<common::Events> {
    act(session, |d| {
        d["kind"] == "move-and-attack"
            && d["unitInstanceId"] == *attacker
            && d["to"]["cell"] == cell
    })?;
    let (_, mut events) = act(session, |d| {
        d["kind"] == "declare-attack" && d["target"]["instanceId"] == *target
    })?;
    while state(session)["phase"] == "defend" {
        events.extend(
            act(session, |d| {
                d["kind"] == "close-defend" && d["originalTargetParticipates"] != false
            })?
            .1,
        );
    }
    Some(events)
}

#[test]
fn joined_edges_let_only_their_minion_step_across() {
    let cards = json!({
        "loop":minion(&json!({"charge":true,"connectsTopBottom":true,"connectsSides":true})),
        "side":minion(&json!({"charge":true,"connectsSides":true})),
    });
    scenario(
        &cards,
        &["land"; 6],
        &["loop", "side", "plain", "loop", "side", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            let across = summon(session, "loop", "C4", None)?;
            let side = summon(session, "side", "C4", None)?;
            assert_eq!(steps(session, &across), ["C1", "C3", "C4"]);
            assert_eq!(steps(session, &side), ["C3", "C4"]);
            Some(())
        },
    );
}

#[test]
fn own_shots_cross_the_top_edge_and_end_before_they_come_back() {
    let shooter = |extra| {
        minion(&common::with(
            json!({"charge":true,"ranged":true,"rangedSteps":5}),
            &extra,
        ))
    };
    let cards = json!({
        "over":shooter(json!({"projectilesConnectTopBottom":true})),
        "short":shooter(json!({})),
    });
    scenario(
        &cards,
        &["land"; 6],
        &["over", "short", "plain", "over", "short", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            let over = summon(session, "over", "C4", None)?;
            let short = summon(session, "short", "C4", None)?;
            let shots = |id: &Value, direction: &str| {
                legal(session, |d| {
                    d["kind"] == "shoot-projectile"
                        && d["shooterInstanceId"] == *id
                        && d["direction"] == direction
                })
            };
            let north = shots(&over, "north");
            assert_eq!(north.len(), 1);
            assert_eq!(north[0]["path"].as_array().unwrap().len(), 2);
            assert_eq!(north[0]["hit"]["kind"], "avatar");
            assert!(shots(&short, "north").iter().all(|d| d["hit"].is_null()));
            // Southward it stops at the void.
            assert!(shots(&over, "south").iter().all(|d| d["hit"].is_null()));
            assert!(
                steps(session, &over).iter().all(|cell| cell != "C1"),
                "only its shots cross"
            );
            Some(())
        },
    );
}

#[test]
fn an_attacker_can_be_unharmed_while_it_attacks_only() {
    let devil = minion(&json!({"charge":true,"defense":1,"staticProgram":{
        "condition":"source-attacking","effects":[{"op":"prevent-damage","recipients":"self"}]}}));
    scenario(
        &json!({"devil":devil,"hitter":minion(&json!({"charge":true,"attack":2}))}),
        &["land"; 6],
        &["devil", "hitter", "plain", "devil", "hitter", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let prey = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let devil = summon(session, "devil", "C4", None)?;
            let events = attack(session, &devil, "C4", &prey)?;
            assert!(event(&events, "fight-resolved").is_some() || !events.is_empty());
            assert_eq!(unit(session, &devil)?["damage"], 0);
            assert_eq!(unit(session, &prey)?["damage"], 1);
            checkpoint(session);
            pass(session, "atlas")?;
            let hitter = summon(session, "hitter", "C4", None)?;
            attack(session, &hitter, "C4", &devil)?;
            assert!(unit(session, &devil).is_none(), "not while it is attacked");
            Some(())
        },
    );
}

#[test]
fn the_first_wound_each_turn_untaps_a_survivor() {
    let worker = minion(&json!({"charge":true,"defense":5,"untapsAtFirstDamageEachTurn":true}));
    scenario(
        &json!({"worker":worker}),
        &["land"; 6],
        &["worker", "plain", "plain", "worker", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let prey = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let worker = summon(session, "worker", "C4", None)?;
            let events = attack(session, &worker, "C4", &prey)?;
            assert!(event(&events, "minion-untapped").is_some());
            assert_eq!(unit(session, &worker)?["tapped"], false);
            checkpoint(session);
            let events = attack(session, &worker, "C4", &prey)?;
            assert!(event(&events, "minion-untapped").is_none());
            let after = unit(session, &worker)?;
            assert_eq!(
                (&after["tapped"], &after["damage"]),
                (&json!(true), &json!(2))
            );
            Some(())
        },
    );
}

#[test]
fn an_aura_disables_minions_atop_the_sites_it_covers() {
    let ice = spell(
        "aura",
        &json!({"disableMinionsAndArtifactsAtopAffectedSites":true}),
    );
    scenario(
        &json!({"ice":ice,"sneak":minion(&json!({"stealth":true})),
            "digger":minion(&json!({"burrowing":true}))}),
        &["land"; 6],
        &["ice", "sneak", "digger", "plain", "sneak", "digger"],
        |session| {
            play_site(session, "land", "C4")?;
            let sneak = summon(session, "sneak", "C4", None)?;
            let digger = summon(session, "digger", "C4", Some("underground"))?;
            act(session, |d| {
                d["kind"] == "cast-aura" && d["cells"].as_array().unwrap().contains(&json!("C4"))
            })?;
            assert_eq!(unit(session, &sneak)?["stealthed"], false);
            checkpoint(session);
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            assert!(steps(session, &sneak).is_empty(), "disabled");
            assert!(!steps(session, &digger).is_empty(), "not below the site");
            Some(())
        },
    );
}

#[test]
fn a_site_raises_the_lower_of_two_affinities() {
    let cards = json!({
        "even":{"cardType":"site","elements":[],"evensAffinity":["earth","fire"]},
        "flame":spell("minion", &json!({"attack":1,"defense":1,
            "thresholds":{"air":0,"earth":0,"fire":1,"water":0}})),
    });
    scenario(
        &cards,
        &["even", "land", "even", "land", "even", "land"],
        &["flame", "flame", "flame", "flame", "flame", "plain"],
        |session| {
            let castable = |session: &Session| {
                !legal(session, |d| {
                    d["kind"] == "summon-minion" && d["cardId"] == "flame"
                })
                .is_empty()
            };
            play_site(session, "even", "C4")?;
            assert!(!castable(session), "it gives nothing by itself");
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            assert!(castable(session), "one earth is also one fire");
            Some(())
        },
    );
}

#[test]
fn unclear_shapes_are_refused() {
    let load = |card: Value| {
        Game::from_manifest_json(&manifest(
            1,
            &json!({"odd":card}),
            &["land"; 6],
            &["odd"; 6],
        ))
    };
    for extra in [
        json!({"connectsSides":true,"occupiesSquareArea":2}),
        json!({"untapsAtFirstDamageEachTurn":true,"staticProgram":{"effects":[
            {"op":"prevent-damage","recipients":"self","limit":"first-each-turn"}]}}),
        json!({"staticProgram":{"condition":"source-attacking","effects":[
            {"op":"prevent-damage","recipients":"self","limit":"first-each-turn"}]}}),
    ] {
        assert!(load(minion(&extra)).is_err(), "{extra}");
    }
}
