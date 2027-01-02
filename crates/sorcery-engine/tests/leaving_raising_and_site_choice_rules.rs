//! A minion that burns the sites it leaves, a site that raises damage nearby for a turn, and an
//! arrival that draws or plays a site. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, event, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn step(session: &mut Session, id: &Value, path: &[&str]) -> Option<common::Events> {
    act(session, |d| {
        d["kind"] == "move-and-attack"
            && d["unitInstanceId"] == *id
            && d["path"]
                .as_array()
                .unwrap()
                .iter()
                .map(|at| at["cell"].as_str().unwrap())
                .eq(path.iter().copied())
    })
    .map(|(_, events)| events)
}

fn damage(session: &Session, id: &Value) -> Option<Value> {
    Some(unit(session, id)?["damage"].clone())
}

#[test]
fn each_site_left_is_burnt_on_every_layer_before_the_next_step() {
    let slug =
        minion(&json!({"charge":true,"movementBonus":1,"atLeavesSiteDamageEachUnitThere":2}));
    let cards = json!({"slug":slug,"digger":minion(&json!({"burrowing":true,"defense":2}))});
    scenario(
        &cards,
        &LAND,
        &["slug", "digger", "plain", "slug", "digger", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let plain = summon(session, "plain", "C4", None)?;
            let digger = summon(session, "digger", "C4", Some("underground"))?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            let slug = summon(session, "slug", "C4", None)?;
            let events = step(session, &slug, &["C4", "C3", "C4"]);
            // Back where it started it is not among those it burnt there, and nobody was at C3.
            events?;
            assert_eq!(damage(session, &plain)?, 2);
            assert!(unit(session, &digger).is_none(), "below the site too");
            assert_eq!(damage(session, &slug)?, 0);
            assert_eq!(state(session)["players"]["north"]["avatar"]["life"], 18);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn damage_near_the_site_is_raised_this_turn_only() {
    let cards = json!({
        "hollow":{"cardType":"site","elements":["fire"],
            "genesisProgram":{"effects":[{"op":"raise-damage-nearby","amount":1}]}},
        "bolt":spell("magic", &json!({"effectProgram":{
            "selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
            "effects":[{"op":"damage","amount":1,"recipients":"target"}]}})),
    });
    scenario(
        &cards,
        &["hollow", "land", "land", "hollow", "land", "land"],
        &["bolt", "bolt", "plain", "plain", "bolt", "plain"],
        |session| {
            let bolt = |session: &mut Session, id: &Value| {
                act(session, |d| {
                    d["kind"] == "cast-magic" && d["target"]["instanceId"] == *id
                })
            };
            play_site(session, "hollow", "C4")?;
            let plain = summon(session, "plain", "C4", None)?;
            checkpoint(session);
            bolt(session, &plain)?;
            assert_eq!(damage(session, &plain)?, 2);
            pass(session, "atlas")?;
            assert!(state(session).get("damageRaises").is_none());
            play_site(session, "land", "C1")?;
            bolt(session, &plain)?;
            assert_eq!(
                damage(session, &plain)?,
                1,
                "the raise and the old damage are gone"
            );
            Some(())
        },
    );
}

#[test]
fn an_arrival_draws_a_site_or_plays_one_without_the_avatar() {
    let measurer = minion(&json!({"genesisProgram":{"effects":[{"op":"draw-or-play-site"}]}}));
    for plays in [true, false] {
        scenario(
            &json!({"measurer":measurer}),
            &LAND,
            &["measurer", "plain", "plain", "measurer", "plain", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                summon(session, "measurer", "C4", None)?;
                let before = state(session)["players"]["north"].clone();
                let kinds: std::collections::BTreeSet<_> = session
                    .legal_actions()
                    .unwrap()
                    .iter()
                    .map(|action| action.descriptor["kind"].as_str().unwrap().to_owned())
                    .collect();
                assert_eq!(
                    kinds.into_iter().collect::<Vec<_>>(),
                    ["choose-ability-draw", "play-site"]
                );
                checkpoint(session);
                if plays {
                    let events = play_site(session, "land", "C3")?;
                    assert!(event(&events, "site-played").is_some());
                } else {
                    act(session, |d| {
                        d["kind"] == "choose-ability-draw" && d["zone"] == "atlas"
                    })?;
                }
                let after = state(session);
                assert_eq!(after["phase"], "main");
                let player = &after["players"]["north"];
                let size = |player: &Value| player["hand"]["atlas"].as_array().unwrap().len();
                if plays {
                    assert_eq!(size(player) + 1, size(&before));
                    assert_eq!(player["mana"], 2);
                    assert!(after["realm"]["sites"]["C3"].is_object());
                } else {
                    assert_eq!(size(player), size(&before) + 1);
                }
                checkpoint(session);
                Some(())
            },
        );
    }
}
