//! A unit that casts keeps Stealth until its whole spell has resolved, and everything the spell
//! set off with it. Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, minion, pass, play_site, scenario, spell, state, summon, unit, with,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

/// A hidden Spellcaster beside whatever the test casts with it.
fn cards(extra: &Value) -> Value {
    with(
        json!({"mage":minion(&json!({"spellcaster":true,"stealth":true}))}),
        extra,
    )
}

fn at(events: &Events, kind: &str) -> usize {
    events
        .iter()
        .position(|(event, _)| event == kind)
        .unwrap_or_else(|| panic!("no {kind} in {events:?}"))
}

fn cast(session: &mut Session, card: &str, mage: &Value) -> Option<(Value, Events)> {
    act(session, |d| {
        d["cardId"] == card && d["casterInstanceId"] == *mage
    })
}

fn stealthed(session: &Session, id: &Value) -> bool {
    unit(session, id).unwrap()["stealthed"] == true
}

fn owed(session: &Session) -> bool {
    state(session).get("unresolvedCasters").is_some()
}

#[test]
fn every_kind_of_spell_ends_it_after_it_has_entered_or_resolved() {
    let draw = json!({"effects":[{"op":"draw","zone":"atlas","count":1}]});
    for (card, last) in [
        (
            spell("magic", &json!({"effectProgram":draw})),
            "magic-resolved",
        ),
        (spell("magic", &json!({"drawSpells":1})), "magic-resolved"),
        (
            spell("artifact", &json!({"bearerPowerBonus":1})),
            "artifact-conjured",
        ),
        (
            spell(
                "aura",
                &json!({"silenceAffectedSitesAndArtifactsThere":true}),
            ),
            "aura-conjured",
        ),
        (minion(&json!({"genesisProgram":draw})), "site-drawn"),
    ] {
        scenario(
            &cards(&json!({"card":card})),
            &LAND,
            &["mage", "card", "plain", "plain", "plain", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                let mage = summon(session, "mage", "C4", None)?;
                let (_, events) = cast(session, "card", &mage)?;
                assert!(
                    at(&events, last) < at(&events, "stealth-lost"),
                    "{events:?}"
                );
                assert!(!stealthed(session, &mage));
                assert!(!owed(session));
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn it_is_hidden_during_every_choice_and_a_stopped_spell_ends_it_too() {
    // The spell asks for a unit; a Ward stops the declared-target one instead.
    let ask = spell(
        "magic",
        &json!({"effectProgram":{"effects":[
        {"op":"choose-unit","relation":"anywhere","kind":"avatar"},
        {"op":"damage","amount":1,"recipients":"chosen"}]}}),
    );
    let zap = spell("magic", &json!({"damageTargetUnit":1}));
    let cards = cards(&json!({"ask":ask,"zap":zap,"guarded":minion(&json!({"ward":true}))}));
    let deck = ["mage", "ask", "zap", "guarded", "plain"];
    scenario(&cards, &LAND, &deck, |session| {
        play_site(session, "land", "C4")?;
        let mage = summon(session, "mage", "C4", None)?;
        cast(session, "ask", &mage)?;
        assert_eq!(state(session)["phase"], "ability-choice");
        assert!(stealthed(session, &mage) && owed(session));
        checkpoint(session);
        let (_, events) = act(session, |_| true)?;
        assert!(at(&events, "magic-resolved") < at(&events, "stealth-lost"));
        assert!(!owed(session));
        Some(())
    });
    scenario(&cards, &LAND, &deck, |session| {
        play_site(session, "land", "C4")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        let guarded = summon(session, "guarded", "C1", None)?;
        pass(session, "atlas")?;
        let mage = summon(session, "mage", "C4", None)?;
        let (_, events) = act(session, |d| {
            d["cardId"] == "zap"
                && d["casterInstanceId"] == mage
                && d["target"]["instanceId"] == guarded
        })?;
        assert!(at(&events, "ward-broken") < at(&events, "stealth-lost"));
        Some(())
    });
}

#[test]
fn a_deathrite_the_spell_causes_resolves_before_the_caster_is_revealed() {
    // The Deathrite only chooses, so a hidden minion can still be picked. None targets yet.
    let martyr = minion(&json!({"defense":1,"deathriteProgram":{"effects":[
        {"op":"choose-unit","relation":"nearby","kind":"minion"},
        {"op":"damage","amount":1,"recipients":"chosen"}]}}));
    let zap = spell("magic", &json!({"damageTargetUnit":1}));
    let cards = cards(&json!({"martyr":martyr,"zap":zap}));
    let deck = ["mage", "martyr", "zap", "plain"];
    scenario(&cards, &LAND, &deck, |session| {
        play_site(session, "land", "C4")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        let martyr = summon(session, "martyr", "C4", None)?;
        pass(session, "atlas")?;
        let mage = summon(session, "mage", "C4", None)?;
        summon(session, "plain", "C4", None)?;
        act(session, |d| {
            d["cardId"] == "zap"
                && d["casterInstanceId"] == mage
                && d["target"]["instanceId"] == martyr
        })?;
        assert_eq!(state(session)["phase"], "ability-choice");
        assert!(stealthed(session, &mage) && owed(session));
        checkpoint(session);
        let (_, events) = act(session, |d| d["target"]["instanceId"] == mage)?;
        assert!(at(&events, "damage-dealt") < at(&events, "stealth-lost"));
        assert!(at(&events, "magic-resolved") < at(&events, "stealth-lost"));
        assert!(!stealthed(session, &mage) && !owed(session));
        Some(())
    });
}

#[test]
fn a_caster_that_left_owes_nothing_and_one_hidden_by_its_own_spell_does() {
    let kill = spell("magic", &json!({"killTargetMinion":true}));
    let hide = spell("magic", &json!({"grantStealthToTargetMinion":true}));
    let extra = json!({"kill":kill,"hide":hide,
        "mage":minion(&json!({"spellcaster":true}))});
    let deck = ["mage", "kill", "hide", "plain"];
    for (card, survives) in [("kill", false), ("hide", true)] {
        scenario(&cards(&extra), &LAND, &deck, |session| {
            play_site(session, "land", "C4")?;
            let mage = summon(session, "mage", "C4", None)?;
            let (_, events) = act(session, |d| {
                d["cardId"] == card
                    && d["casterInstanceId"] == mage
                    && d["target"]["instanceId"] == mage
            })?;
            assert_eq!(unit(session, &mage).is_some(), survives);
            // Provisional: the rules don't say whether the new Stealth goes.
            assert_eq!(
                events.iter().any(|(kind, _)| kind == "stealth-lost"),
                survives
            );
            assert!(!owed(session));
            checkpoint(session);
            Some(())
        });
    }
}
