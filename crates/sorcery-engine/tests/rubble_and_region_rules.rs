//! Rubble is a site for everything but placing a new one, and a unit acts within its own region:
//! storms, holds, teleports, shots and forward-only steps.

#[path = "common/turn_programs.rs"]
mod turn_programs;

use serde_json::{Value, json};
use turn_programs::{Session, act, checkpoint, end_turn, manifest, minion, opened, state, unit};

const STORM: &str = "atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep";
const TANGLE: &str = "immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns";

fn aura(key: &str, value: &Value) -> Value {
    json!({"cardType":"aura","manaCost":0, key:value,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}})
}

/// A site that can turn itself or a nearby site into Rubble.
fn sinking_site() -> Value {
    json!({"cardType":"site","elements":["earth"],"sacrificeToDestroyNearbySite":true})
}

fn pass(session: &mut Session) {
    end_turn(session);
    act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
}

fn play(session: &mut Session, cell: &str) {
    act(session, |d| d["kind"] == "play-site" && d["cell"] == cell);
}

fn summon_at(session: &mut Session, card: &str, cell: &str, region: &str) -> Value {
    act(session, |d| {
        d["kind"] == "summon-minion"
            && d["cardId"] == card
            && d["cell"] == cell
            && (d["region"] == region || region == "surface" && d["region"].is_null())
    })
    .0["cardInstanceId"]
        .clone()
}

/// Turns the site at `cell` into Rubble by sacrificing it.
fn ruin(session: &mut Session, cell: &str) {
    let site = state(session)["realm"]["sites"][cell]["instanceId"].clone();
    act(session, |d| {
        d["kind"] == "activate-site-destruction"
            && d["sourceSiteInstanceId"] == site
            && d["targetCell"] == cell
    });
}

fn destinations(session: &Session, id: &Value) -> Vec<(String, String)> {
    let mut found: Vec<_> = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .map(|action| action.descriptor)
        .filter(|d| d["kind"] == "move-and-attack" && d["unitInstanceId"] == *id)
        .filter(|d| d["from"] != d["to"])
        .map(|d| {
            let part = |key: &str| d["to"][key].as_str().unwrap().to_owned();
            (part("cell"), part("region"))
        })
        .collect();
    found.sort();
    found.dedup();
    found
}

fn walk(session: &mut Session, id: &Value, cell: &str) {
    act(session, |d| {
        d["kind"] == "move-and-attack" && d["unitInstanceId"] == *id && d["to"]["cell"] == cell
    });
    if state(session)["phase"] != "main" {
        act(session, |d| d["kind"] == "decline-attack");
    }
}

fn cells(cells: &[&str]) -> Vec<(String, String)> {
    cells
        .iter()
        .map(|cell| ((*cell).to_owned(), "surface".to_owned()))
        .collect()
}

#[test]
fn a_storm_neither_holds_nor_grounds_minions_but_a_tangle_does() {
    for (key, value, holds) in [(STORM, json!(3), false), (TANGLE, json!(true), true)] {
        let mut session = opened(
            &["aura", "flyer", "flyer"],
            &json!({"aura":aura(key, &value),"flyer":minion(&json!({"airborne":true}))}),
        );
        let flyer = summon_at(&mut session, "flyer", "C4", "surface");
        pass(&mut session);
        play(&mut session, "C1");
        pass(&mut session);
        play(&mut session, "C3");
        let before = destinations(&session, &flyer);
        assert_eq!(before, cells(&["C3"]));
        act(&mut session, |d| {
            d["kind"] == "cast-aura" && d["cells"] == json!(["B3", "B4", "C3", "C4"])
        });
        assert_eq!(
            state(&session)["realm"].get("immobileAreas").is_some(),
            holds
        );
        let after = destinations(&session, &flyer);
        assert_eq!(after, if holds { Vec::new() } else { before });
        checkpoint(&mut session);
    }
}

