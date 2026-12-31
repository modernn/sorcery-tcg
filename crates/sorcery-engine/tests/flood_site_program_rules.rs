//! `choose-site`, `flood-site` and the `chosen-site` query area.
//! Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, avatar, checkpoint, choose, event, manifest, minion, offered, pass, play_site,
    scenario, spell, state, summon, unit, with,
};
use serde_json::{Value, json};
use sorcery_engine::contract::Seat;
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];
const MIXED: [&str; 6] = ["lake", "land", "lake", "land", "lake", "land"];

fn lake() -> Value {
    json!({"cardType":"site","elements":["water"]})
}

fn flooder(area: &str, duration: &str, then: &[Value]) -> Value {
    let mut effects = vec![
        json!({"op":"choose-site","area":area}),
        json!({"op":"flood-site","site":"chosen","duration":duration}),
    ];
    effects.extend_from_slice(then);
    avatar(&json!({"activatedProgram":{"limit":"once-per-turn","program":{"effects":effects}}}))
}

/// Floods near its own body of water, and taps what cannot submerge at the flooded site.
fn shaper() -> Value {
    flooder(
        "near-source-body-of-water",
        "until-used-again",
        &[
            json!({"op":"bind-unit-set","id":1,"query":
                {"area":"chosen-site","kind":"minion","withoutKeyword":"submerge"}}),
            json!({"op":"tap","recipients":{"bound":1}}),
        ],
    )
}

fn plain_flooder() -> Value {
    flooder("adjacent-to-source", "this-turn", &[])
}

fn swimmer(extra: &Value) -> Value {
    minion(&with(json!({"submerge":true}), extra))
}

fn activate(session: &mut Session) -> Option<Events> {
    act(session, |d| d["kind"] == "activate-program").map(|(_, events)| events)
}

fn floods(session: &Session) -> usize {
    state(session)["siteFloods"].as_array().map_or(0, Vec::len)
}

/// Whether a minion that can submerge may be summoned under `cell` right now.
fn wet(session: &Session, cell: &str) -> bool {
    session.legal_actions().unwrap().iter().any(|action| {
        let d = &action.descriptor;
        d["kind"] == "summon-minion" && d["cell"] == cell && d["region"] == "underwater"
    })
}

#[test]
fn a_flood_lasts_until_the_ability_is_used_again_and_moves_in_one_event() {
    let cards = json!({"avatar":shaper(), "lake":lake(),
        "both":swimmer(&json!({"burrowing":true})), "digger":minion(&json!({"burrowing":true}))});
    scenario(&cards, &MIXED, &["both", "digger", "plain"], |session| {
        play_site(session, "lake", "C4")?;
        let atop = summon(session, "plain", "C4", None)?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C3")?;
        let both = summon(session, "both", "C3", Some("underground"))?;
        let digger = summon(session, "digger", "C3", Some("underground"))?;
        assert!(!wet(session, "C3"));
        activate(session)?;
        assert_eq!(offered(session), ["C3", "C4"], "never an empty square");
        checkpoint(session);
        let events = choose(session, "C3")?;
        let flood = event(&events, "site-flooded")?;
        assert_eq!(flood["cell"], "C3");
        assert_eq!(flood["endedFloodCells"], json!([]));
        assert!(unit(session, &digger).is_none(), "cannot live underwater");
        assert_eq!(unit(session, &both)?["region"], "underwater");
        assert_eq!(unit(session, &both)?["tapped"], false, "it can submerge");
        assert_eq!(unit(session, &atop)?["tapped"], false, "another site");
        assert_eq!(floods(session), 1);
        checkpoint(session);

        pass(session, "atlas")?;
        pass(session, "atlas")?;
        assert_eq!(floods(session), 1);
        activate(session)?;
        // Both sites are one body of water while the old flood still counts.
        assert_eq!(offered(session), ["C3", "C4"]);
        let events = choose(session, "C4")?;
        assert_eq!(
            event(&events, "site-flooded")?["endedFloodCells"],
            json!(["C3"])
        );
        assert_eq!(unit(session, &both)?["region"], "underground");
        assert_eq!(unit(session, &atop)?["tapped"], true);
        assert_eq!(floods(session), 1);
        checkpoint(session);
        Some(())
    });
}

