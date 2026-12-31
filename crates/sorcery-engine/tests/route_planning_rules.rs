//! A unit with more routes than can be listed plans one step by step.
//! Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, event, minion, pass, play_site, scenario, state, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const ATLAS: [&str; 8] = [
    "ridge", "ridge", "ridge", "ridge", "ridge", "ridge", "ridge", "land",
];
const SPELLS: [&str; 7] = [
    "flyer", "flyer", "flyer", "flyer", "plain", "plain", "plain",
];

fn cards(flyer: &Value) -> Value {
    let mut flyer = flyer.clone();
    flyer["airborne"] = json!(true);
    json!({
        "flyer":minion(&flyer),
        "ridge":{"cardType":"site","elements":["air"],"airborneMinionsAtopMoveFreelyAway":true},
    })
}

/// North flies from C4 over a square of four ridges; every step between them is free.
fn ridges(session: &mut Session) -> Option<Value> {
    play_site(session, "ridge", "C4")?;
    let flyer = summon(session, "flyer", "C4", None)?;
    for site in ["C3", "B3", "B4"] {
        pass(session, "atlas")?;
        if site == "C3" {
            play_site(session, "land", "C1")?;
        }
        pass(session, "atlas")?;
        play_site(session, "ridge", site)?;
    }
    Some(flyer)
}

fn offers(session: &Session, kind: &str, id: &Value) -> Vec<Vec<Value>> {
    session
        .legal_actions()
        .unwrap()
        .into_iter()
        .filter(|action| {
            action.descriptor["kind"] == kind && action.descriptor["unitInstanceId"] == *id
        })
        .map(|action| action.descriptor["path"].as_array().unwrap().clone())
        .collect()
}

/// Plans until all that is left can be listed, checking at each stop that nothing in the realm
/// has changed. Returns the plan.
fn plan(session: &mut Session, id: &Value, finish: &str) -> Vec<Value> {
    let mut planned: Vec<Value> = Vec::new();
    while let Some(next) = offers(session, "plan-route", id).pop() {
        let before = unit(session, id).unwrap();
        assert!(next.starts_with(&planned));
        act(session, |d| {
            d["kind"] == "plan-route" && d["path"].as_array() == Some(&next)
        })
        .unwrap();
        planned = next;
        assert_eq!(unit(session, id).unwrap(), before);
        assert_eq!(state(session)["phase"], "route");
        assert_eq!(state(session)["pendingRoute"]["path"], json!(planned));
        for action in session.legal_actions().unwrap() {
            let d = &action.descriptor;
            assert!(d["kind"] == finish || d["kind"] == "plan-route", "{d}");
            assert_eq!(d["unitInstanceId"], *id);
            assert!(d["path"].as_array().unwrap().starts_with(&planned));
        }
        assert!(offers(session, finish, id).len() <= 256);
        checkpoint(session);
    }
    assert!(planned.len() > 2, "more than one step was planned");
    planned
}

#[test]
fn a_flyer_among_ridges_plans_a_long_route_and_then_flies_it() {
    scenario(&cards(&json!({})), &ATLAS, &SPELLS, |session| {
        let flyer = ridges(session)?;
        let listed = offers(session, "move-and-attack", &flyer);
        assert!(listed.len() > 16 && listed.len() <= 256, "{}", listed.len());
        let longest = listed.iter().map(Vec::len).max().unwrap();
        let planned = plan(session, &flyer, "move-and-attack");
        let route = offers(session, "move-and-attack", &flyer)
            .into_iter()
            .max_by_key(Vec::len)
            .unwrap();
        assert!(route.len() > longest && route.starts_with(&planned));
        let (_, events) = act(session, |d| {
            d["kind"] == "move-and-attack" && d["path"].as_array() == Some(&route)
        })
        .unwrap();
        let moved = event(&events, "move-and-attack-activated").unwrap();
        assert_eq!(moved["path"], json!(route));
        let landed = unit(session, &flyer).unwrap();
        assert_eq!(landed["location"], route.last().unwrap()["cell"]);
        assert_eq!(landed["tapped"], true);
        assert!(state(session)["pendingRoute"].is_null());
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_defender_plans_only_routes_that_reach_the_fight() {
    scenario(&cards(&json!({})), &ATLAS, &SPELLS, |session| {
        let flyer = ridges(session)?;
        pass(session, "spellbook")?;
        let raider = summon(session, "plain", "C4", None)?;
        pass(session, "spellbook")?;
        pass(session, "spellbook")?;
        act(session, |d| {
            d["kind"] == "move-and-attack"
                && d["unitInstanceId"] == raider
                && d["to"]["cell"] == "C3"
        })?;
        act(session, |d| {
            d["kind"] == "declare-attack" && d["target"]["kind"] == "site"
        })?;
        let listed = offers(session, "defend", &flyer);
        assert!(!listed.is_empty() && listed.len() <= 256);
        assert!(
            listed
                .iter()
                .all(|path| path.last().unwrap()["cell"] == "C3")
        );
        plan(session, &flyer, "defend");
        act(session, |d| d["kind"] == "defend").unwrap();
        assert_eq!(state(session)["phase"], "defend");
        assert_eq!(unit(session, &flyer).unwrap()["location"], "C3");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_flyer_that_must_attack_plans_only_routes_to_an_enemy() {
    let cards = cards(&json!({"mustAttackAUnitIfAble":true}));
    scenario(&cards, &ATLAS, &SPELLS, |session| {
        let flyer = ridges(session)?;
        pass(session, "spellbook")?;
        let prey = summon(session, "plain", "B4", None)?;
        pass(session, "spellbook")?;
        assert!(session.legal_actions().unwrap().iter().all(|action| {
            let kind = &action.descriptor["kind"];
            kind == "move-and-attack" || kind == "plan-route"
        }));
        plan(session, &flyer, "move-and-attack");
        for action in session.legal_actions().unwrap() {
            let d = &action.descriptor;
            assert!(d["kind"] == "plan-route" || d["to"]["cell"] == "B4", "{d}");
        }
        assert!(unit(session, &prey).is_some());
        Some(())
    });
}
