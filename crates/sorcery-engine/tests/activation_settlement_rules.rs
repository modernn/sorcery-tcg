//! What happens between paying for an activated ability and its first step, and what must be
//! done before one can be used at all. Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, avatar, checkpoint, manifest, minion, pass, play_site, scenario, spell, state, summon,
    unit, with,
};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn life(session: &Session, seat: &str) -> u64 {
    state(session)["players"][seat]["avatar"]["life"]
        .as_u64()
        .unwrap()
}

fn burn(effects: &Value) -> Value {
    json!({"activatedProgram":{"cost":[{"cost":"banish-dead","kind":"minion","element":"fire"}],
        "program":{"effects":effects}}})
}

/// Lives through its damage only while a dead `ash` makes it stronger.
fn clinger(extra: &Value) -> Value {
    minion(&with(
        json!({"defense":1,"elements":["earth"],
            "staticProgram":{"effects":[{"op":"mod-power","recipients":"self","amount":1,
                "per":{"cemetery":{"cardId":"ash"}}}]},
            "deathriteProgram":{"effects":[{"op":"lose-life","who":"opponent","amount":1}]}}),
        extra,
    ))
}

fn cards(extra: &Value) -> Value {
    with(
        json!({
            "plain":minion(&json!({"elements":[]})),
            "ash":minion(&json!({"defense":1,"elements":["fire"]})),
            "bolt":spell("magic", &json!({"effectProgram":{
                "selection":{"kind":"unit","unitKind":"minion","relation":"nearby"},
                "effects":[{"op":"damage","recipients":"target","amount":1}]}})),
        }),
        extra,
    )
}

fn bolt(session: &mut Session, id: &Value) -> Option<()> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["target"]["instanceId"] == *id
    })
    .map(|_| ())
}

/// Leaves North with a dead `ash` and a wounded `clinger` that only it keeps alive.
fn wound(session: &mut Session) -> Option<Value> {
    play_site(session, "land", "C4")?;
    let ash = summon(session, "ash", "C4", None)?;
    bolt(session, &ash)?;
    let clinger = summon(session, "clinger", "C4", None)?;
    pass(session, "atlas")?;
    play_site(session, "land", "C1")?;
    pass(session, "spellbook")?;
    bolt(session, &clinger)?;
    assert_eq!(unit(session, &clinger)?["damage"], 1);
    checkpoint(session);
    Some(clinger)
}

