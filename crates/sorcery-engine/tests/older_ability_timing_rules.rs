//! Older one-field abilities: when Stealth ends, when readiness counts, and who may discard to
//! gain control. Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, event, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const ATLAS: [&str; 6] = ["land"; 6];

fn at(events: &Events, kind: &str) -> usize {
    events
        .iter()
        .position(|(event, _)| event == kind)
        .unwrap_or_else(|| panic!("{kind} in {events:?}"))
}

fn burn(session: &mut Session) -> Option<Events> {
    act(session, |d| d["kind"] == "activate-discard-random-damage").map(|(_, events)| events)
}

fn jinn() -> Value {
    minion(&json!({"stealth":true,"discardSpellToDamageRandomOtherUnitHere":3}))
}

#[test]
fn discard_damage_ends_stealth_after_the_damage_and_before_deathrites() {
    let cards = json!({"jinn":jinn(),
        "mourner":minion(&json!({"deathriteProgram":{"effects":[{"op":"draw-card"}]}}))});
    let spells = ["jinn", "mourner", "plain", "plain"];
    scenario(&cards, &ATLAS, &spells, |session| {
        play_site(session, "land", "C4")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C3")?;
        let jinn = summon(session, "jinn", "C3", None)?;
        let mourner = summon(session, "mourner", "C3", None)?;
        let events = burn(session)?;
        assert!(at(&events, "damage-dealt") < at(&events, "stealth-lost"));
        assert_eq!(state(session)["phase"], "ability-choice", "its Deathrite");
        assert_eq!(unit(session, &jinn)?["stealthed"], false);
        checkpoint(session);
        act(session, |d| d["kind"] == "choose-ability-draw")?;
        assert!(unit(session, &mourner).is_none());
        checkpoint(session);
        Some(())
    });
}

#[test]
fn discard_damage_that_hits_nobody_still_ends_stealth() {
    let cards = json!({"jinn":jinn()});
    scenario(&cards, &ATLAS, &["jinn", "plain", "plain"], |session| {
        play_site(session, "land", "C4")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C3")?;
        let jinn = summon(session, "jinn", "C3", None)?;
        let events = burn(session)?;
        assert!(event(&events, "damage-dealt").is_none());
        assert!(event(&events, "stealth-lost").is_some());
        assert_eq!(unit(session, &jinn)?["stealthed"], false);
        checkpoint(session);
        Some(())
    });
}

#[test]
fn discard_damage_that_is_all_prevented_still_ends_stealth() {
    let mut strong = jinn();
    strong["attack"] = json!(5);
    let cards = json!({"jinn":strong,
        "shell":minion(&json!({"preventsDamageFromUnitsWithPowerAtLeast":4}))});
    let spells = ["jinn", "shell", "plain", "plain"];
    scenario(&cards, &ATLAS, &spells, |session| {
        play_site(session, "land", "C4")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C3")?;
        let jinn = summon(session, "jinn", "C3", None)?;
        let shell = summon(session, "shell", "C3", None)?;
        let events = burn(session)?;
        assert_eq!(unit(session, &shell)?["damage"], 0);
        assert!(event(&events, "stealth-lost").is_some());
        assert_eq!(unit(session, &jinn)?["stealthed"], false);
        checkpoint(session);
        Some(())
    });
}