#[test]
fn a_storm_hits_units_standing_on_rubble() {
    let mut session = opened(
        &["aura", "plain", "plain"],
        &json!({"aura":aura(STORM, &json!(3)),"site":sinking_site()}),
    );
    act(&mut session, |d| {
        d["kind"] == "cast-aura" && d["cells"] == json!(["B3", "B4", "C3", "C4"])
    });
    ruin(&mut session, "C4");
    end_turn(&mut session);
    let avatar = &state(&session)["players"]["north"]["avatar"];
    assert_eq!(avatar["location"], "C4");
    assert_eq!(avatar["life"], 17);
    checkpoint(&mut session);
}

#[test]
fn a_tangle_holds_minions_on_rubble() {
    let mut session = opened(
        &["aura", "plain", "plain"],
        &json!({"aura":aura(TANGLE, &json!(true)),"site":sinking_site()}),
    );
    let held = summon_at(&mut session, "plain", "C4", "surface");
    pass(&mut session);
    play(&mut session, "C1");
    pass(&mut session);
    play(&mut session, "C3");
    ruin(&mut session, "C4");
    assert_eq!(destinations(&session, &held), cells(&["C3"]));
    act(&mut session, |d| {
        d["kind"] == "cast-aura" && d["cells"] == json!(["B3", "B4", "C3", "C4"])
    });
    assert_eq!(destinations(&session, &held), []);
    checkpoint(&mut session);
}

#[test]
fn a_random_teleport_can_choose_rubble() {
    let mut session = opened(
        &["haunt", "plain", "plain"],
        &json!({
            "haunt":minion(&json!({"voidwalk":true,
                "atStartOfControllerTurnTeleportToRandomSiteOrVoid":true})),
            "site":sinking_site(),
        }),
    );
    summon_at(&mut session, "haunt", "C4", "surface");
    ruin(&mut session, "C4");
    pass(&mut session);
    play(&mut session, "C1");
    let mut receipt = end_turn(&mut session);
    if receipt.random_draws.is_empty() {
        receipt = act(&mut session, |d| d["kind"] == "resolve-start-turn-trigger").1;
    }
    let draw = &receipt.random_draws[0];
    assert_eq!(draw["purpose"], "start_turn_random_teleport");
    assert_eq!(
        draw["domain"]["exclusiveMaximum"], 20,
        "every square of the realm: {draw}"
    );
}

#[test]
fn a_teleport_reaches_a_pass_with_a_minion_atop_it_but_a_step_does_not() {
    let cards = json!({
        "haunt":minion(&json!({"voidwalk":true,
            "atStartOfControllerTurnTeleportToRandomSiteOrVoid":true})),
        "site":{"cardType":"site","elements":["earth"],
            "blocksGroundMinionEntryWhileMinionAtop":true},
    });
    let arrived = (1..=2000).any(|seed| {
        let encoded = manifest(seed, &["haunt", "plain", "plain"], &cards);
        let mut session = Session::new(&encoded).unwrap();
        for _ in 0..2 {
            act(&mut session, |d| {
                d["kind"] == "mulligan"
                    && d["atlasOrder"] == json!([])
                    && d["spellbookOrder"] == json!([])
            });
        }
        let hand = state(&session)["players"]["north"]["hand"]["spellbook"].clone();
        let holds = |id: &str| hand.as_array().unwrap().iter().any(|c| c["cardId"] == id);
        if !holds("haunt") || !holds("plain") {
            return false;
        }
        play(&mut session, "C4");
        let haunt = summon_at(&mut session, "haunt", "C4", "surface");
        pass(&mut session);
        play(&mut session, "C1");
        summon_at(&mut session, "plain", "C1", "surface");
        if end_turn(&mut session).random_draws.is_empty() {
            act(&mut session, |d| d["kind"] == "resolve-start-turn-trigger");
        }
        if unit(&session, &haunt).unwrap()["location"] != "C1" {
            return false;
        }
        checkpoint(&mut session);
        true
    });
    assert!(arrived, "no seed teleported onto the occupied pass");
}