#[test]
fn flooding_the_same_site_again_never_dries_it() {
    let cards = json!({"avatar":shaper(), "lake":lake(), "swimmer":swimmer(&json!({}))});
    scenario(&cards, &MIXED, &["swimmer", "plain", "plain"], |session| {
        play_site(session, "lake", "C4")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C3")?;
        activate(session)?;
        choose(session, "C3")?;
        let below = summon(session, "swimmer", "C3", Some("underwater"))?;
        pass(session, "atlas")?;
        pass(session, "atlas")?;
        activate(session)?;
        let events = choose(session, "C3")?;
        assert_eq!(
            event(&events, "site-flooded")?["endedFloodCells"],
            json!(["C3"])
        );
        assert_eq!(unit(session, &below)?["region"], "underwater");
        assert_eq!(floods(session), 1);
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_source_out_of_water_finds_no_site_and_changes_nothing() {
    let cards = json!({"avatar":shaper()});
    scenario(&cards, &LAND, &["plain"; 3], |session| {
        play_site(session, "land", "C4")?;
        let atop = summon(session, "plain", "C4", None)?;
        let events = activate(session)?;
        assert!(event(&events, "site-flooded").is_none());
        assert_eq!(state(session)["phase"], "main");
        assert_eq!(unit(session, &atop)?["tapped"], false);
        assert_eq!(floods(session), 0);
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_flood_for_the_turn_keeps_the_site_and_ends_with_a_death_that_pauses() {
    // Casting it needs the site's own earth and the flood's water at once.
    let cards = json!({"avatar":plain_flooder(), "swimmer":swimmer(&json!({
        "thresholds":{"air":0,"earth":1,"fire":0,"water":1},
        "deathriteProgram":{"effects":[{"op":"draw-card"}]}}))});
    scenario(&cards, &LAND, &["swimmer", "plain", "plain"], |session| {
        play_site(session, "land", "C4")?;
        activate(session)?;
        assert_eq!(offered(session), ["C4"]);
        choose(session, "C4")?;
        let below = summon(session, "swimmer", "C4", Some("underwater"))?;
        checkpoint(session);
        let (_, events) = act(session, |d| d["kind"] == "end-turn")?;
        assert_eq!(event(&events, "site-flood-ended")?["cell"], "C4");
        assert_eq!(state(session)["activeSeat"], "north", "the next turn waits");
        assert_eq!(state(session)["phase"], "ability-choice");
        checkpoint(session);
        act(session, |d| {
            d["kind"] == "choose-ability-draw" && d["zone"] == "atlas"
        })?;
        assert!(unit(session, &below).is_none());
        assert_eq!(state(session)["activeSeat"], "south");
        assert_eq!(state(session)["phase"], "draw");
        assert_eq!(floods(session), 0);
        checkpoint(session);
        Some(())
    });
}

#[test]
fn the_newer_of_a_flood_and_a_drought_wins() {
    let cards = json!({"avatar":plain_flooder(), "swimmer":swimmer(&json!({})),
        "drought":spell("aura", &json!({"affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold":true}))});
    let drought = |session: &mut Session| {
        act(session, |d| {
            d["kind"] == "cast-aura" && d["cells"].as_array().unwrap().contains(&json!("C4"))
        })
    };
    for flood_first in [true, false] {
        scenario(&cards, &LAND, &["swimmer", "drought", "plain"], |session| {
            play_site(session, "land", "C4")?;
            if !flood_first {
                drought(session)?;
            }
            activate(session)?;
            choose(session, "C4")?;
            assert!(wet(session, "C4"));
            if flood_first {
                drought(session)?;
                assert!(!wet(session, "C4"));
            }
            for seat in [Seat::North, Seat::South] {
                let view = session.public_view(seat).unwrap();
                assert_eq!(view["realm"]["sites"]["C4"]["water"], !flood_first);
            }
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn a_flood_ends_with_its_site_and_rubble_can_be_flooded() {
    let cards = json!({"avatar":plain_flooder(), "swimmer":swimmer(&json!({})),
        "wreck":spell("magic", &json!({"destroyTargetSite":true}))});
    let wreck = |session: &mut Session| {
        act(session, |d| {
            d["kind"] == "cast-magic" && d.to_string().contains("\"C4\"")
        })
    };
    for flooded_first in [true, false] {
        scenario(&cards, &LAND, &["swimmer", "wreck", "plain"], |session| {
            play_site(session, "land", "C4")?;
            if flooded_first {
                activate(session)?;
                choose(session, "C4")?;
                assert!(wet(session, "C4"));
                wreck(session)?;
                assert_eq!(floods(session), 0);
            } else {
                wreck(session)?;
                activate(session)?;
                assert_eq!(offered(session), ["C4"]);
                choose(session, "C4")?;
                assert_eq!(floods(session), 1);
            }
            checkpoint(session);
            pass(session, "atlas")?;
            assert_eq!(floods(session), 0);
            Some(())
        });
    }
}

#[test]
fn a_source_in_the_void_can_flood_a_site_beside_it() {
    let program = json!({"limit":"once-per-turn","program":{"effects":[
        {"op":"choose-site","area":"adjacent-to-source"},
        {"op":"flood-site","site":"chosen","duration":"this-turn"}]}});
    let cards = json!({"walker":minion(&json!({"voidwalk":true,"activatedProgram":program}))});
    scenario(&cards, &LAND, &["walker", "plain", "plain"], |session| {
        play_site(session, "land", "C4")?;
        summon(session, "walker", "C3", Some("void"))?;
        activate(session)?;
        assert_eq!(offered(session), ["C4"]);
        choose(session, "C4")?;
        for seat in [Seat::North, Seat::South] {
            let site = &session.public_view(seat).unwrap()["realm"]["sites"]["C4"];
            assert_eq!(site["floods"][0]["duration"], "this-turn");
        }
        checkpoint(session);
        Some(())
    });
}

#[test]
fn destroying_flooded_rubble_dries_it() {
    let mut breaker = lake();
    breaker["sacrificeToDestroyNearbySite"] = json!(true);
    let cards = json!({"avatar":plain_flooder(), "breaker":breaker,
        "swimmer":swimmer(&json!({"defense":9,"charge":true})),
        "wreck":spell("magic", &json!({"destroyTargetSite":true})),
        "crater":spell("magic", &json!({"destroyTargetSite":true,
            "damageUnitsAboveAndBelowTargetSiteByManhattanDistance":[1, 1, 1, 1, 1],
            "discardSiteAsAdditionalCost":true}))});
    let atlas = ["breaker", "land", "breaker", "land", "breaker", "land"];
    for by_site in [true, false] {
        scenario(
            &cards,
            &atlas,
            &["swimmer", "wreck", "crater", "plain"],
            |session| {
                play_site(session, "breaker", "C4")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C3")?;
                act(session, |d| {
                    d["kind"] == "cast-magic"
                        && d["cardId"] == "wreck"
                        && d.to_string().contains("\"C3\"")
                })?;
                activate(session)?;
                choose(session, "C3")?;
                let below = summon(session, "swimmer", "C4", Some("underwater"))?;
                act(session, |d| {
                    d["kind"] == "move-and-attack"
                        && d["unitInstanceId"] == below
                        && d["to"] == json!({"cell":"C3","region":"underwater"})
                })
                .expect("flooded Rubble is water");
                act(session, |d| d["kind"] == "decline-attack")?;
                assert_eq!(floods(session), 1);
                let (_, events) = act(session, |d| {
                    let kind = if by_site {
                        d["kind"] == "activate-site-destruction"
                    } else {
                        d["kind"] == "cast-magic" && d["cardId"] == "crater"
                    };
                    kind && d.to_string().contains("\"C3\"")
                })?;
                assert!(event(&events, "site-destroyed").is_some());
                assert_eq!(floods(session), 0);
                assert!(
                    unit(session, &below).is_none(),
                    "nothing swims in dry Rubble"
                );
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn an_aura_that_destroys_its_site_dries_flooded_rubble() {
    let lasting = flooder("adjacent-to-source", "until-used-again", &[]);
    let cards = json!({"avatar":lasting, "lake":lake(),
        "swimmer":swimmer(&json!({"charge":true})),
        "wreck":spell("magic", &json!({"destroyTargetSite":true})),
        "doom":spell("aura", &json!({
            "atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf":true}))});
    let spells = ["swimmer", "wreck", "doom", "plain"];
    scenario(&cards, &MIXED, &spells, |session| {
        play_site(session, "lake", "C4")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C3")?;
        act(session, |d| {
            d["kind"] == "cast-aura" && d["cardId"] == "doom" && d["cells"] == json!(["C3"])
        })?;
        act(session, |d| {
            d["kind"] == "cast-magic" && d["cardId"] == "wreck" && d.to_string().contains("\"C3\"")
        })?;
        activate(session)?;
        choose(session, "C3")?;
        let below = summon(session, "swimmer", "C4", Some("underwater"))?;
        act(session, |d| {
            d["kind"] == "move-and-attack"
                && d["unitInstanceId"] == below
                && d["to"] == json!({"cell":"C3","region":"underwater"})
        })?;
        act(session, |d| d["kind"] == "decline-attack")?;
        pass(session, "atlas")?;
        act(session, |d| d["kind"] == "end-turn")?;
        while state(session)["phase"] != "draw" {
            act(session, |_| true)?;
        }
        assert!(state(session)["realm"].get("auras").is_none());
        assert_eq!(floods(session), 0);
        assert!(
            unit(session, &below).is_none(),
            "nothing swims in dry Rubble"
        );
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_protected_site_stays_dry_and_keeps_the_older_flood() {
    let cards = json!({"avatar":shaper(), "lake":lake(),
        "land":{"cardType":"site","elements":["earth"],"cannotBeMovedDestroyedOrModified":true}});
    scenario(&cards, &MIXED, &["plain"; 3], |session| {
        play_site(session, "lake", "C4")?;
        activate(session)?;
        choose(session, "C4")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C3")?;
        let atop = summon(session, "plain", "C3", None)?;
        activate(session)?;
        let events = choose(session, "C3")?;
        assert!(event(&events, "site-flooded").is_none());
        assert_eq!(
            state(session)["siteFloods"]
                .to_string()
                .matches("\"card\"")
                .count(),
            1
        );
        assert_eq!(unit(session, &atop)?["tapped"], true, "later steps go on");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn admission_refuses_unknown_words_and_unsettled_places() {
    let refused = |cards: Value, expected: &str| {
        let encoded = manifest(1, &cards, &LAND, &["plain"; 3]);
        let error = Game::from_manifest_json(&encoded)
            .expect_err("unsettled program admitted")
            .to_string();
        assert!(error.contains(expected), "{error}");
    };
    let steps = |effects: Value| {
        json!({"avatar":avatar(&json!({"activatedProgram":
            {"limit":"once-per-turn","program":{"effects":effects}}}))})
    };
    let choice = json!({"op":"choose-site","area":"adjacent-to-source"});
    let flood = json!({"op":"flood-site","site":"chosen","duration":"this-turn"});
    let tap = |extra: &Value| {
        json!({"op":"tap","recipients":{"query":
            with(json!({"area":"chosen-site","kind":"minion"}), extra)}})
    };
    refused(steps(json!([flood])), "requires an earlier choose-site");
    refused(
        steps(json!([flood, choice])),
        "requires an earlier choose-site",
    );
    refused(
        steps(json!([tap(&json!({}))])),
        "requires an earlier choose-site",
    );
    refused(
        steps(json!([choice, tap(&json!({"relation":"nearby"}))])),
        "chosen-site cannot use a relation",
    );
    for (step, field, value) in [
        (&choice, "area", json!("realm")),
        (&choice, "area", json!({"adjacent-to-source":null})),
        (&flood, "duration", json!("forever")),
        (&flood, "site", json!("source")),
        (&flood, "extra", json!(1)),
    ] {
        let mut step = step.clone();
        step[field] = value;
        refused(steps(json!([choice, step])), "activatedProgram");
    }
    for field in [
        "genesisProgram",
        "atEndOfControllerTurnProgram",
        "atStartOfControllerTurnProgram",
        "deathriteProgram",
    ] {
        refused(
            json!({"plain":minion(&json!({field:{"effects":[choice, flood]}}))}),
            "choose-site is unsupported",
        );
    }
    refused(
        json!({"plain":spell("magic", &json!({"effectProgram":{"effects":[choice, flood]}}))}),
        "choose-site is unsupported",
    );
    let lasting = with(flood, &json!({"duration":"until-used-again"}));
    refused(
        json!({"plain":minion(&json!({"activatedProgram":
            {"limit":"once-per-turn","program":{"effects":[choice, lasting]}}}))}),
        "requires an avatar source",
    );
}