/// The damaged ally lives only through the bonus that the borrowed minion takes home.
#[test]
fn a_borrowed_minion_goes_home_at_its_discard_damage_and_takes_its_bonus_along() {
    let mut lord = minion(&json!({"discardSpellToDamageRandomOtherUnitHere":3}));
    lord["staticProgram"] = json!({"effects":[{"op":"mod-power","amount":1,"recipients":
        {"area":"source","relation":"nearby","kind":"minion","controller":"allied"}}]});
    let cards = json!({"lord":lord,
        "borrow":spell("magic", &json!({"gainControlOfTargetEnemyMinionUntilStealthLost":true}))});
    let spells = ["lord", "borrow", "plain", "plain"];
    scenario(&cards, &ATLAS, &spells, |session| {
        play_site(session, "land", "C4")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        let lord = summon(session, "lord", "C4", None)?;
        pass(session, "atlas")?;
        play_site(session, "land", "C3")?;
        act(session, |d| {
            d["cardId"] == "borrow" && d["target"]["instanceId"] == lord
        })?;
        assert_eq!(unit(session, &lord)?["controller"], "north");
        let ally = summon(session, "plain", "C4", None)?;
        let events = burn(session)?;
        // The Avatar here may be the one that is hit.
        if event(&events, "damage-dealt")?["instanceId"] != ally {
            return None;
        }
        assert!(at(&events, "damage-dealt") < at(&events, "stealth-lost"));
        assert!(at(&events, "stealth-lost") < at(&events, "minion-control-changed"));
        assert!(at(&events, "minion-control-changed") < at(&events, "minion-died"));
        assert_eq!(unit(session, &lord)?["controller"], "south");
        assert!(unit(session, &ally).is_none());
        checkpoint(session);
        Some(())
    });
}

/// A captain gives Charge only near it, and the archer walks out of its reach.
#[test]
fn a_shot_during_movement_stays_available_after_charge_is_lost() {
    let cards = json!({
        "captain":minion(&json!({"staticProgram":{"effects":[{"op":"grant-keyword",
            "keyword":"charge","recipients":{"area":"source","relation":"nearby","kind":"minion",
                "controller":"allied"}}]}})),
        "archer":minion(&json!({"ranged":true,"movementBonus":2,
            "mayRangedStrikeOnceDuringBasicMovement":true})),
    });
    let spells = ["captain", "archer", "plain", "plain"];
    scenario(&cards, &ATLAS, &spells, |session| {
        play_site(session, "land", "C4")?;
        summon(session, "captain", "C4", None)?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C3")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C2")?;
        summon(session, "plain", "C1", None)?;
        pass(session, "atlas")?;
        let archer = summon(session, "archer", "C4", None)?;
        act(session, |d| {
            d["kind"] == "move-and-attack"
                && d["unitInstanceId"] == archer
                && d["path"].as_array().map(Vec::len) == Some(3)
                && d["path"][2]["cell"] == "C2"
        })?;
        let shot = |session: &Session| {
            session
                .legal_actions()
                .unwrap()
                .iter()
                .any(|action| action.descriptor["kind"] == "shoot-projectile")
        };
        // Walk until the archer is two squares from the captain.
        while unit(session, &archer)?["location"] != "C2" {
            assert!(shot(session));
            act(session, |d| d["kind"] == "continue-basic-movement")?;
        }
        assert!(shot(session), "it was ready when it set out");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn discarding_for_a_borrowed_minion_makes_control_last() {
    let cards = json!({
        "mercenary":minion(&json!({"nearbyAvatarsMayDiscardCardToGainControlOfThis":true})),
        "borrow":spell("magic", &json!({"gainControlOfTargetEnemyMinionThisTurn":true})),
    });
    let spells = ["mercenary", "borrow", "plain", "plain"];
    let discard = |session: &mut Session, id: &Value| {
        act(session, |d| {
            d["kind"] == "activate-discard-to-gain-control" && d["minionInstanceId"] == *id
        })
    };
    scenario(&cards, &ATLAS, &spells, |session| {
        play_site(session, "land", "C4")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        let mercenary = summon(session, "mercenary", "C4", None)?;
        pass(session, "atlas")?;
        act(session, |d| {
            d["cardId"] == "borrow" && d["target"]["instanceId"] == mercenary
        })?;
        assert_eq!(unit(session, &mercenary)?["controller"], "north");
        let (_, events) = discard(session, &mercenary)?;
        assert!(event(&events, "card-discarded").is_some());
        assert!(event(&events, "minion-control-changed").is_none());
        checkpoint(session);
        pass(session, "atlas")?;
        assert_eq!(unit(session, &mercenary)?["controller"], "north");
        checkpoint(session);
        Some(())
    });
}