#[test]
fn a_minion_in_the_void_shoots_along_the_void_and_may_step_after() {
    let mut session = opened(
        &["archer", "archer", "archer"],
        &json!({"archer":minion(&json!({
            "ranged":true,"voidwalk":true,"mayStepAfterRangedStrike":true}))}),
    );
    let first = summon_at(&mut session, "archer", "C4", "surface");
    let second = summon_at(&mut session, "archer", "C4", "surface");
    let round = |session: &mut Session, site: Option<&str>| {
        pass(session);
        if let Some(cell) = site {
            play(session, cell);
        }
        pass(session);
    };
    round(&mut session, Some("C1"));
    walk(&mut session, &first, "D4");
    round(&mut session, None);
    walk(&mut session, &first, "E4");
    walk(&mut session, &second, "D4");
    round(&mut session, None);
    let mut shots: Vec<_> = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .map(|action| action.descriptor)
        .filter(|d| d["kind"] == "shoot-projectile" && d["shooterInstanceId"] == second)
        .map(|d| {
            let path = d["path"].as_array().unwrap();
            assert!(path.iter().all(|location| location["region"] == "void"));
            let last = path.last().unwrap()["cell"].clone();
            (
                d["direction"].as_str().unwrap().to_owned(),
                last,
                d["hit"]["instanceId"].clone(),
            )
        })
        .collect();
    shots.sort_by_key(|(direction, ..)| direction.clone());
    assert_eq!(
        shots,
        [
            ("east".to_owned(), json!("E4"), first.clone()),
            ("north".to_owned(), json!("D4"), Value::Null),
            ("south".to_owned(), json!("D3"), Value::Null),
            ("west".to_owned(), json!("D4"), Value::Null),
        ],
        "the shot west stops before the site at C4"
    );
    act(&mut session, |d| {
        d["kind"] == "shoot-projectile"
            && d["shooterInstanceId"] == second
            && d["direction"] == "east"
    });
    assert_eq!(unit(&session, &first).unwrap()["damage"], 1);
    checkpoint(&mut session);
    act(&mut session, |d| {
        d["kind"] == "resolve-ranged-step"
            && d["to"] == json!({"cell":"D3","region":"void"})
            && d["from"] == json!({"cell":"D4","region":"void"})
    });
    assert_eq!(unit(&session, &second).unwrap()["location"], "D3");
    checkpoint(&mut session);
}

#[test]
fn a_burrowed_minion_shoots_underground_past_whatever_stands_above() {
    let mut session = opened(
        &["archer", "archer", "archer"],
        &json!({"archer":minion(&json!({"ranged":true,"burrowing":true}))}),
    );
    let shooter = summon_at(&mut session, "archer", "C4", "underground");
    pass(&mut session);
    play(&mut session, "C1");
    pass(&mut session);
    play(&mut session, "C3");
    let above = summon_at(&mut session, "archer", "C3", "surface");
    let below = summon_at(&mut session, "archer", "C3", "underground");
    act(&mut session, |d| {
        d["kind"] == "shoot-projectile"
            && d["shooterInstanceId"] == shooter
            && d["direction"] == "south"
    });
    assert_eq!(unit(&session, &above).unwrap()["damage"], 0);
    assert_eq!(unit(&session, &below).unwrap()["damage"], 1);
    checkpoint(&mut session);
}

#[test]
fn a_forward_only_minion_steps_forward_into_and_out_of_the_void() {
    let mut session = opened(
        &["phalanx", "phalanx", "phalanx"],
        &json!({"phalanx":minion(&json!({
            "movesOnlyForward":true,"voidwalk":true,"burrowing":true}))}),
    );
    let phalanx = summon_at(&mut session, "phalanx", "C4", "surface");
    pass(&mut session);
    play(&mut session, "C1");
    pass(&mut session);
    let void = |cell: &str| (cell.to_owned(), "void".to_owned());
    // Neither sideways into the void nor down through its own site.
    assert_eq!(destinations(&session, &phalanx), [void("C3")]);
    walk(&mut session, &phalanx, "C3");
    pass(&mut session);
    play(&mut session, "C2");
    pass(&mut session);
    let onward = destinations(&session, &phalanx);
    assert!(onward.contains(&("C2".to_owned(), "surface".to_owned())));
    assert!(onward.iter().all(|(cell, _)| cell == "C2"), "{onward:?}");
    checkpoint(&mut session);
}
