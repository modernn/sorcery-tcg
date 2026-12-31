//! What Silence takes from terrain-bound minions, Silence over Rubble, and water sites whose
//! affinity a minion switches off. Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, manifest, minion, pass, play_site, spell, state, summon, unit, with,
};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

fn scenario(
    cards: &Value,
    atlas: &[&str],
    spells: &[&str],
    play: impl Fn(&mut Session) -> Option<()>,
) {
    let cards = with(
        json!({"lake":{"cardType":"site","elements":["water"]},
            "swimmer":minion(&json!({"submerge":true})),
            "both":minion(&json!({"submerge":true,"burrowing":true})),
            "quiet":aura("silenceMinionsAtAffectedSites"),
            "wreck":spell("magic", &json!({"destroyTargetSite":true}))}),
        cards,
    );
    // The manifest may only define cards the decks hold.
    let mut cards = cards;
    cards
        .as_object_mut()
        .unwrap()
        .retain(|id, _| atlas.contains(&id.as_str()) || spells.contains(&id.as_str()));
    let land = if atlas.contains(&"land") {
        &[][..]
    } else {
        &["land"][..]
    };
    common::scenario(
        &cards,
        &[atlas, land].concat(),
        &[spells, &["plain"]].concat(),
        play,
    );
}

fn aura(effect: &str) -> Value {
    let mut card = spell("aura", &json!({}));
    card[effect] = json!(true);
    card
}

/// Switches off the affinity of the site it is at.
fn rats(extra: &Value) -> Value {
    minion(&with(json!({"siteProvidesNoThreshold":true}), extra))
}

/// Whether `card` in hand may be summoned under water at `cell`; nothing without one in hand.
fn wet(session: &Session, card: &str, cell: &str) -> Option<bool> {
    let regions: Vec<_> = session
        .legal_actions()
        .unwrap()
        .iter()
        .map(|action| action.descriptor.clone())
        .filter(|d| d["kind"] == "summon-minion" && d["cardId"] == card && d["cell"] == cell)
        .map(|d| d["region"].clone())
        .collect();
    (!regions.is_empty()).then(|| regions.contains(&json!("underwater")))
}

fn moves(session: &Session, id: &Value) -> bool {
    session.legal_actions().unwrap().iter().any(|action| {
        action.descriptor["kind"] == "move-and-attack" && action.descriptor["unitInstanceId"] == *id
    })
}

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

fn wreck(session: &mut Session, cell: &str) -> Option<()> {
    act(session, |d| {
        d["kind"] == "cast-magic"
            && d["cardId"] == "wreck"
            && d.to_string().contains(&format!("\"{cell}\""))
    })
    .map(|_| ())
}

