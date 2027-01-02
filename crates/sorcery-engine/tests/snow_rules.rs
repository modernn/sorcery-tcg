//! Rows of sites that move, snow from several sites, and a ball that gathers units. Every
//! definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, event, manifest, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn magic(effects: &Value) -> Value {
    spell("magic", &json!({"effectProgram":{"effects":effects}}))
}

fn snow() -> Value {
    magic(&json!([{"op":"snowfall","amount":3,"disables":"until-your-next-turn"}]))
}

fn ball() -> Value {
    magic(&json!([{"op":"choose-direction"},{"op":"snowball"}]))
}

fn rows() -> Value {
    magic(
        &json!([{"op":"choose-direction","lengthways":true},{"op":"shift-rows"},
        {"op":"draw","zone":"spellbook","count":1}]),
    )
}

fn place(session: &Session, id: &Value) -> Value {
    unit(session, id).unwrap()["location"].clone()
}

fn damage(session: &Session, id: &Value) -> i64 {
    unit(session, id).unwrap()["damage"].as_i64().unwrap_or(0)
}

/// North at C4 also holds C3 after this, and South C1.
fn column(session: &mut Session) -> Option<()> {
    play_site(session, "land", "C4")?;
    pass(session, "spellbook")?;
    play_site(session, "land", "C1")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C3")?;
    Some(())
}

#[test]
fn every_site_moves_a_row_and_the_last_one_comes_around() {
    for (way, north, south, upper, lower) in [
        ("north", "C1", "C2", "C1", "C4"),
        ("south", "C3", "C4", "C3", "C2"),
    ] {
        scenario(
            &json!({"rows":rows()}),
            &LAND,
            &["rows", "plain", "plain", "rows", "plain", "plain"],
            |session| {
                column(session)?;
                let high = summon(session, "plain", "C4", None)?;
                let low = summon(session, "plain", "C3", None)?;
                act(session, |d| d["cardId"] == "rows")?;
                let ways: Vec<_> = session
                    .legal_actions()
                    .unwrap()
                    .iter()
                    .map(|action| action.descriptor["shotDirection"].clone())
                    .collect();
                assert_eq!(ways, ["north", "south"]);
                checkpoint(session);
                let (_, events) = act(session, |d| d["shotDirection"] == way)?;
                assert!(event(&events, "sites-shifted").is_some());
                let now = state(session);
                assert_eq!(now["players"]["north"]["avatar"]["location"], north);
                assert_eq!(now["players"]["south"]["avatar"]["location"], south);
                assert_eq!(place(session, &high), upper);
                assert_eq!(place(session, &low), lower);
                for cell in [north, south, lower] {
                    assert!(!now["realm"]["sites"][cell].is_null(), "{cell}");
                }
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn snow_starts_once_in_a_column_and_harms_where_it_stops() {
    for start in [Some("C4"), Some("C3"), None] {
        scenario(
            &json!({"snow":snow(),"big":minion(&json!({"defense":9}))}),
            &LAND,
            &["snow", "big", "plain", "snow", "big", "plain"],
            |session| {
                column(session)?;
                pass(session, "atlas")?;
                play_site(session, "land", "C2")?;
                pass(session, "spellbook")?;
                let behind = summon(session, "big", "C4", None)?;
                let near = summon(session, "plain", "C3", None)?;
                let avatar = state(session)["players"]["north"]["avatar"]["life"].clone();
                act(session, |d| d["cardId"] == "snow")?;
                // Two own sites and "no more of them".
                assert_eq!(session.legal_actions().unwrap().len(), 3);
                checkpoint(session);
                match start {
                    Some(cell) => act(session, |d| d["location"]["cell"] == cell)?,
                    None => act(session, |d| d["accept"] == false)?,
                };
                let now = state(session);
                match start {
                    Some("C4") => {
                        assert_eq!(place(session, &behind), "C1");
                        assert_eq!(damage(session, &behind), 3);
                        assert_eq!(now["players"]["north"]["avatar"]["location"], "C1");
                        assert_eq!(now["players"]["north"]["avatar"]["life"], 17);
                        assert_eq!(now["players"]["south"]["avatar"]["life"], 17);
                        assert!(unit(session, &near).is_none(), "three damage kills it");
                    }
                    Some(_) => {
                        assert_eq!(place(session, &behind), "C4");
                        assert_eq!(damage(session, &behind), 0);
                        assert!(unit(session, &near).is_none());
                        assert_eq!(now["players"]["north"]["avatar"]["life"], avatar);
                    }
                    None => {
                        assert_eq!(place(session, &near), "C3");
                        assert_eq!(now["players"]["south"]["avatar"]["life"], 20);
                    }
                }
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn the_ball_takes_everyone_along_and_counts_them() {
    scenario(
        &json!({"ball":ball(),"big":minion(&json!({"defense":9})),
            "sneak":minion(&json!({"stealth":true,"defense":9}))}),
        &LAND,
        &["ball", "big", "sneak", "ball", "big", "plain"],
        |session| {
            column(session)?;
            let big = summon(session, "big", "C4", None)?;
            let sneak = summon(session, "sneak", "C3", None)?;
            act(session, |d| d["cardId"] == "ball")?;
            checkpoint(session);
            act(session, |d| d["shotDirection"] == "south")?;
            assert_eq!(place(session, &big), "C3");
            assert_eq!(damage(session, &big), 2);
            assert_eq!(place(session, &sneak), "C3");
            assert_eq!(damage(session, &sneak), 2, "Stealth doesn't hide it");
            let now = state(session);
            assert_eq!(now["players"]["north"]["avatar"]["location"], "C4");
            assert_eq!(now["players"]["north"]["avatar"]["life"], 20);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_ball_that_cannot_leave_does_nothing() {
    scenario(
        &json!({"ball":ball(),"big":minion(&json!({"defense":9}))}),
        &LAND,
        &["ball", "big", "plain", "ball", "big", "plain"],
        |session| {
            column(session)?;
            let big = summon(session, "big", "C4", None)?;
            act(session, |d| d["cardId"] == "ball")?;
            act(session, |d| d["shotDirection"] == "east")?;
            assert_eq!(place(session, &big), "C4");
            assert_eq!(damage(session, &big), 0);
            Some(())
        },
    );
}

#[test]
fn what_doesnt_fit_is_refused_at_load() {
    for effects in [
        json!([{"op":"snowball"}]),
        json!([{"op":"shift-rows"}]),
        json!([{"op":"snowfall","amount":0}]),
        json!([{"op":"choose-direction","lengthways":true,"sideways":true},{"op":"shift-rows"}]),
    ] {
        let cards = json!({"bad":magic(&effects)});
        let game =
            Game::from_manifest_json(&manifest(1, &cards, &LAND, &["bad", "plain", "plain"]));
        assert!(game.is_err(), "{effects}");
    }
}
