//! The continuous `flood` effect: a minion that floods the site it is on or under.
//! Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, manifest, minion, pass, play_site, spell, state, summon, unit, with,
};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

/// The shared manifest always defines `plain`, so every deck holds one.
fn scenario(cards: &Value, spells: &[&str], play: impl Fn(&mut Session) -> Option<()>) {
    common::scenario(cards, &LAND, &[spells, &["plain"]].concat(), play);
}

fn flooding(extra: &Value) -> Value {
    minion(&with(
        json!({"staticProgram":{"effects":[{"op":"flood","site":"source"}]}}),
        extra,
    ))
}

fn swimmer(extra: &Value) -> Value {
    minion(&with(json!({"submerge":true}), extra))
}

/// Whether the swimmer in hand may be summoned under `cell`; nothing without one in hand.
fn wet(session: &Session, cell: &str) -> Option<bool> {
    let regions: Vec<_> = session
        .legal_actions()
        .unwrap()
        .iter()
        .map(|action| action.descriptor.clone())
        .filter(|d| d["kind"] == "summon-minion" && d["cardId"] == "swimmer" && d["cell"] == cell)
        .map(|d| d["region"].clone())
        .collect();
    (!regions.is_empty()).then(|| regions.contains(&json!("underwater")))
}

fn region(session: &Session, id: &Value) -> Option<String> {
    Some(unit(session, id)?["region"].as_str()?.to_owned())
}

/// Moves `id` along exactly `path`, which starts where it stands.
fn walk(session: &mut Session, id: &Value, path: &[(&str, &str)]) -> Option<()> {
    let path: Vec<_> = path
        .iter()
        .map(|(cell, region)| json!({"cell":cell,"region":region}))
        .collect();
    act(session, |d| {
        d["kind"] == "move-and-attack" && d["unitInstanceId"] == *id && d["path"] == json!(path)
    })
    .map(|_| ())
}

fn bolt(session: &mut Session, id: &Value) -> Option<()> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["target"]["instanceId"] == *id
    })
    .map(|_| ())
}

fn cover(session: &mut Session, card: &str) -> Option<()> {
    act(session, |d| {
        d["kind"] == "cast-aura"
            && d["cardId"] == card
            && ["C3", "C4"]
                .iter()
                .all(|cell| d["cells"].as_array().unwrap().contains(&json!(cell)))
    })
    .map(|_| ())
}

#[test]
fn her_arrival_floods_the_site_and_settles_what_is_below() {
    let cards = json!({"naiad":flooding(&json!({})),
        "both":swimmer(&json!({"burrowing":true})), "digger":minion(&json!({"burrowing":true}))});
    scenario(&cards, &["naiad", "both", "digger"], |session| {
        play_site(session, "land", "C4")?;
        let both = summon(session, "both", "C4", Some("underground"))?;
        let digger = summon(session, "digger", "C4", Some("underground"))?;
        let naiad = summon(session, "naiad", "C4", None)?;
        assert_eq!(region(session, &naiad)?, "surface");
        assert_eq!(region(session, &both)?, "underwater");
        assert!(unit(session, &digger).is_none());
        checkpoint(session);
        Some(())
    });
}

