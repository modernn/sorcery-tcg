//! Detonating a carried artifact also hits whoever carried it, without what it gave them.

#[path = "common/turn_programs.rs"]
mod turn_programs;

use serde_json::{Value, json};
use turn_programs::{act, checkpoint, minion, opened, position, types, unit};

#[test]
fn the_bearer_takes_the_damage_without_the_artifacts_power() {
    for (defense, dies) in [(3, true), (4, false)] {
        let zero = json!({"air":0,"earth":0,"fire":0,"water":0});
        let mut session = opened(
            &["bearer", "relic", "spell"],
            &json!({
                "bearer":minion(&json!({"defense":defense})),
                "relic":{"cardType":"artifact","manaCost":0,"thresholds":zero,
                    "grantsBearerPower":2},
                "spell":{"cardType":"magic","manaCost":0,"thresholds":zero,
                    "destroyOwnArtifactAtLocationForAreaDamage":3},
            }),
        );
        let id = |descriptor: &Value| descriptor["cardInstanceId"].clone();
        let bearer = id(&act(&mut session, |d| d["kind"] == "summon-minion").0);
        let relic = id(&act(&mut session, |d| {
            d["kind"] == "cast-artifact" && d["bearer"]["instanceId"] == bearer
        })
        .0);
        let (_, receipt) = act(&mut session, |d| d["targetArtifactInstanceId"] == relic);
        assert!(position(&receipt, "artifact-destroyed") < position(&receipt, "damage-dealt"));
        assert_eq!(types(&receipt).contains(&"minion-died"), dies);
        assert_eq!(unit(&session, &bearer).is_none(), dies);
        checkpoint(&mut session);
    }
}
