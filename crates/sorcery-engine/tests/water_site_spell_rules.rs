//! Spells that target a water site reach it from the surface and from underwater, and cover the
//! whole site.

#[path = "common/turn_programs.rs"]
mod turn_programs;

use serde_json::{Value, json};
use turn_programs::{Session, act, checkpoint, minion, opened, unit};

fn spell(key: &str) -> Value {
    json!({"cardType":"magic","manaCost":0, key:true,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}})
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