#[test]
fn her_flood_follows_her_and_she_can_live_under_it() {
    let cards = json!({"naiad":flooding(&json!({"submerge":true,"movementBonus":2})),
        "swimmer":swimmer(&json!({})), "both":swimmer(&json!({"burrowing":true}))});
    scenario(&cards, &["naiad", "swimmer", "both"], |session| {
        play_site(session, "land", "C4")?;
        let naiad = summon(session, "naiad", "C4", None)?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C3")?;
        assert!(wet(session, "C4")? && !wet(session, "C3")?);
        let swimmer = summon(session, "swimmer", "C4", Some("underwater"))?;
        let both = summon(session, "both", "C4", Some("underwater"))?;
        // The next site is not under water until she is there.
        for path in [
            [
                ("C4", "surface"),
                ("C4", "underwater"),
                ("C3", "underwater"),
            ],
            [("C4", "surface"), ("C3", "underwater"), ("C3", "surface")],
        ] {
            assert!(walk(session, &naiad, &path).is_none());
        }
        walk(
            session,
            &naiad,
            &[("C4", "surface"), ("C3", "surface"), ("C3", "underwater")],
        )?;
        assert_eq!(region(session, &naiad)?, "underwater");
        assert!(unit(session, &swimmer).is_none(), "C4 dried");
        assert_eq!(region(session, &both)?, "underground");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn it_ends_when_she_dies_and_those_left_below_die_too() {
    let cards = json!({"naiad":flooding(&json!({})),
        "swimmer":swimmer(&json!({"deathriteProgram":{"effects":[{"op":"draw-card"}]}})),
        "bolt":spell("magic", &json!({"damageTargetUnit":9}))});
    scenario(&cards, &["naiad", "swimmer", "bolt"], |session| {
        play_site(session, "land", "C4")?;
        let naiad = summon(session, "naiad", "C4", None)?;
        let swimmer = summon(session, "swimmer", "C4", Some("underwater"))?;
        bolt(session, &naiad)?;
        assert!(unit(session, &naiad).is_none());
        assert_eq!(state(session)["phase"], "ability-choice", "its Deathrite");
        checkpoint(session);
        act(session, |d| {
            d["kind"] == "choose-ability-draw" && d["zone"] == "atlas"
        })?;
        assert!(unit(session, &swimmer).is_none());
        checkpoint(session);
        Some(())
    });
}

#[test]
fn silence_dries_the_site() {
    let cards = json!({"naiad":flooding(&json!({})), "both":swimmer(&json!({"burrowing":true})),
        "quiet":spell("aura", &json!({"silenceMinionsAtAffectedSites":true}))});
    scenario(&cards, &["naiad", "both", "quiet"], |session| {
        play_site(session, "land", "C4")?;
        let naiad = summon(session, "naiad", "C4", None)?;
        let both = summon(session, "both", "C4", Some("underwater"))?;
        cover(session, "quiet")?;
        assert_eq!(region(session, &naiad)?, "surface");
        // Silenced as well, it can no longer stay under the dry site.
        assert!(unit(session, &both).is_none());
        checkpoint(session);
        Some(())
    });
}

#[test]
fn her_age_is_when_she_entered_even_after_moving() {
    let cards = json!({"naiad":flooding(&json!({})), "swimmer":swimmer(&json!({})),
        "drought":spell("aura", &json!({"affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold":true}))});
    for drought_first in [true, false] {
        scenario(&cards, &["naiad", "swimmer", "drought"], |session| {
            play_site(session, "land", "C4")?;
            if drought_first {
                cover(session, "drought")?;
            }
            let naiad = summon(session, "naiad", "C4", None)?;
            assert!(wet(session, "C4")?);
            if !drought_first {
                cover(session, "drought")?;
                assert!(!wet(session, "C4")?);
            }
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            walk(session, &naiad, &[("C4", "surface"), ("C3", "surface")])?;
            act(session, |d| d["kind"] == "decline-attack")?;
            assert_eq!(wet(session, "C3")?, drought_first);
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn rubble_is_flooded_and_a_protected_site_is_not() {
    let cards = json!({"naiad":flooding(&json!({})), "swimmer":swimmer(&json!({})),
        "wreck":spell("magic", &json!({"destroyTargetSite":true}))});
    scenario(&cards, &["naiad", "swimmer", "wreck"], |session| {
        play_site(session, "land", "C4")?;
        summon(session, "naiad", "C4", None)?;
        let swimmer = summon(session, "swimmer", "C4", Some("underwater"))?;
        act(session, |d| {
            d["kind"] == "cast-magic" && d.to_string().contains("\"C4\"")
        })?;
        assert_eq!(region(session, &swimmer)?, "underwater");
        checkpoint(session);
        Some(())
    });
    let cards = json!({"naiad":flooding(&json!({})), "swimmer":swimmer(&json!({})),
        "land":{"cardType":"site","elements":["earth"],"cannotBeMovedDestroyedOrModified":true}});
    scenario(&cards, &["naiad", "swimmer"], |session| {
        play_site(session, "land", "C4")?;
        summon(session, "naiad", "C4", None)?;
        assert!(!wet(session, "C4")?);
        checkpoint(session);
        Some(())
    });
}

#[test]
fn only_the_exact_shape_loads() {
    let load = |card: Value| {
        Game::from_manifest_json(&manifest(
            1,
            &json!({"naiad":card}),
            &LAND,
            &["naiad", "naiad", "plain"],
        ))
        .map(|_| ())
        .map_err(|error| error.to_string())
    };
    load(flooding(&json!({"submerge":true}))).unwrap();
    let flood = json!({"op":"flood","site":"source"});
    for program in [
        json!({"effects":[{"op":"flood"}]}),
        json!({"effects":[{"op":"flood","site":"chosen"}]}),
        json!({"effects":[{"op":"flood","site":{"source":null}}]}),
        json!({"effects":[{"op":"flood","site":"source","recipients":"self"}]}),
        json!({"effects":[flood, flood]}),
        json!({"effects":[flood], "condition":"source-has-ward"}),
    ] {
        let error = load(minion(&json!({"staticProgram":program}))).unwrap_err();
        assert!(error.contains("staticProgram"), "{error}");
    }
    for extra in [
        json!({"occupiesSquareArea":2}),
        json!({"burrowing":true}),
        json!({"waterbound":true}),
        json!({"landbound":true}),
        json!({"disabledUnlessAdjacentAlliedSpellcaster":true}),
    ] {
        let error = load(flooding(&extra)).unwrap_err();
        assert!(error.contains("a flood needs a source"), "{error}");
    }
}
