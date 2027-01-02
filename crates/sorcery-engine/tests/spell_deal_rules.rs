//! Spells that cost less, nothing, or life for a turn. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, avatar, checkpoint, minion, pass, play_site, scenario, spell, state, summon};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn mana(session: &Session) -> u64 {
    state(session)["players"]["north"]["mana"].as_u64().unwrap()
}

#[test]
fn the_first_knight_of_each_turn_costs_one_less() {
    let knight = minion(&json!({"manaCost":1,"subtypes":["Knight"]}));
    let dame = minion(&json!({"manaCost":1,"subtypes":["Mortal"],"nameWords":["Dame"]}));
    scenario(
        &json!({"knight":knight, "dame":dame, "plain":minion(&json!({"subtypes":["Beast"]})),
            "avatar":avatar(&json!({"staticProgram":{"effects":[
                {"op":"special","what":"first-knight-cheaper"}]}}))}),
        &LAND,
        &["knight", "dame", "dame", "knight", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            summon(session, "dame", "C4", None)?;
            assert_eq!(mana(session), 1);
            checkpoint(session);
            summon(session, "knight", "C4", None)?;
            assert_eq!(mana(session), 0);
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "spellbook")?;
            let card = ["knight", "dame"]
                .into_iter()
                .find_map(|card| summon(session, card, "C4", None))?;
            assert!(card.is_string());
            assert_eq!(mana(session), 1);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn life_pays_for_one_spell() {
    let blood = spell(
        "magic",
        &json!({"effectProgram":{"effects":[{"op":"special","what":"life-pays-next-spell"}]}}),
    );
    scenario(
        &json!({"blood":blood, "giant":minion(&json!({"manaCost":6}))}),
        &LAND,
        &["blood", "giant", "giant", "blood", "giant", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            assert!(summon(session, "giant", "C4", None).is_none());
            act(session, |d| {
                d["kind"] == "cast-magic" && d["cardId"] == "blood"
            })?;
            checkpoint(session);
            summon(session, "giant", "C4", None)?;
            let player: Value = state(session)["players"]["north"].clone();
            assert_eq!(
                (&player["avatar"]["life"], &player["mana"]),
                (&json!(14), &json!(1))
            );
            assert!(summon(session, "giant", "C4", None).is_none());
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_dragon_comes_free_to_its_host() {
    let host = minion(
        &json!({"charge":true,"subtypes":["Mortal"],"activatedProgram":{"cost":[{"cost":"tap"}],
        "program":{"effects":[{"op":"special","what":"host-next-dragon"}]}}}),
    );
    let dragon = minion(&json!({"manaCost":9,"subtypes":["Dragon"]}));
    scenario(
        &json!({"host":host, "dragon":dragon, "plain":minion(&json!({"subtypes":["Mortal"]}))}),
        &LAND,
        &["host", "dragon", "dragon", "host", "dragon", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            summon(session, "host", "C4", None)?;
            assert!(summon(session, "dragon", "C4", None).is_none());
            act(session, |d| d["kind"] == "activate-program")?;
            checkpoint(session);
            summon(session, "dragon", "C4", None)?;
            assert!(summon(session, "dragon", "C4", None).is_none());
            checkpoint(session);
            Some(())
        },
    );
}
