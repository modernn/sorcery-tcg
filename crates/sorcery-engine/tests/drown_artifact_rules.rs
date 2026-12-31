//! Sinking an artifact: Drown takes one underwater, Bury underground. A carried artifact goes
//! alone, and Stealth hides what an enemy minion carries.

#[path = "common/turn_programs.rs"]
mod turn_programs;

use serde_json::{Value, json};
use turn_programs::{Session, act, checkpoint, end_turn, minion, opened, state, types, unit};

fn artifact(session: &Session, id: &Value) -> Value {
    state(session)["realm"]["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|artifact| artifact["instanceId"] == *id)
        .cloned()
        .unwrap()
}

/// North's minion at C4 carries an artifact, and north holds the spell.
fn carried(spell: &str, element: &str, bearer: &Value) -> (Session, Value, Value) {
    let zero = json!({"air":0,"earth":0,"fire":0,"water":0});
    let mut session = opened(
        &["bearer", "relic", "spell"],
        &json!({
            "bearer":minion(bearer),
            "plain":{"cardType":"magic","manaCost":0,"thresholds":zero,spell:true},
            "relic":{"cardType":"artifact","manaCost":0,"thresholds":zero,"grantsBearerPower":2},
            "site":{"cardType":"site","elements":[element]},
            "spell":{"cardType":"magic","manaCost":0,"thresholds":zero,spell:true},
        }),
    );
    let bearer = act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cell"] == "C4"
    })
    .0["cardInstanceId"]
        .clone();
    let relic = act(&mut session, |d| {
        d["kind"] == "cast-artifact" && d["bearer"]["instanceId"] == bearer
    })
    .0["cardInstanceId"]
        .clone();
    (session, bearer, relic)
}

#[test]
fn a_sunk_artifact_leaves_its_bearer_only_where_the_site_has_that_region() {
    for (spell, element, region) in [
        ("submergeTargetMinion", "water", "underwater"),
        ("submergeTargetMinion", "earth", "surface"),
        ("burrowTargetMinionOrArtifact", "earth", "underground"),
        ("burrowTargetMinionOrArtifact", "water", "surface"),
    ] {
        let (mut session, bearer, relic) = carried(spell, element, &json!({}));
        let (_, receipt) = act(&mut session, |d| d["targetArtifactInstanceId"] == relic);
        let sinks = region != "surface";
        let event = if region == "underwater" {
            "artifact-submerged"
        } else {
            "artifact-burrowed"
        };
        assert_eq!(types(&receipt).contains(&event), sinks);
        let after = artifact(&session, &relic);
        assert_eq!(after["region"] == region, sinks, "{after}");
        assert_eq!(unit(&session, &bearer).unwrap()["region"], "surface");
        checkpoint(&mut session);
    }
}

#[test]
fn stealth_hides_a_carried_artifact_from_the_opponent_only() {
    for stealth in [false, true] {
        let bearer = if stealth {
            json!({"stealth":true})
        } else {
            json!({})
        };
        let (mut session, _, relic) = carried("submergeTargetMinion", "water", &bearer);
        let offered = |session: &Session| {
            session
                .legal_actions()
                .unwrap()
                .iter()
                .any(|action| action.descriptor["targetArtifactInstanceId"] == relic)
        };
        assert!(offered(&session));
        end_turn(&mut session);
        act(&mut session, |d| {
            d["kind"] == "draw" && d["zone"] == "atlas"
        });
        act(&mut session, |d| {
            d["kind"] == "play-site" && d["cell"] == "C1"
        });
        assert_eq!(offered(&session), !stealth);
        checkpoint(&mut session);
    }
}
