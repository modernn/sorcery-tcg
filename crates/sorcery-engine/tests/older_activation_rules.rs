//! Activated abilities that older facts describe follow the same rules as authored ones: Charge
//! pays a tap cost at once, and Silence removes the printed ability. Fixtures are synthetic.

#[path = "common/turn_programs.rs"]
mod common;

use common::{act, end_turn, minion, opened, summon};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const TAPPED: [(&str, &str); 3] = [
    ("tapForMana", "activate-mana"),
    (
        "tapToDamageEachUnitAtAdjacentLocation",
        "activate-area-damage",
    ),
    ("tapToShootProjectileDamage", "shoot-damage-projectile"),
];

fn offered(session: &Session, kind: &str) -> bool {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .any(|action| action.descriptor["kind"] == kind)
}

fn source(fact: &str, charge: bool) -> Value {
    let mut card = minion(&json!({}));
    card[fact] = json!(2);
    if charge {
        card["charge"] = json!(true);
    }
    card
}

#[test]
fn only_charge_lets_a_new_minion_tap_for_its_ability() {
    for (fact, kind) in TAPPED {
        for charge in [true, false] {
            let cards = json!({"source":source(fact, charge)});
            let mut session = opened(&["source", "plain", "plain"], &cards);
            summon(&mut session, "source");
            assert_eq!(offered(&session, kind), charge, "{kind}");
            end_turn(&mut session);
            act(&mut session, |d| d["zone"] == "spellbook");
            act(&mut session, |d| d["kind"] == "play-site");
            end_turn(&mut session);
            act(&mut session, |d| d["zone"] == "atlas");
            assert!(offered(&session, kind), "{kind}");
        }
    }
}

#[test]
fn a_silenced_minion_has_no_printed_ability_to_use() {
    // The Silence here also taps, so ask about an ability that needs no tap.
    let mut card = minion(&json!({}));
    card["discardSpellToDamageRandomOtherUnitHere"] = json!(1);
    let magic = json!({"cardType":"magic","manaCost":0,
        "silenceAndTapNearbyMinionThenMayDrawSpell":true,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}});
    let cards = json!({"source":card,"silence":magic});
    let mut session = opened(&["source", "silence", "plain"], &cards);
    let id = summon(&mut session, "source");
    assert!(offered(&session, "activate-discard-random-damage"));
    act(&mut session, |d| {
        d["cardId"] == "silence" && d["target"]["instanceId"] == id
    });
    if !offered(&session, "end-turn") {
        act(&mut session, |d| d["accept"] == false);
    }
    assert!(!offered(&session, "activate-discard-random-damage"));
}