#[test]
fn a_death_the_cost_causes_resolves_before_the_ability_starts() {
    let everyone = json!({"query":{"area":{"realm":{}},"kind":"minion"}});
    let cards = cards(&json!({"clinger":clinger(&json!({})),
        "avatar":avatar(&burn(&json!([{"op":"banish","recipients":everyone}])))}));
    let spells = ["ash", "bolt", "clinger", "bolt", "plain"];
    scenario(&cards, &LAND, &spells, |session| {
        let clinger = wound(session)?;
        let before = life(session, "south");
        act(session, |d| d["kind"] == "activate-program")?;
        assert!(unit(session, &clinger).is_none());
        assert_eq!(life(session, "south"), before - 1, "it died, not banished");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_source_that_its_own_cost_kills_does_nothing_more() {
    let own = burn(&json!([{"op":"lose-life","who":"opponent","amount":4}]));
    let cards = cards(&json!({"clinger":clinger(&own)}));
    let spells = ["ash", "bolt", "clinger", "bolt", "plain"];
    scenario(&cards, &LAND, &spells, |session| {
        let clinger = wound(session)?;
        let before = life(session, "south");
        act(session, |d| {
            d["kind"] == "activate-program" && d["sourceInstanceId"] == clinger
        })?;
        assert!(unit(session, &clinger).is_none());
        assert_eq!(life(session, "south"), before - 1, "only its Deathrite");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_site_under_an_avatar_in_the_void_comes_first() {
    let cards = json!({
        "avatar":avatar(&json!({"activatedProgram":{"cost":[{"cost":"tap"}],
            "program":{"effects":[{"op":"draw-card"}]}}})),
        "basin":{"cardType":"site","elements":["water"],"activatedProgram":{
            "limit":"once-per-turn","program":{"effects":[
                {"op":"choose-site","area":"adjacent-to-source"},
                {"op":"flood-site","site":"chosen","duration":"this-turn"}]}}},
        "recall":spell("magic", &json!({"returnTargetSiteToOwnerHand":true})),
    });
    let atlas = ["land", "basin", "land", "basin", "land", "basin"];
    scenario(&cards, &atlas, &["recall", "plain", "plain"], |session| {
        play_site(session, "land", "C4")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "basin", "C3")?;
        act(session, |d| {
            d["kind"] == "cast-magic" && d.to_string().contains("\"C4\"")
        })?;
        // It is tapped, so nothing is required of it this turn.
        act(session, |d| d["kind"] == "activate-program")?;
        common::choose(session, "C3")?;
        pass(session, "atlas")?;
        pass(session, "atlas")?;
        let kinds: Vec<_> = session
            .legal_actions()
            .unwrap()
            .iter()
            .map(|action| {
                (
                    action.descriptor["kind"].clone(),
                    action.descriptor["cell"].clone(),
                )
            })
            .collect();
        assert!(!kinds.is_empty());
        for kind in kinds {
            assert_eq!(kind, (json!("play-site"), json!("C4")));
        }
        checkpoint(session);
        act(session, |d| d["kind"] == "play-site")?;
        assert!(act(session, |d| d["kind"] == "activate-program").is_some());
        Some(())
    });
}

#[test]
fn players_see_that_a_site_used_its_ability_this_turn() {
    let cards = json!({"land":{"cardType":"site","elements":["water"],"activatedProgram":{
        "limit":"once-per-turn","program":{"effects":[
            {"op":"choose-site","area":"adjacent-to-source"},
            {"op":"flood-site","site":"chosen","duration":"this-turn"}]}}}});
    scenario(&cards, &LAND, &["plain"; 3], |session| {
        play_site(session, "land", "C4")?;
        let used = |session: &Session| {
            let view = session
                .public_view(sorcery_engine::contract::Seat::South)
                .unwrap();
            view.to_string().contains("lastActivatedTurn")
        };
        assert!(!used(session));
        act(session, |d| d["kind"] == "activate-program")?;
        common::choose(session, "C4")?;
        assert!(used(session));
        pass(session, "atlas")?;
        assert!(!used(session));
        Some(())
    });
}

#[test]
fn a_banishing_cost_needs_the_elements_of_every_minion() {
    let load = |plain: &Value| {
        let cards = json!({"plain":minion(plain),
            "avatar":avatar(&burn(&json!([{"op":"draw-card"}])))});
        Game::from_manifest_json(&manifest(1, &cards, &LAND, &["plain"; 3]))
            .map_err(|error| error.to_string())
    };
    let needs = |fire: u32| json!({"air":0,"earth":0,"fire":fire,"water":0});
    assert!(load(&json!({"elements":[]})).is_ok());
    assert!(load(&json!({"thresholds":needs(1)})).is_ok());
    for refused in [json!({}), json!({"thresholds":needs(70_000)})] {
        let error = load(&refused).err().expect("an unreadable minion");
        assert!(error.contains("banishes dead minions"), "{error}");
    }
}

/// The Avatar's own square is offered although none of the player's sites is next to it.
#[test]
fn a_site_under_an_avatar_in_the_void_may_be_far_from_every_other_site() {
    let cards = json!({
        "recall":spell("magic", &json!({"returnTargetSiteToOwnerHand":true})),
    });
    scenario(
        &cards,
        &["land"; 8],
        &["recall", "recall", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            pass(session, "atlas")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C2")?;
            for cell in ["C3", "C4"] {
                act(session, |d| {
                    d["kind"] == "cast-magic" && d.to_string().contains(&format!("\"{cell}\""))
                })?;
            }
            pass(session, "atlas")?;
            pass(session, "atlas")?;
            for action in session.legal_actions().unwrap() {
                assert_eq!(action.descriptor["kind"], "play-site");
                assert_eq!(action.descriptor["cell"], "C4");
            }
            checkpoint(session);
            play_site(session, "land", "C4")?;
            assert!(act(session, |d| d["kind"] == "end-turn").is_some());
            Some(())
        },
    );
}

#[test]
fn a_source_its_own_cost_kills_summons_no_tokens_at_sites() {
    let own = burn(&json!([{"op":"summon-token","token":"imp","count":1,
        "destination":{"each-site":{"area":"realm","controller":"any"}}}]));
    let cards = cards(&json!({"clinger":clinger(&own),
        "imp":minion(&json!({"token":true,"elements":[]}))}));
    let spells = ["ash", "bolt", "clinger", "bolt", "plain"];
    scenario(&cards, &LAND, &spells, |session| {
        let clinger = wound(session)?;
        act(session, |d| {
            d["kind"] == "activate-program" && d["sourceInstanceId"] == clinger
        })?;
        assert!(unit(session, &clinger).is_none());
        assert!(
            !common::state(session)["realm"]
                .to_string()
                .contains("\"imp\"")
        );
        checkpoint(session);
        Some(())
    });
}
