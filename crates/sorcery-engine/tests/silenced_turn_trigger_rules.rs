//! A silenced minion's printed turn triggers do not trigger. An aura silences the site, so the
//! Silence is there before either turn boundary.

#[path = "common/turn_programs.rs"]
mod turn_programs;

use serde_json::{Value, json};
use sorcery_engine::session::Session;
use turn_programs::{act, checkpoint, end_turn, minion, opened, state, summon, unit};

// The end-of-turn life gain is left out: it does nothing at full life. It shares its code with
// the life loss.
const TRIGGERS: [(&str, u8); 12] = [
    ("atEndOfControllerTurnControllerLosesLife", 1),
    ("atEndOfControllerTurnDamageEachOtherUnitHere", 1),
    ("diesAtEndOfControllerTurn", 0),
    ("atStartOfControllerTurnControllerGainsLife", 1),
    ("atStartOfControllerTurnControllerGainsMana", 1),
    ("atStartOfControllerTurnControllerLosesLife", 1),
    ("atStartOfControllerTurnDamageEachOtherUnitHere", 1),
    ("atStartOfControllerTurnDrawSites", 1),
    ("atStartOfControllerTurnDrawSpells", 1),
    ("atStartOfControllerTurnMillSites", 1),
    ("atStartOfControllerTurnMillSpells", 1),
    ("atStartOfControllerTurnTeleportToRandomSiteOrVoid", 0),
];

fn aura() -> Value {
    json!({"cardType":"aura","manaCost":0,"silenceMinionsAtAffectedSites":true,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}})
}

fn start_trigger_waits(session: &Session, source: &Value) -> bool {
    session.legal_actions().unwrap().iter().any(|action| {
        action.descriptor["kind"] == "resolve-start-turn-trigger"
            && action.descriptor["sourceInstanceId"] == *source
    })
}

#[test]
fn silenced_minion_has_no_printed_turn_trigger() {
    for (fact, amount) in TRIGGERS {
        let value = if amount == 0 {
            json!(true)
        } else {
            json!(amount)
        };
        let cards = json!({"source":minion(&json!({fact:value,"voidwalk":true})), "aura":aura()});
        for silenced in [false, true] {
            let mut session = opened(&["source", "plain", "aura"], &cards);
            let source = summon(&mut session, "source");
            let plain = summon(&mut session, "plain");
            if silenced {
                act(&mut session, |d| {
                    d["kind"] == "cast-aura" && d.to_string().contains("\"C4\"")
                });
            }
            let end = end_turn(&mut session);
            let mentioned = end.events.iter().any(|event| {
                !event.event_type.starts_with("turn-")
                    && event.payload.to_string().contains(source.as_str().unwrap())
            });
            let at_end = !fact.starts_with("atStart");
            assert_eq!(mentioned, at_end && !silenced, "{fact} {silenced}");
            if at_end {
                let died = fact.starts_with("dies") && !silenced;
                assert_eq!(unit(&session, &source).is_none(), died, "{fact}");
                checkpoint(&mut session);
                continue;
            }
            act(&mut session, |d| {
                d["kind"] == "draw" && d["zone"] == "atlas"
            });
            act(&mut session, |d| {
                d["kind"] == "play-site" && d["cell"] == "C1"
            });
            end_turn(&mut session);
            assert_eq!(start_trigger_waits(&session, &source), !silenced, "{fact}");
            if silenced {
                assert_eq!(state(&session)["phase"], "draw", "{fact}");
                assert!(unit(&session, &plain).is_some());
            }
            checkpoint(&mut session);
        }
    }
}
