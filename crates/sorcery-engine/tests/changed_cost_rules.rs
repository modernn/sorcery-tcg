//! What a spell costs when a card in the realm or an earlier ability changes it, and sites that
//! serve both players. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, minion, pass, play_site, scenario, spell, state, summon};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

fn site(effects: &Value) -> Value {
    json!({"cardType":"site","elements":["earth"],"staticProgram":{"effects":effects}})
}

fn priced(cost: u8, extra: &Value) -> Value {
    minion(&common::with(json!({"manaCost":cost}), extra))
}

fn mana(session: &Session, seat: &str) -> u64 {
    state(session)["players"][seat]["mana"].as_u64().unwrap()
}

/// The cells where the card can be summoned now.
fn castable(session: &Session, card: &str) -> Vec<String> {
    let mut cells: Vec<_> = session
        .legal_actions()
        .unwrap()
        .iter()
        .map(|action| &action.descriptor)
        .filter(|d| d["cardId"] == card && d["cell"].is_string())
        .map(|d| d["cell"].as_str().unwrap().to_owned())
        .collect();
    cells.sort_unstable();
    cells.dedup();
    cells
}

/// C4 and C3 for North, C1 for South, North to play with two mana.
fn two_sites(session: &mut Session, c4: &str) -> Option<()> {
    play_site(session, c4, "C4")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C1")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C3").map(|_| ())
}

#[test]
fn a_rarity_is_cheaper_at_one_site() {
    let cards = json!({
        "plain":minion(&json!({"rarity":"exceptional"})),
        "town":site(&json!([{"op":"change-costs","cards":{"kind":"minion","rarity":"elite"},
            "less":1,"to":"source"}])),
        "lord":priced(3, &json!({"rarity":"elite"})),
        "serf":priced(3, &json!({"rarity":"exceptional"}))});
    scenario(
        &cards,
        &["town", "land", "land", "town", "land", "land"],
        &["lord", "serf", "plain", "lord", "serf", "plain"],
        |session| {
            two_sites(session, "town")?;
            let hand = state(session)["players"]["north"]["hand"].to_string();
            (hand.contains("lord") && hand.contains("serf")).then_some(())?;
            assert_eq!(castable(session, "lord"), ["C4"]);
            assert!(castable(session, "serf").is_empty());
            summon(session, "lord", "C4", None)?;
            assert_eq!(mana(session, "north"), 0);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_rarity_costs_more_everywhere_for_everyone() {
    let cards = json!({
        "plain":minion(&json!({"rarity":"exceptional"})),
        "court":site(&json!([{"op":"change-costs","cards":{"kind":"spell","rarity":"elite"},"more":1}])),
        "lord":priced(1, &json!({"rarity":"elite"})),
        "scroll":spell("magic", &json!({"manaCost":1,"rarity":"elite","effectProgram":{"effects":[
            {"op":"heal","who":"controller","amount":1}]}}))});
    scenario(
        &cards,
        &["court", "land", "land", "court", "land", "land"],
        &["lord", "scroll", "plain", "lord", "scroll", "plain"],
        |session| {
            play_site(session, "court", "C4")?;
            assert!(castable(session, "lord").is_empty());
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            assert!(castable(session, "lord").is_empty());
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            act(session, |d| d["cardId"] == "scroll")?;
            assert_eq!(mana(session, "north"), 0);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn the_opponents_next_turn_is_dearer() {
    let cards = json!({
        "taxman":minion(&json!({"genesisProgram":{"effects":[
            {"op":"raise-costs-next-turn","amount":1}]}})),
        "serf":priced(1, &json!({}))});
    scenario(
        &cards,
        &["land"; 6],
        &["taxman", "serf", "serf", "taxman", "serf", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            summon(session, "taxman", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            assert!(castable(session, "serf").is_empty());
            checkpoint(session);
            pass(session, "atlas")?;
            // North pays the printed cost, and so does South a turn later.
            assert!(!castable(session, "serf").is_empty());
            pass(session, "atlas")?;
            assert!(!castable(session, "serf").is_empty());
            Some(())
        },
    );
}

#[test]
fn a_site_provides_for_both_players() {
    let cards = json!({"isle":site(&json!([
            {"op":"provide","mana":1,"elements":["earth"],"opponent":true}])),
        "sea":{"cardType":"site","elements":["water"]},
        "golem":spell("minion", &json!({"attack":1,"defense":1,"summonToAnySite":true,"manaCost":2,
            "thresholds":{"air":0,"earth":1,"fire":0,"water":0}}))});
    scenario(
        &cards,
        &["isle", "sea", "sea", "isle", "sea", "land"],
        &["golem", "golem", "plain", "golem", "golem", "plain"],
        |session| {
            play_site(session, "isle", "C4")?;
            assert_eq!(mana(session, "north"), 1);
            pass(session, "atlas")?;
            assert_eq!(mana(session, "south"), 1);
            play_site(session, "sea", "C1")?;
            assert_eq!(mana(session, "south"), 2);
            summon(session, "golem", "C1", None)?;
            assert_eq!(mana(session, "south"), 0);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn mana_for_each_enemy_avatar_near() {
    let cards = json!({"wife":minion(&json!({"staticProgram":{"effects":[
        {"op":"provide","mana":2,"per":{"count":{"area":"source","relation":"nearby",
            "kind":"avatar","controller":"enemy"}}}]}}))});
    for (cell, expected) in [("C1", 4), ("C4", 2)] {
        scenario(
            &cards,
            &["land"; 6],
            &["wife", "plain", "wife", "plain", "wife", "plain"],
            |session| {
                two_sites(session, "land")?;
                summon(session, "wife", cell, None)?;
                assert_eq!(mana(session, "north"), expected);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_site_entering_where_it_is_silenced_does_nothing() {
    let cards = json!({
        "stack":site(&json!([{"op":"suppress-site","sites":"others-near-source","how":"silenced"}])),
        "well":{"cardType":"site","elements":["water"],"genesisProgram":{"effects":[
            {"op":"heal","who":"controller","amount":1}]}}});
    scenario(
        &cards,
        &["stack", "land", "well", "stack", "land", "well"],
        &["plain"; 6],
        |session| {
            play_site(session, "stack", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            let events = play_site(session, "well", "C3")?;
            assert!(!format!("{events:?}").contains("heal"));
            checkpoint(session);
            Some(())
        },
    );
}
