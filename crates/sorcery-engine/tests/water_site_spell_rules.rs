//! Spells that target a water site reach it from the surface and from underwater, and cover the
//! whole site. A pull that cannot find anyone still names its site, and its draw is from either deck.

#[path = "common/turn_programs.rs"]
mod turn_programs;

use serde_json::{Value, json};
use turn_programs::{Session, act, checkpoint, end_turn, minion, opened, state, types, unit};

const PULL: &str = "pullAdjacentAbovegroundUnitToTargetWaterSiteThenDrawSpell";

fn spell(key: &str) -> Value {
    json!({"cardType":"magic","manaCost":0, key:true,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}})
}

fn hand(session: &Session, zone: &str) -> usize {
    state(session)["players"]["north"]["hand"][zone]
        .as_array()
        .unwrap()
        .len()
}

/// North has a submerged Spellcaster and an ordinary ally at the water site C4, and the spell.
fn submerged(fact: &str) -> (Session, Value, Value) {
    let mut session = opened(
        &["caster", "ally", "spell"],
        &json!({
            "ally":minion(&json!({})),
            "caster":minion(&json!({"spellcaster":true,"submerge":true})),
            "site":{"cardType":"site","elements":["water"]},
            "spell":spell(fact),
        }),
    );
    let mut summon = |card: &str, region: Value| {
        act(&mut session, |d| {
            d["kind"] == "summon-minion"
                && d["cardId"] == card
                && d["cell"] == "C4"
                && (d["region"] == region || region.is_null() && d["region"] == "surface")
        })
        .0["cardInstanceId"]
            .clone()
    };
    let caster = summon("caster", json!("underwater"));
    let ally = summon("ally", Value::Null);
    (session, caster, ally)
}

#[test]
fn allies_are_warded_above_and_below_wherever_the_caster_is() {
    for underwater in [false, true] {
        let (mut session, caster, ally) = submerged("wardEachAlliedMinionAtTargetWaterSite");
        act(&mut session, |d| {
            d["kind"] == "cast-magic" && (d["casterInstanceId"] == caster) == underwater
        });
        for id in [&caster, &ally] {
            assert_eq!(unit(&session, id).unwrap()["warded"], true);
        }
        checkpoint(&mut session);
    }
}

#[test]
fn a_pull_without_anyone_to_pull_names_its_site_and_draws_from_either_deck() {
    for underwater in [false, true] {
        for (zone, event) in [("atlas", "site-drawn"), ("spellbook", "spell-drawn")] {
            let (mut session, caster, _) = submerged(PULL);
            let before = hand(&session, zone);
            let (cast, receipt) = act(&mut session, |d| {
                d["kind"] == "cast-magic"
                    && d["drawZone"] == zone
                    && (d["casterInstanceId"] == caster) == underwater
            });
            assert_eq!(cast["targetLocation"]["cell"], "C4");
            assert!(cast["target"].is_null());
            assert_eq!(types(&receipt), ["magic-cast", event, "magic-resolved"]);
            // The spell itself leaves the hand of spells.
            let after = before + usize::from(zone == "atlas");
            assert_eq!(hand(&session, zone), after);
            checkpoint(&mut session);
        }
    }
}

#[test]
fn a_submerged_caster_pulls_a_unit_onto_the_surface() {
    let (mut session, caster, ally) = submerged(PULL);
    for _ in 0..2 {
        end_turn(&mut session);
        act(&mut session, |d| {
            d["kind"] == "draw" && d["zone"] == "atlas"
        });
        if state(&session)["decisionSeat"] == "south" {
            act(&mut session, |d| d["kind"] == "play-site");
        }
    }
    act(&mut session, |d| {
        d["kind"] == "play-site" && d["cell"] == "C3"
    });
    act(&mut session, |d| {
        d["kind"] == "cast-magic"
            && d["casterInstanceId"] == caster
            && d["targetLocation"]["cell"] == "C3"
            && d["target"]["instanceId"] == ally
    });
    let pulled = unit(&session, &ally).unwrap();
    assert_eq!(pulled["location"], "C3");
    assert_eq!(pulled["region"], "surface");
    checkpoint(&mut session);
}

#[test]
fn a_pull_needs_a_water_site() {
    let session = opened(&["spell", "spell", "spell"], &json!({"spell":spell(PULL)}));
    assert!(
        !session
            .legal_actions()
            .unwrap()
            .iter()
            .any(|action| action.descriptor["kind"] == "cast-magic")
    );
}
