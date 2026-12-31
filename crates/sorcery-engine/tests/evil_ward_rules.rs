//! Demon, Monster and Undead minions are Evil, so nothing gives one a Ward.

#[path = "common/turn_programs.rs"]
mod turn_programs;

use serde_json::{Value, json};
use turn_programs::{act, checkpoint, minion, opened, types, unit};

fn magic(key: &str) -> Value {
    json!({"cardType":"magic","manaCost":0, key:true,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}})
}

/// Printed facts, and whether they make the minion Evil.
fn kinds() -> Vec<(Value, bool)> {
    vec![
        (json!({"undead":true}), true),
        (json!({"demon":true}), true),
        (json!({"subtypes":["Undead"]}), true),
        (json!({"subtypes":["Demon"]}), true),
        (json!({"subtypes":["Beast","Monster"]}), true),
        (json!({"subtypes":["Beast"]}), false),
        (json!({}), false),
    ]
}

#[test]
fn an_evil_minion_is_not_warded_with_the_other_allies_at_the_site() {
    for (facts, evil) in kinds() {
        let mut session = opened(
            &["ally", "other", "spell"],
            &json!({
                "ally":minion(&facts),
                "other":minion(&json!({})),
                "site":{"cardType":"site","elements":["water"]},
                "spell":magic("wardEachAlliedMinionAtTargetWaterSite"),
            }),
        );
        let mut summon = |card: &str| {
            act(&mut session, |d| {
                d["kind"] == "summon-minion" && d["cardId"] == card && d["cell"] == "C4"
            })
            .0["cardInstanceId"]
                .clone()
        };
        let ally = summon("ally");
        let other = summon("other");
        let (_, receipt) = act(&mut session, |d| d["kind"] == "cast-magic");
        assert_eq!(unit(&session, &ally).unwrap()["warded"] == true, !evil);
        assert_eq!(unit(&session, &other).unwrap()["warded"], true);
        let warded = types(&receipt)
            .iter()
            .filter(|kind| **kind == "minion-warded")
            .count();
        assert_eq!(warded, if evil { 1 } else { 2 });
        checkpoint(&mut session);
    }
}

#[test]
fn an_evil_minion_cannot_be_chosen_to_be_warded() {
    for (facts, evil) in kinds() {
        let mut session = opened(
            &["ally", "spell", "spell"],
            &json!({"ally":minion(&facts),"spell":magic("wardNearbyMinionOrSite")}),
        );
        let ally = act(&mut session, |d| d["kind"] == "summon-minion").0["cardInstanceId"].clone();
        let offered = session
            .legal_actions()
            .unwrap()
            .iter()
            .any(|action| action.descriptor["target"]["instanceId"] == ally);
        assert_eq!(offered, !evil);
        checkpoint(&mut session);
    }
}

#[test]
fn an_evil_minion_does_not_enter_with_its_printed_ward() {
    for (mut facts, evil) in kinds() {
        facts["ward"] = json!(true);
        let mut session = opened(&["ally", "ally", "ally"], &json!({"ally":minion(&facts)}));
        let ally = act(&mut session, |d| d["kind"] == "summon-minion").0["cardInstanceId"].clone();
        assert_eq!(unit(&session, &ally).unwrap()["warded"] == true, !evil);
        checkpoint(&mut session);
    }
}
