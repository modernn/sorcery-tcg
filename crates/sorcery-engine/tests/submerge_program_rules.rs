//! `submerge`, the `minion-or-artifact` target and groups of minions and artifacts.
//! Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, event, manifest, minion, pass, play_site, spell, state, summon, unit,
    with,
};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

const LAKES: [&str; 6] = ["lake"; 6];
const MIXED: [&str; 6] = ["lake", "land", "lake", "land", "lake", "land"];

fn sink(recipients: &Value) -> Value {
    json!({"op":"submerge","recipients":recipients})
}

fn magic(selection: &Value, effects: &Value) -> Value {
    spell(
        "magic",
        &json!({"effectProgram":{"selection":selection,"effects":effects}}),
    )
}

fn anywhere() -> Value {
    json!({"kind":"minion-or-artifact","relation":"anywhere"})
}

fn all(area: &str) -> Value {
    sink(&json!({"query":{"area":area,"kind":"minion-or-artifact"}}))
}

/// Fills the decks with what the shared manifest always defines, and drops the cards no deck uses.
fn scenario(
    cards: &Value,
    atlas: &[&str],
    spells: &[&str],
    play: impl Fn(&mut Session) -> Option<()>,
) {
    let atlas = [atlas, &["land"]].concat();
    let spells = [spells, &["plain"]].concat();
    let mut cards = cards.clone();
    cards
        .as_object_mut()
        .unwrap()
        .retain(|id, _| atlas.iter().chain(&spells).any(|used| used == id));
    common::scenario(&cards, &atlas, &spells, play);
}

/// Every card any scenario here plays.
fn cards() -> Value {
    json!({
        "lake":{"cardType":"site","elements":["water"]},
        "drown":magic(&anywhere(), &json!([sink(&json!("target"))])),
        "wrath":magic(&json!(null), &json!([all("realm")])),
        "whirl":magic(&json!({"kind":"location","relation":"anywhere"}), &json!([all("location")])),
        "swimmer":minion(&json!({"submerge":true})),
        "warded":minion(&json!({"ward":true})),
        "hidden":minion(&json!({"stealth":true,"submerge":true})),
        "giant":minion(&json!({"occupiesSquareArea":2,"submerge":true})),
        "mourner":minion(&json!({"deathriteProgram":{"effects":[{"op":"draw-card"}]}})),
        "relic":spell("artifact", &json!({"grantsBearerPower":2})),
    })
}

fn cast(session: &mut Session, card: &str, target: &Value) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "cast-magic"
            && d["cardId"] == card
            && (target.is_null()
                || d["target"]["instanceId"] == *target
                || d["targetArtifactInstanceId"] == *target
                || d["targetLocation"]["cell"] == *target)
    })
    .map(|(_, events)| events)
}

/// Plays the relic onto `bearer`, or loose at `cell` when that is null.
fn relic(session: &mut Session, bearer: &Value, cell: &str) -> Option<Value> {
    act(session, |d| {
        d["kind"] == "cast-artifact"
            && if bearer.is_null() {
                d["bearer"].is_null() && d["cell"] == cell
            } else {
                d["bearer"]["instanceId"] == *bearer
            }
    })
    .map(|(descriptor, _)| descriptor["cardInstanceId"].clone())
}

