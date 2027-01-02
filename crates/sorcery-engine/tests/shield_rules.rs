//! Units that sites, or everything but units, can't affect. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, choose, manifest, minion, pass, play_site, scenario, spell, state, summon,
    unit,
};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn magic(effects: &Value) -> Value {
    spell("magic", &json!({"effectProgram":{"effects":effects}}))
}

fn wave() -> Value {
    magic(&json!([{"op":"choose-direction","sideways":true},
        {"op":"damage-wave","amounts":[2,2,2,2,2]}]))
}

/// Once, one damage to each minion at it or beside it.
fn pulse() -> Value {
    json!({"cardType":"site","elements":["earth"],"trap":true,
        "activatedProgram":{"limit":"once-per-game","program":{"effects":[{"op":"damage","amount":1,
        "recipients":{"query":{"area":"source","kind":"minion","relation":"adjacent-sites"}}}]}}})
}

fn shelter() -> Value {
    json!({"cardType":"site","elements":["earth"],
        "genesisProgram":{"effects":[{"op":"shield-nearby"}]}})
}

fn guide() -> Value {
    minion(&json!({"defense":5,"nearbyAlliesUnaffectedBySites":true}))
}

fn damage(session: &Session, id: &Value) -> i64 {
    unit(session, id).unwrap()["damage"].as_i64().unwrap_or(0)
}

fn life(session: &Session, seat: &str) -> i64 {
    state(session)["players"][seat]["avatar"]["life"]
        .as_i64()
        .unwrap()
}

#[test]
fn only_units_affect_those_near_the_site_until_its_players_next_turn() {
    let bolt = spell(
        "magic",
        &json!({"effectProgram":{
        "selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
        "effects":[{"op":"damage","recipients":"target","amount":1}]}}),
    );
    let cards = json!({"wave":wave(),"shelter":shelter(),"bolt":bolt});
    let sites = ["shelter", "land", "shelter", "land", "shelter", "land"];
    scenario(
        &cards,
        &sites,
        &["wave", "wave", "plain", "bolt", "plain", "wave"],
        |session| {
            play_site(session, "shelter", "C4")?;
            let near = summon(session, "plain", "C4", None)?;
            let aimed = session.legal_actions().unwrap();
            assert!(
                aimed
                    .iter()
                    .all(|action| action.descriptor["target"].is_null()),
                "what can't affect it can't target it"
            );
            act(session, |d| d["cardId"] == "wave")?;
            act(session, |d| d["shotDirection"] == "east")?;
            assert_eq!(damage(session, &near), 0);
            assert_eq!((life(session, "north"), life(session, "south")), (20, 18));
            checkpoint(session);
            pass(session, "spellbook")?;
            play_site(session, "land", "C1")?;
            pass(session, "spellbook")?;
            act(session, |d| d["cardId"] == "wave")?;
            act(session, |d| d["shotDirection"] == "east")?;
            assert_eq!(damage(session, &near), 2);
            assert_eq!(life(session, "north"), 18);
            Some(())
        },
    );
}

/// A guide near them keeps a site from harming its side, but not Magic.
#[test]
fn a_minion_keeps_sites_away_from_its_side_but_not_magic() {
    let cards = json!({"wave":wave(),"pulse":pulse(),"guide":guide()});
    for with_guide in [true, false] {
        scenario(
            &cards,
            &["pulse", "land", "pulse", "land", "pulse", "land"],
            &["wave", "guide", "plain", "wave", "guide", "plain"],
            |session| {
                play_site(session, "pulse", "C4")?;
                let wisp = summon(session, "plain", "C4", None)?;
                if with_guide {
                    summon(session, "guide", "C4", None)?;
                }
                act(session, |d| d["cardId"] == "wave")?;
                act(session, |d| d["shotDirection"] == "east")?;
                assert_eq!(damage(session, &wisp), 2);
                assert_eq!(life(session, "north"), 18);
                checkpoint(session);
                act(session, |d| d["kind"] == "activate-program")?;
                assert_eq!(unit(session, &wisp).is_some(), with_guide);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_disabled_guide_keeps_nothing_away() {
    let snow = magic(&json!([{"op":"snowfall","amount":1,"disables":"until-your-next-turn"}]));
    scenario(
        &json!({"snow":snow,"pulse":pulse(),"guide":guide()}),
        &["pulse", "land", "pulse", "land", "pulse", "land"],
        &["snow", "guide", "plain", "snow", "guide", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "pulse", "C3")?;
            let wisp = summon(session, "plain", "C4", None)?;
            summon(session, "guide", "C4", None)?;
            act(session, |d| d["cardId"] == "snow")?;
            choose(session, "C4")?;
            assert_eq!(damage(session, &wisp), 1);
            act(session, |d| d["kind"] == "activate-program")?;
            assert_eq!(damage(session, &wisp), 2);
            Some(())
        },
    );
}

#[test]
fn a_fact_that_would_reach_past_a_shield_is_refused() {
    let gust = json!({"cardType":"site","elements":["air"],"genesisEnemiesLoseStealth":true});
    for (cards, sites, spells, loads) in [
        (
            json!({"guide":guide()}),
            ["land"; 3],
            ["guide", "plain", "plain"],
            true,
        ),
        (
            json!({"guide":guide(),"gust":gust}),
            ["land", "gust", "land"],
            ["guide", "plain", "plain"],
            false,
        ),
        (
            json!({"gust":gust}),
            ["land", "gust", "land"],
            ["plain"; 3],
            true,
        ),
    ] {
        let game = Game::from_manifest_json(&manifest(1, &cards, &sites, &spells));
        assert_eq!(game.is_ok(), loads, "{cards}: {:?}", game.err());
    }
}
