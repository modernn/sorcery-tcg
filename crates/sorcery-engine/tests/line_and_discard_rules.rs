//! Hits along a line, repeated pushes, hauls by projectile, and discards by choice. Every
//! definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, minion, pass, play_site, scenario, spell, state, summon, unit};
use serde_json::{Value, json};

const LAND: [&str; 6] = ["land"; 6];

fn step(what: &str) -> Value {
    json!({"op":"special","what":what})
}

#[test]
fn one_unit_at_every_square_ahead_is_hit() {
    let pick = json!({"op":"choose-unit","relation":"anywhere","only":"at-shot"});
    let hit = json!({"op":"damage","recipients":"chosen","amount":2});
    let gazer = minion(
        &json!({"charge":true,"activatedProgram":{"limit":"once-per-turn","program":{"effects":[
        {"op":"choose-direction"}, step("shot-ahead"), pick, hit, step("shot-ahead"), pick, hit,
        step("shot-ahead"), pick, hit]}}}),
    );
    let foe = minion(&json!({"attack":1,"defense":3}));
    scenario(
        &json!({"gazer":gazer, "foe":foe, "plain":minion(&json!({}))}),
        &LAND,
        &["gazer", "foe", "plain", "gazer", "foe", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let gazer = summon(session, "gazer", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let foe = summon(session, "foe", "C1", None)?;
            pass(session, "atlas")?;
            act(session, |d| {
                d["kind"] == "activate-program" && d["sourceInstanceId"] == gazer
            })?;
            act(session, |d| {
                d["kind"] == "choose-ability-direction" && d["shotDirection"] == "south"
            })?;
            checkpoint(session);
            act(session, |d| {
                d["kind"] == "choose-ability" && d["target"]["instanceId"] == foe
            })?;
            assert_eq!(unit(session, &foe)?["damage"], 2);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_projectile_reels_in_what_it_hits() {
    let angler = minion(
        &json!({"charge":true,"activatedProgram":{"cost":[{"cost":"tap"}],"program":{
        "effects":[{"op":"choose-direction"}, {"op":"projectile"}, step("haul-hit")]}}}),
    );
    scenario(
        &json!({"angler":angler, "foe":minion(&json!({"attack":9,"defense":9})),
            "plain":minion(&json!({}))}),
        &LAND,
        &["angler", "foe", "angler", "foe", "angler", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            let angler = summon(session, "angler", "C3", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C2")?;
            let foe = summon(session, "foe", "C2", None)?;
            pass(session, "atlas")?;
            act(session, |d| {
                d["kind"] == "activate-program" && d["sourceInstanceId"] == angler
            })?;
            act(session, |d| {
                d["kind"] == "choose-ability-direction" && d["shotDirection"] == "south"
            })?;
            assert_eq!(unit(session, &foe)?["location"], "C3");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn avatars_trade_their_minions_for_power() {
    let wish = spell(
        "magic",
        &json!({"effectProgram":{"effects":[step("sacrifice-all-for-power")]}}),
    );
    scenario(
        &json!({"wish":wish, "plain":minion(&json!({}))}),
        &LAND,
        &["wish", "plain", "plain", "wish", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let plain = summon(session, "plain", "C4", None)?;
            summon(session, "plain", "C4", None)?;
            act(session, |d| d["kind"] == "cast-magic")?;
            assert!(unit(session, &plain).is_none());
            let players = state(session)["players"].clone();
            assert_eq!(players["north"]["avatar"]["lastingPower"], 2);
            assert!(players["south"]["avatar"].get("lastingPower").is_none());
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn both_players_discard_what_they_like_least() {
    let choir = spell(
        "magic",
        &json!({"effectProgram":{"effects":[
            {"op":"choose-card","from":"hand","cards":{}}, step("hold-card"),
            {"op":"choose-card","from":"hand","cards":{},"byOpponent":true}, step("discard-both")]}}),
    );
    scenario(
        &json!({"choir":choir, "plain":minion(&json!({}))}),
        &LAND,
        &["choir", "plain", "plain", "choir", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            act(session, |d| d["kind"] == "cast-magic")?;
            act(session, |d| {
                d["kind"] == "choose-ability-card" && d["cardInstanceId"].is_string()
            })?;
            checkpoint(session);
            let dead = |seat: &str| {
                state(session)["players"][seat]["cemetery"]
                    .as_array()
                    .unwrap()
                    .len()
            };
            assert_eq!(dead("north") + dead("south"), 0);
            act(session, |d| d["kind"] == "choose-ability-card")?;
            let players = state(session)["players"].clone();
            assert_eq!(players["north"]["cemetery"].as_array()?.len(), 2);
            assert_eq!(players["south"]["cemetery"].as_array()?.len(), 1);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn enemies_here_can_be_pushed_away_one_by_one() {
    let dream = minion(
        &json!({"attack":5,"defense":5,"atEndOfControllerTurnProgram":{"effects":[
        {"op":"choose-unit","relation":"here","only":"enemy","optional":true},
        {"op":"push","recipients":"chosen"}, step("ask-again")]}}),
    );
    let walker = minion(&json!({"charge":true,"airborne":true}));
    scenario(
        &json!({"dream":dream, "walker":walker, "plain":minion(&json!({}))}),
        &LAND,
        &["dream", "walker", "dream", "walker", "dream", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            summon(session, "dream", "C3", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C2")?;
            let first = summon(session, "walker", "C2", None)?;
            act(session, |d| {
                d["kind"] == "move-and-attack"
                    && d["unitInstanceId"] == first
                    && d["to"]["cell"] == "C3"
                    && d["target"].is_null()
            })?;
            act(session, |d| d["kind"] == "decline-attack")?;
            pass(session, "atlas")?;
            act(session, |d| d["kind"] == "end-turn")?;
            checkpoint(session);
            act(session, |d| {
                d["kind"] == "choose-ability" && d["target"]["instanceId"] == first
            })?;
            act(session, |d| {
                d["kind"]
                    .as_str()
                    .is_some_and(|kind| kind.contains("location"))
                    && d.to_string().contains("C2")
            })?;
            assert_eq!(unit(session, &first)?["location"], "C2");
            checkpoint(session);
            Some(())
        },
    );
}