fn artifact(session: &Session, id: &Value) -> Value {
    state(session)["realm"]["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|artifact| artifact["instanceId"] == *id)
        .cloned()
        .unwrap()
}

fn sunk_alone(session: &Session, id: &Value) -> bool {
    let artifact = artifact(session, id);
    artifact["bearer"].is_null() && artifact["region"] == "underwater"
}

fn count(events: &Events, kind: &str) -> usize {
    events.iter().filter(|(event, _)| event == kind).count()
}

fn north_avatar(session: &Session) -> Value {
    state(session)["players"]["north"]["avatar"]["instanceId"].clone()
}

#[test]
fn a_target_minion_goes_under_with_what_it_carries_or_dies_there() {
    for (card, survives) in [("swimmer", true), ("plain", false)] {
        scenario(&cards(), &LAKES, &["drown", card, "relic"], |session| {
            play_site(session, "lake", "C4")?;
            let id = summon(session, card, "C4", None)?;
            let gear = relic(session, &id, "C4")?;
            let events = cast(session, "drown", &id)?;
            assert_eq!(count(&events, "minion-submerged"), 1);
            assert_eq!(count(&events, "artifact-submerged"), 0);
            assert_eq!(count(&events, "magic-damage-allocated"), 0);
            if survives {
                assert_eq!(unit(session, &id)?["region"], "underwater");
                assert_eq!(artifact(session, &gear)["bearer"]["instanceId"], id);
            } else {
                assert!(unit(session, &id).is_none());
                assert!(sunk_alone(session, &gear));
            }
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn a_target_artifact_sinks_alone_and_its_bearer_drops_it() {
    for carried in ["loose", "minion", "avatar"] {
        scenario(&cards(), &LAKES, &["drown", "warded", "relic"], |session| {
            play_site(session, "lake", "C4")?;
            let id = summon(session, "warded", "C4", None)?;
            let bearer = match carried {
                "minion" => id.clone(),
                "avatar" => north_avatar(session),
                _ => json!(null),
            };
            let gear = relic(session, &bearer, "C4")?;
            let events = cast(session, "drown", &gear)?;
            assert_eq!(count(&events, "artifact-submerged"), 1);
            assert_eq!(count(&events, "minion-submerged"), 0);
            assert!(sunk_alone(session, &gear), "{carried}");
            assert_eq!(unit(session, &id)?["region"], "surface");
            assert_eq!(unit(session, &id)?["warded"], true);
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn only_an_opponents_ward_on_the_target_itself_stops_it() {
    for enemy in [true, false] {
        for at_artifact in [true, false] {
            scenario(&cards(), &LAKES, &["drown", "warded", "relic"], |session| {
                play_site(session, "lake", "C4")?;
                let id = summon(session, "warded", "C4", None)?;
                let gear = relic(session, &id, "C4")?;
                if enemy {
                    pass(session, "atlas")?;
                    play_site(session, "lake", "C1")?;
                }
                let events = cast(session, "drown", if at_artifact { &gear } else { &id })?;
                if at_artifact {
                    // The bearer's Ward does not cover what it carries.
                    assert!(sunk_alone(session, &gear));
                    assert_eq!(unit(session, &id)?["warded"], true);
                } else if enemy {
                    assert_eq!(count(&events, "ward-broken"), 1);
                    assert_eq!(count(&events, "minion-submerged"), 0);
                    assert_eq!(unit(session, &id)?["region"], "surface");
                } else {
                    assert_eq!(count(&events, "minion-submerged"), 1);
                    assert!(unit(session, &id).is_none());
                }
                checkpoint(session);
                Some(())
            });
        }
    }
}

#[test]
fn cards_on_land_stay() {
    scenario(
        &cards(),
        &MIXED,
        &["drown", "swimmer", "relic"],
        |session| {
            play_site(session, "land", "C4")?;
            let id = summon(session, "swimmer", "C4", None)?;
            let events = cast(session, "drown", &id)?;
            assert_eq!(count(&events, "minion-submerged"), 0);
            assert_eq!(unit(session, &id)?["region"], "surface");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_group_goes_under_together_without_targeting() {
    let spells = ["wrath", "hidden", "warded", "relic", "relic"];
    scenario(&cards(), &MIXED, &spells, |session| {
        play_site(session, "lake", "C4")?;
        let gear = relic(session, &north_avatar(session), "C4")?;
        let hidden = summon(session, "hidden", "C4", None)?;
        pass(session, "spellbook")?;
        play_site(session, "land", "C1")?;
        let ashore = summon(session, "hidden", "C1", None)?;
        let warded = summon(session, "warded", "C4", None)?;
        let loose = relic(session, &json!(null), "C1")?;
        pass(session, "spellbook")?;
        let events = cast(session, "wrath", &json!(null))?;
        assert_eq!(count(&events, "minion-submerged"), 2);
        assert_eq!(count(&events, "artifact-submerged"), 1);
        assert_eq!(unit(session, &hidden)?["region"], "underwater");
        assert_eq!(unit(session, &hidden)?["stealthed"], true);
        assert!(unit(session, &warded).is_none(), "Ward does not save it");
        assert!(sunk_alone(session, &gear), "the Avatar stays and drops it");
        assert_eq!(unit(session, &ashore)?["region"], "surface");
        assert_eq!(artifact(session, &loose)["region"], "surface");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_group_at_one_location_leaves_the_rest() {
    scenario(
        &cards(),
        &LAKES,
        &["whirl", "swimmer", "swimmer"],
        |session| {
            play_site(session, "lake", "C4")?;
            let here = summon(session, "swimmer", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "lake", "C1")?;
            let there = summon(session, "swimmer", "C1", None)?;
            pass(session, "atlas")?;
            cast(session, "whirl", &json!("C1"))?;
            assert_eq!(unit(session, &here)?["region"], "surface");
            assert_eq!(unit(session, &there)?["region"], "underwater");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_large_minion_goes_under_only_when_all_of_it_is_over_water() {
    let all_wet = json!({"land":{"cardType":"site","elements":["water"]}});
    for wet in [false, true] {
        let cards = if wet {
            with(cards(), &all_wet)
        } else {
            cards()
        };
        scenario(&cards, &MIXED, &["wrath", "giant", "plain"], |session| {
            play_site(session, "lake", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "lake", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            pass(session, "atlas")?;
            play_site(session, "lake", "C2")?;
            pass(session, "atlas")?;
            play_site(session, "lake", "B4")?;
            pass(session, "atlas")?;
            pass(session, "atlas")?;
            play_site(session, "lake", "B3")?;
            let (giant, _) = act(session, |d| {
                d["kind"] == "summon-minion"
                    && d["cardId"] == "giant"
                    && d["region"].is_null()
                    && ["B3", "B4", "C3", "C4"]
                        .iter()
                        .all(|cell| d["cells"].to_string().contains(cell))
            })?;
            let events = cast(session, "wrath", &json!(null))?;
            assert_eq!(count(&events, "minion-submerged"), usize::from(wet));
            let region = unit(session, &giant["cardInstanceId"])?["region"].clone();
            assert_eq!(region, if wet { "underwater" } else { "surface" });
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn every_card_moves_before_any_death_and_the_program_follows_the_deathrites() {
    let cards = with(
        cards(),
        &json!({"wrath":magic(&json!(null), &json!([all("realm"),
            {"op":"draw","zone":"spellbook","count":1}]))}),
    );
    scenario(
        &cards,
        &LAKES,
        &["wrath", "mourner", "swimmer"],
        |session| {
            play_site(session, "lake", "C4")?;
            let mourner = summon(session, "mourner", "C4", None)?;
            let swimmer = summon(session, "swimmer", "C4", None)?;
            let events = cast(session, "wrath", &json!(null))?;
            assert_eq!(count(&events, "minion-submerged"), 2);
            assert_eq!(count(&events, "spell-drawn"), 0);
            assert_eq!(state(session)["phase"], "ability-choice");
            assert_eq!(unit(session, &swimmer)?["region"], "underwater");
            checkpoint(session);
            let (_, events) = act(session, |d| {
                d["kind"] == "choose-ability-draw" && d["zone"] == "atlas"
            })?;
            assert!(event(&events, "magic-resolved").is_some());
            assert!(unit(session, &mourner).is_none());
            assert_eq!(state(session)["phase"], "main");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn admission_refuses_unknown_words_and_unsettled_places() {
    let refused = |cards: Value, expected: &str| {
        let encoded = manifest(1, &cards, &LAKES, &["plain", "extra", "plain"]);
        let error = Game::from_manifest_json(&encoded)
            .expect_err("unsettled program admitted")
            .to_string();
        assert!(error.contains(expected), "{error}");
    };
    let lake = json!({"cardType":"site","elements":["water"]});
    let of = |selection: &Value, effect: &Value| json!({"lake":lake, "extra":magic(selection, &json!([effect]))});
    let target = sink(&json!("target"));
    for selection in [
        json!(null),
        json!({"kind":"unit","relation":"anywhere"}),
        json!({"kind":"location","relation":"anywhere"}),
    ] {
        refused(
            of(&selection, &target),
            "target requires minion or artifact selection",
        );
    }
    refused(
        of(&json!(null), &all("location")),
        "requires location selection",
    );
    // An artifact is not a unit, so nothing else can act on such a target.
    refused(
        of(&anywhere(), &json!({"op":"tap","recipients":"target"})),
        "target requires unit selection",
    );
    for recipients in [
        json!({"target":null}),
        json!("chosen"),
        json!({"query":{"area":"realm","kind":"avatar"}}),
        json!({"query":{"area":"realm"}}),
        json!({"query":{"area":"source","kind":"minion-or-artifact"}}),
        json!({"query":{"area":"realm","kind":"minion-or-artifact","extra":1}}),
        json!({"query":{"area":"realm","kind":"minion-or-artifact"},"extra":1}),
    ] {
        refused(of(&anywhere(), &sink(&recipients)), "effectProgram");
    }
    refused(
        of(&with(anywhere(), &json!({"unitKind":"minion"})), &target),
        "effectProgram",
    );
    refused(
        json!({"lake":lake, "extra":minion(&json!({"genesisProgram":
            {"selection":anywhere(),"effects":[target]}}))}),
        "minion-or-artifact selection is unsupported for Genesis",
    );
    refused(
        json!({"lake":lake,
            "extra":minion(&json!({"deathriteProgram":{"effects":[all("realm")]}}))}),
        "submerge is unsupported for Deathrite",
    );
}
