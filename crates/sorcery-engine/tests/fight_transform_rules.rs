//! Fights a card orders, cards that turn into others, and mana paid on arrival. Synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, event, minion, pass, play_site, scenario, scenario_with_collection,
    spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn special(what: &str) -> Value {
    json!({"op":"special","what":what})
}

fn pick(session: &mut Session, id: &Value) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "choose-ability" && d["target"]["instanceId"] == *id
    })
    .map(|(_, events)| events)
}

fn free(session: &Session) -> bool {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .any(|action| action.descriptor["kind"] == "end-turn")
}

#[test]
fn two_others_at_one_place_fight_once_a_turn() {
    let choose = |only: Option<&str>| {
        let mut choice = json!({"op":"choose-unit","relation":"nearby","excludeSource":true,
            "optional":true});
        if let Some(only) = only {
            choice["only"] = json!(only);
        }
        choice
    };
    let liar = minion(
        &json!({"activatedProgram":{"limit":"once-per-turn","program":{"effects":[
        choose(None), special("hold-unit"), choose(Some("beside-held")), special("fight-held")]}}}),
    );
    let brute = minion(&json!({"attack":3,"defense":3}));
    scenario(
        &json!({"liar":liar, "brute":brute}),
        &LAND,
        &["liar", "brute", "plain", "liar", "brute", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let liar = summon(session, "liar", "C4", None)?;
            let brute = summon(session, "brute", "C4", None)?;
            let plain = summon(session, "plain", "C4", None)?;
            act(session, |d| {
                d["kind"] == "activate-program" && d["sourceInstanceId"] == liar
            })?;
            pick(session, &brute)?;
            checkpoint(session);
            assert!(pick(session, &brute).is_none() && pick(session, &liar).is_none());
            let events = pick(session, &plain)?;
            assert!(event(&events, "fight-started").is_some());
            assert!(unit(session, &plain).is_none());
            assert_eq!(unit(session, &brute)?["damage"], 1);
            assert!(free(session));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_mortal_becomes_a_token_and_stays_the_same_minion() {
    let shame = spell(
        "magic",
        &json!({"effectProgram":{"selection":{"kind":"unit","unitKind":"minion","relation":"anywhere",
            "subtype":"Mortal"},"effects":[
            {"op":"summon-token","token":"foot","count":1,"destination":"instead-of-target"}]}}),
    );
    let foot = minion(&json!({"attack":1,"defense":1,"token":true,"manaCost":null,
        "subtypes":["Mortal"]}));
    let knight = minion(
        &json!({"attack":5,"defense":5,"airborne":true,"subtypes":["Mortal"],
        "deathriteProgram":{"effects":[{"op":"heal","who":"controller","amount":1}]}}),
    );
    let sting = minion(&json!({"subtypes":["Beast"],"genesisProgram":{"effects":[
        {"op":"damage","amount":1,"recipients":{"query":{"area":{"realm":{}},"kind":"minion",
            "excludeSource":true}}}]}}));
    scenario(
        &json!({"shame":shame, "foot":foot, "knight":knight, "sting":sting,
            "plain":minion(&json!({"subtypes":["Beast"]}))}),
        &LAND,
        &["shame", "knight", "sting", "plain", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let knight = summon(session, "knight", "C4", None)?;
            act(session, |d| {
                d["kind"] == "cast-magic" && d["cardId"] == "shame"
            })?;
            let now = unit(session, &knight)?;
            assert_eq!(now["cardId"], "foot");
            checkpoint(session);
            summon(session, "sting", "C4", None)?;
            assert!(unit(session, &knight).is_none());
            // The token is gone for good.
            let buried = state(session)["players"]["north"]["cemetery"].clone();
            assert_eq!(buried.as_array().unwrap().len(), 1);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_site_is_warded_and_turns_into_another() {
    let bless = spell(
        "magic",
        &json!({"effectProgram":{"effects":[
            {"op":"choose-unit","relation":"anywhere","alliedOnly":true},
            special("ward-chosen-site"),
            {"op":"choose-card","from":"collection","cards":{"kind":"site","card":"holy"},"optional":true},
            special("transform-chosen-site")]}}),
    );
    let holy = json!({"cardType":"site","elements":["air"],"genesisGainMana":1});
    scenario_with_collection(
        &json!({"bless":bless, "holy":holy}),
        &LAND,
        &["bless", "plain", "bless", "plain", "bless", "plain"],
        &["holy"],
        |session| {
            play_site(session, "land", "C4")?;
            let before = state(session)["realm"]["sites"].clone();
            act(session, |d| {
                d["kind"] == "cast-magic" && d["cardId"] == "bless"
            })?;
            act(session, |d| d["kind"] == "choose-ability")?;
            let mana = state(session)["players"]["north"]["mana"].clone();
            act(session, |d| {
                d["kind"] == "choose-ability-card" && !d["cardInstanceId"].is_null()
            })?;
            let after = state(session);
            assert_eq!(after["players"]["north"]["mana"], mana, "nothing entered");
            let (old, new) = (before.to_string(), after["realm"]["sites"].to_string());
            assert!(old.contains("\"land\"") && !new.contains("\"land\""));
            assert!(
                new.contains("\"holy\"") && new.contains("\"warded\":true"),
                "{new}"
            );
            assert!(
                after["players"]["north"]["collection"]
                    .as_array()
                    .is_none_or(Vec::is_empty)
            );
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_mana_buys_a_lance_or_a_ward() {
    let forge = json!({"cardType":"site","elements":["earth"],"genesisProgram":{"effects":[
        {"op":"may","then":2}, special("pay-one"),
        {"op":"conjure-token","token":"lance","count":1,"destination":"source"}]}});
    let chapel = json!({"cardType":"site","elements":["earth"],"genesisProgram":{"effects":[
        {"op":"choose-unit","relation":"nearby","kind":"minion","alliedOnly":true,"optional":true},
        {"op":"may","then":3}, special("pay-one"), {"op":"tap","recipients":"chosen"},
        {"op":"give-ward","recipients":"chosen"}]}});
    let lance = spell(
        "artifact",
        &json!({"token":true,"manaCost":null,"bearerPowerBonus":1}),
    );
    scenario(
        &json!({"forge":forge, "chapel":chapel, "lance":lance}),
        &["forge", "chapel", "forge", "chapel", "land", "land"],
        &["plain"; 6],
        |session| {
            play_site(session, "forge", "C4")?;
            act(session, |d| {
                d["kind"] == "choose-ability-may" && d["accept"] == true
            })?;
            let now = state(session);
            assert_eq!(now["players"]["north"]["mana"], 0);
            assert_eq!(now["realm"]["artifacts"].as_array().unwrap().len(), 1);
            checkpoint(session);
            let plain = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "chapel", "C3")?;
            pick(session, &plain)?;
            act(session, |d| {
                d["kind"] == "choose-ability-may" && d["accept"] == true
            })?;
            let blessed = unit(session, &plain)?;
            assert_eq!(
                (&blessed["warded"], &blessed["tapped"]),
                (&json!(true), &json!(true))
            );
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn an_imp_sets_two_enemies_on_each_other() {
    let imp = minion(&json!({"summonToAnySite":true,"genesisProgram":{"effects":[
        {"op":"choose-unit","relation":"nearby","only":"enemy"}, special("hold-unit"),
        {"op":"choose-unit","relation":"nearby","only":"enemy-beside-held"}, special("fight-held")]}}));
    scenario(
        &json!({"imp":imp}),
        &LAND,
        &["imp", "plain", "plain", "imp", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let one = summon(session, "plain", "C1", None)?;
            let two = summon(session, "plain", "C1", None)?;
            pass(session, "atlas")?;
            summon(session, "imp", "C1", None)?;
            pick(session, &one)?;
            let _ = pick(session, &two);
            assert_eq!(unit(session, &one)?["damage"], 1);
            assert_eq!(unit(session, &two)?["damage"], 1);
            assert!(free(session));
            checkpoint(session);
            Some(())
        },
    );
}
