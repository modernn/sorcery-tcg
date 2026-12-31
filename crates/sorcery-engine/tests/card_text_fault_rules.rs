//! Faults found by comparing verified cards with the engine, shown with synthetic cards.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, event, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

fn unmake() -> Value {
    spell(
        "magic",
        &json!({"destroyArtifactsAndAurasAtLocationWithinTwoSteps":true}),
    )
}

fn cast_unmake(session: &mut Session, cell: &str, region: &str) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "cast-magic"
            && d["cardId"] == "unmake"
            && d["targetLocation"] == json!({"cell":cell,"region":region})
    })
    .map(|(_, events)| events)
}

/// Plays the first site of each player, back to north's turn.
fn open(session: &mut Session, draw: &str) -> Option<()> {
    play_site(session, "land", "C4")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C1")?;
    pass(session, draw).map(|_| ())
}

fn cast_aura(session: &mut Session, card: &str) -> Option<()> {
    act(session, |d| {
        d["kind"] == "cast-aura"
            && d["cardId"] == card
            && d["cells"].as_array().unwrap().contains(&json!("C4"))
    })
    .map(|_| ())
}

#[test]
fn a_spell_cast_below_a_site_leaves_the_aura_above_it() {
    let cards = json!({"unmake":unmake(),
        "mole":minion(&json!({"burrowing":true,"spellcaster":true})),
        "dry":spell("aura", &json!({
            "affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold":true}))});
    scenario(
        &cards,
        &["land"; 6],
        &["unmake", "unmake", "mole", "dry", "plain"],
        |session| {
            open(session, "spellbook")?;
            summon(session, "mole", "C4", Some("underground"))?;
            cast_aura(session, "dry")?;
            let events = cast_unmake(session, "C4", "underground")?;
            assert!(event(&events, "aura-destroyed").is_none());
            assert_eq!(
                state(session)["realm"]["auras"].as_array().unwrap().len(),
                1
            );
            let events = cast_unmake(session, "C4", "surface")?;
            assert!(event(&events, "aura-destroyed").is_some());
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn artifacts_destroyed_together_let_their_bearers_die_together() {
    let cards = json!({"unmake":unmake(),
        "rain":spell("magic", &json!({"damageEachAbovegroundMinion":1})),
        "relic":spell("artifact", &json!({"grantsBearerPower":2})),
        "martyr":minion(&json!({"defense":1,"deathriteProgram":{
            "effects":[{"op":"lose-life","who":"opponent","amount":1}]}}))});
    scenario(
        &cards,
        &["land"; 6],
        &[
            "unmake", "rain", "relic", "relic", "martyr", "martyr", "plain",
        ],
        |session| {
            open(session, "spellbook")?;
            for _ in 0..2 {
                pass(session, "spellbook")?;
                pass(session, "spellbook")?;
            }
            for _ in 0..2 {
                let martyr = summon(session, "martyr", "C4", None)?;
                act(session, |d| {
                    d["kind"] == "cast-artifact" && d["bearer"]["instanceId"] == martyr
                })?;
            }
            act(session, |d| {
                d["kind"] == "cast-magic" && d["cardId"] == "rain"
            })?;
            assert_eq!(
                state(session)["realm"]["units"].as_array().unwrap().len(),
                2
            );
            let events = cast_unmake(session, "C4", "surface")?;
            let destroyed = events
                .iter()
                .filter(|(kind, _)| kind == "artifact-destroyed");
            assert_eq!(destroyed.count(), 2);
            assert_eq!(state(session)["phase"], "trigger-order");
            checkpoint(session);
            act(session, |d| d["kind"] == "order-triggers")?;
            assert_eq!(state(session)["players"]["south"]["avatar"]["life"], 18);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_boulder_runs_over_a_large_unit_once() {
    let cards = json!({
        "whale":minion(&json!({"attack":9,"defense":9,"occupiesSquareArea":2})),
        "boulder":spell("artifact", &json!({
            "tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath":4}))});
    scenario(
        &cards,
        &["land"; 8],
        &["whale", "boulder", "plain"],
        |session| {
            open(session, "atlas")?;
            for (cell, theirs) in [("C3", "B1"), ("B3", "D1"), ("B4", "A1")] {
                play_site(session, "land", cell)?;
                pass(session, "atlas")?;
                play_site(session, "land", theirs)?;
                pass(session, "atlas")?;
            }
            let whale = act(session, |d| {
                d["kind"] == "summon-minion" && d["cardId"] == "whale"
            })?
            .0["cardInstanceId"]
                .clone();
            act(session, |d| {
                d["kind"] == "cast-artifact"
                    && d["cardId"] == "boulder"
                    && d["cell"] == "C4"
                    && d["bearer"].is_null()
            })?;
            act(session, |d| {
                d["kind"] == "activate-artifact-roll-damage"
                    && d["path"].as_array().unwrap().last().unwrap()["cell"] == "C3"
                    && d["pusher"]["kind"] == "avatar"
            })?;
            assert_eq!(unit(session, &whale)?["damage"], 4);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_site_that_lost_its_abilities_keeps_its_rarity() {
    let cards = json!({
        "palace":{"cardType":"site","elements":["earth"],"uniqueOrLegendary":true},
        "blaze":spell("aura", &json!({
            "atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf":true})),
        "fate":spell("aura", &json!({
            "affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities":true}))});
    scenario(
        &cards,
        &["palace", "palace", "land", "land", "land", "land"],
        &["blaze", "fate", "plain"],
        |session| {
            play_site(session, "palace", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            let targets = |session: &Session| -> Vec<Value> {
                session
                    .legal_actions()
                    .unwrap()
                    .into_iter()
                    .filter(|action| action.descriptor["cardId"] == "blaze")
                    .map(|action| action.descriptor["cells"].clone())
                    .collect()
            };
            if targets(session).is_empty() {
                return None;
            }
            assert_eq!(targets(session), [json!(["C1"])]);
            cast_aura(session, "fate")?;
            assert_eq!(targets(session), [json!(["C1"])]);
            Some(())
        },
    );
}

#[test]
fn a_minion_may_move_up_onto_a_site_it_is_too_strong_to_enter() {
    let cards = json!({
        "diver":minion(&json!({"submerge":true,"attack":2,"defense":2})),
        "relic":spell("artifact", &json!({"grantsBearerPower":2})),
        "bar":{"cardType":"site","elements":["water"],
            "preventsUnitsWithPowerAtLeastFromEntering":3}});
    scenario(
        &cards,
        &["bar", "bar", "bar", "bar", "land"],
        &["diver", "relic", "plain"],
        |session| {
            play_site(session, "bar", "C4")?;
            let diver = summon(session, "diver", "C4", Some("underwater"))?;
            act(session, |d| {
                d["kind"] == "cast-artifact" && d["bearer"]["instanceId"] == diver
            })?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1").or_else(|| play_site(session, "bar", "C1"))?;
            pass(session, "atlas")?;
            act(session, |d| {
                d["kind"] == "move-and-attack"
                    && d["unitInstanceId"] == diver
                    && d["to"] == json!({"cell":"C4","region":"surface"})
            })
            .expect("it is already at that site");
            assert_eq!(unit(session, &diver)?["region"], "surface");
            checkpoint(session);
            Some(())
        },
    );
}

/// The Aura's loss also ends a control, which used to settle the bearers' deaths on their own.
#[test]
fn artifacts_and_a_flood_destroyed_together_make_one_group_of_deaths() {
    let cards = json!({"unmake":unmake(),
        "rain":spell("magic", &json!({"damageEachAbovegroundMinion":1})),
        "steal":spell("magic", &json!({"gainControlOfTargetEnemyMinionUntilStealthLost":true})),
        "flood":spell("aura", &json!({"affectedSitesAreFlooded":true})),
        "relic":spell("artifact", &json!({"grantsBearerPower":2})),
        "fish":minion(&json!({"submerge":true})),
        "bound":minion(&json!({"waterbound":true})),
        "martyr":minion(&json!({"defense":1,"deathriteProgram":{
            "effects":[{"op":"lose-life","who":"opponent","amount":1}]}}))});
    let spells = [
        "unmake", "rain", "steal", "flood", "relic", "relic", "fish", "bound", "martyr", "martyr",
        "plain",
    ];
    scenario(&cards, &["land"; 6], &spells, |session| {
        open(session, "spellbook")?;
        cast_aura(session, "flood");
        // Nearly the whole Spellbook is drawn, so the hands hold every card the board needs.
        for _ in 0..6 {
            pass(session, "spellbook")?;
            pass(session, "spellbook")?;
        }
        if state(session)["realm"]["auras"].is_null() {
            cast_aura(session, "flood")?;
        }
        pass(session, "spellbook")?;
        let bound = summon(session, "bound", "C4", None)?;
        pass(session, "atlas")?;
        act(session, |d| {
            d["cardId"] == "steal" && d["target"]["instanceId"] == bound
        })?;
        assert_eq!(unit(session, &bound)?["controller"], "north");
        let fish = summon(session, "fish", "C4", Some("underwater"))?;
        for _ in 0..2 {
            let martyr = summon(session, "martyr", "C4", None)?;
            act(session, |d| {
                d["kind"] == "cast-artifact" && d["bearer"]["instanceId"] == martyr
            })?;
        }
        act(session, |d| {
            d["kind"] == "cast-magic" && d["cardId"] == "rain"
        })?;
        cast_unmake(session, "C4", "surface")?;
        assert_eq!(state(session)["phase"], "trigger-order");
        assert_eq!(unit(session, &bound)?["controller"], "south");
        assert_eq!(unit(session, &fish)?["deathMarked"], true);
        checkpoint(session);
        act(session, |d| d["kind"] == "order-triggers")?;
        assert!(unit(session, &fish).is_none());
        assert_eq!(state(session)["players"]["south"]["avatar"]["life"], 18);
        checkpoint(session);
        Some(())
    });
}
