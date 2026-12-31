//! `prevent-damage` as a continuous effect in whole games. The site part is covered beside the
//! damage code. Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, minion, pass, play_site, scenario, spell, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn damage(session: &Session, id: &Value) -> Option<u64> {
    unit(session, id)?["damage"].as_u64()
}

fn bolt(session: &mut Session, id: &Value) -> Option<()> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["target"]["instanceId"] == *id
    })
    .map(|_| ())
}

#[test]
fn only_the_first_damage_of_a_turn_is_prevented_and_the_next_turn_starts_fresh() {
    let cards = json!({
        "guarded":minion(&json!({"defense":9,"staticProgram":{"effects":[
            {"op":"prevent-damage","recipients":"self","limit":"first-each-turn"}]}})),
        "bolt":spell("magic", &json!({"effectProgram":{
            "selection":{"kind":"unit","unitKind":"minion","relation":"nearby"},
            "effects":[{"op":"damage","recipients":"target","amount":2}]}})),
    });
    let spells = ["guarded", "bolt", "bolt", "bolt", "plain"];
    scenario(&cards, &LAND, &spells, |session| {
        play_site(session, "land", "C4")?;
        let id = summon(session, "guarded", "C4", None)?;
        bolt(session, &id)?;
        assert_eq!(damage(session, &id), Some(0));
        checkpoint(session);
        bolt(session, &id)?;
        assert_eq!(damage(session, &id), Some(2), "the second time counts");
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "spellbook")?;
        assert_eq!(damage(session, &id), Some(0), "healed at the turn's end");
        bolt(session, &id)?;
        assert_eq!(damage(session, &id), Some(0), "a new turn");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_site_of_the_named_subtype_deals_it_nothing() {
    let scorch = json!({"selection":{"kind":"site","relation":"nearby"},"effects":[
        {"op":"damage","amount":1,"recipients":{"query":{"area":"location","kind":"minion"}}}]});
    let burning = |subtypes: Value| json!({"cardType":"site","elements":["fire"],"subtypes":subtypes,"genesisProgram":scorch});
    let guarded = minion(&json!({"staticProgram":{"effects":[
        {"op":"prevent-damage","recipients":"self","from":{"site":{"subtype":"Desert"}}}]}}));
    let cards = json!({
        "guarded":guarded,
        "land":{"cardType":"site","elements":["earth"],"subtypes":[]},
        "desert":burning(json!(["Desert"])),
        "volcano":burning(json!([])),
    });
    let atlas = ["land", "desert", "volcano", "land", "desert", "volcano"];
    for (card, expected) in [("desert", 0), ("volcano", 1)] {
        scenario(&cards, &atlas, &["guarded", "plain", "plain"], |session| {
            play_site(session, "land", "C4")?;
            let guarded = summon(session, "guarded", "C4", None)?;
            let plain = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, card, "C3")?;
            act(session, |d| d.to_string().contains("\"C4\""))?;
            if damage(session, &plain)? == 0 {
                return None;
            }
            assert_eq!(damage(session, &guarded), Some(expected), "{card}");
            checkpoint(session);
            Some(())
        });
    }
}