#[test]
fn silence_frees_a_minion_from_the_terrain_it_is_bound_to() {
    for (site, bond) in [("land", "waterbound"), ("lake", "landbound")] {
        let cards = json!({"bound":minion(&json!({bond:true,"charge":true}))});
        scenario(&cards, &[site; 6], &["bound", "quiet"], |session| {
            play_site(session, site, "C4")?;
            let bound = summon(session, "bound", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, site, "C1")?;
            pass(session, "atlas")?;
            assert!(!moves(session, &bound), "{bond}");
            cover(session, "quiet")?;
            assert!(moves(session, &bound), "{bond}");
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn silence_does_not_free_a_minion_disabled_by_something_else() {
    let cards =
        json!({"bound":minion(&json!({"landbound":true,"genesisDisableSelfUntilDamaged":true}))});
    scenario(&cards, &["land"; 6], &["bound", "quiet"], |session| {
        play_site(session, "land", "C4")?;
        let bound = summon(session, "bound", "C4", None)?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        cover(session, "quiet")?;
        assert!(!moves(session, &bound));
        Some(())
    });
}

#[test]
fn a_silenced_area_covers_rubble() {
    // On Rubble the flooding minion shows whether it still has its ability.
    let cards = json!({"naiad":minion(&json!({
        "staticProgram":{"effects":[{"op":"flood","site":"source"}]}}))});
    for silenced in [false, true] {
        scenario(
            &cards,
            &["land"; 6],
            &["naiad", "swimmer", "wreck", "quiet"],
            |session| {
                play_site(session, "land", "C4")?;
                let naiad = summon(session, "naiad", "C4", None)?;
                let swimmer = summon(session, "swimmer", "C4", Some("underwater"))?;
                wreck(session, "C4")?;
                assert_eq!(unit(session, &swimmer)?["region"], "underwater");
                pass(session, "spellbook")?;
                act(session, |d| d["kind"] == "play-site" && d["cell"] == "C1")?;
                pass(session, "spellbook")?;
                if silenced {
                    cover(session, "quiet")?;
                }
                assert_eq!(unit(session, &naiad)?["region"], "surface");
                assert_eq!(unit(session, &swimmer).is_none(), silenced);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_silenced_area_covers_artifacts_on_rubble() {
    let cards = json!({"relic":spell("artifact", &json!({"bearerPowerBonus":2})),
        "hush":aura("silenceAffectedSitesAndArtifactsThere")});
    scenario(
        &cards,
        &["land"; 6],
        &["plain", "relic", "wreck", "hush"],
        |session| {
            play_site(session, "land", "C4")?;
            let bearer = summon(session, "plain", "C4", None)?;
            act(session, |d| {
                d["kind"] == "cast-artifact" && d.to_string().contains(bearer.as_str().unwrap())
            })?;
            let attack = |session: &Session| {
                let view = session
                    .public_view(sorcery_engine::contract::Seat::North)
                    .unwrap();
                view["realm"]["units"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|unit| unit["instanceId"] == bearer)
                    .unwrap()["attack"]
                    .clone()
            };
            wreck(session, "C4")?;
            assert_eq!(attack(session), 3);
            pass(session, "spellbook")?;
            act(session, |d| d["kind"] == "play-site" && d["cell"] == "C1")?;
            pass(session, "spellbook")?;
            cover(session, "hush")?;
            assert_eq!(attack(session), 1);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_site_without_its_affinity_is_not_a_water_site() {
    let cards =
        json!({"rats":rats(&json!({})), "bolt":spell("magic", &json!({"damageTargetUnit":9}))});
    scenario(
        &cards,
        &["lake"; 6],
        &["rats", "both", "swimmer", "bolt"],
        |session| {
            play_site(session, "lake", "C4")?;
            let both = summon(session, "both", "C4", Some("underwater"))?;
            assert!(wet(session, "swimmer", "C4")?);
            let rats = summon(session, "rats", "C4", None)?;
            assert_eq!(unit(session, &both)?["region"], "underground");
            assert!(!wet(session, "swimmer", "C4")?);
            checkpoint(session);
            pass(session, "spellbook")?;
            act(session, |d| d["kind"] == "play-site" && d["cell"] == "C1")?;
            pass(session, "spellbook")?;
            act(session, |d| {
                d["kind"] == "cast-magic" && d["target"]["instanceId"] == rats
            })?;
            assert_eq!(unit(session, &both)?["region"], "underwater");
            assert!(wet(session, "swimmer", "C4")?);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn what_cannot_burrow_dies_when_the_affinity_is_switched_off() {
    let cards = json!({"rats":rats(&json!({}))});
    scenario(&cards, &["lake"; 6], &["rats", "swimmer"], |session| {
        play_site(session, "lake", "C4")?;
        let swimmer = summon(session, "swimmer", "C4", Some("underwater"))?;
        summon(session, "rats", "C4", None)?;
        assert!(unit(session, &swimmer).is_none());
        assert_eq!(
            state(session)["realm"]["units"].as_array().unwrap().len(),
            1
        );
        checkpoint(session);
        Some(())
    });
}

#[test]
fn silence_gives_the_site_its_affinity_back() {
    let cards = json!({"rats":rats(&json!({}))});
    scenario(
        &cards,
        &["lake"; 6],
        &["rats", "swimmer", "quiet"],
        |session| {
            play_site(session, "lake", "C4")?;
            summon(session, "rats", "C4", None)?;
            assert!(!wet(session, "swimmer", "C4")?);
            cover(session, "quiet")?;
            assert!(wet(session, "swimmer", "C4")?);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn it_takes_the_dry_site_along_as_it_walks() {
    let cards = json!({"rats":rats(&json!({"burrowing":true,"movementBonus":2}))});
    scenario(&cards, &["lake"; 6], &["rats", "swimmer"], |session| {
        play_site(session, "lake", "C4")?;
        let rats = summon(session, "rats", "C4", None)?;
        pass(session, "atlas")?;
        play_site(session, "lake", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "lake", "C3")?;
        // The next site is still water until it stands there.
        assert!(
            walk(
                session,
                &rats,
                &[
                    ("C4", "surface"),
                    ("C4", "underground"),
                    ("C3", "underground")
                ]
            )
            .is_none()
        );
        walk(
            session,
            &rats,
            &[("C4", "surface"), ("C3", "surface"), ("C3", "underground")],
        )?;
        assert_eq!(unit(session, &rats)?["region"], "underground");
        act(session, |d| d["kind"] == "decline-attack")?;
        assert!(wet(session, "swimmer", "C4")? && !wet(session, "swimmer", "C3")?);
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_site_nothing_may_change_stays_water() {
    let cards = json!({"rats":rats(&json!({})), "lake":{"cardType":"site","elements":["water"],
        "cannotBeMovedDestroyedOrModified":true}});
    scenario(&cards, &["lake"; 6], &["rats", "swimmer"], |session| {
        play_site(session, "lake", "C4")?;
        summon(session, "rats", "C4", None)?;
        assert!(wet(session, "swimmer", "C4")?);
        Some(())
    });
}

#[test]
fn a_minion_whose_abilities_depend_on_terrain_cannot_switch_affinity_off() {
    for bond in [
        "waterbound",
        "landbound",
        "disabledUnlessAdjacentAlliedSpellcaster",
    ] {
        let error = Game::from_manifest_json(&manifest(
            1,
            &json!({"rats":rats(&json!({bond:true}))}),
            &["land"; 6],
            &["rats", "rats", "plain"],
        ))
        .map(|_| ())
        .unwrap_err()
        .to_string();
        assert!(error.contains("siteProvidesNoThreshold"), "{error}");
    }
}

#[test]
fn only_the_mover_takes_its_dryness_along() {
    // Two of them stand together: when one leaves, the site they shared stays dry.
    let cards = json!({"rats":rats(&json!({"burrowing":true,"movementBonus":2})),
        "stay":rats(&json!({}))});
    scenario(
        &cards,
        &["lake"; 6],
        &["rats", "stay", "swimmer"],
        |session| {
            play_site(session, "lake", "C4")?;
            summon(session, "stay", "C4", None)?;
            let rats = summon(session, "rats", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "lake", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "lake", "C3")?;
            walk(
                session,
                &rats,
                &[("C4", "surface"), ("C3", "surface"), ("C3", "underground")],
            )?;
            act(session, |d| d["kind"] == "decline-attack")?;
            assert!(!wet(session, "swimmer", "C4")? && !wet(session, "swimmer", "C3")?);
            checkpoint(session);
            Some(())
        },
    );
}
