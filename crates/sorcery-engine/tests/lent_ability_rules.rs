//! Abilities a card gives to units near it. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, event, minion, play_site, scenario, spell, state, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn artifact(subtype: &str, extra: &Value) -> Value {
    let mut card = json!({"cardType":"artifact","elements":["earth"],"manaCost":0,
        "subtypes":[subtype],"thresholds":{"air":0,"earth":0,"fire":0,"water":0}});
    for (key, value) in extra.as_object().unwrap() {
        card[key] = value.clone();
    }
    card
}

fn carry(session: &mut Session, card: &str, bearer: &Value) -> Option<Value> {
    act(session, |d| {
        d["kind"] == "cast-artifact" && d["cardId"] == card && d["bearer"]["instanceId"] == *bearer
    })?;
    state(session)["realm"]["artifacts"]
        .as_array()?
        .iter()
        .find(|artifact| artifact["cardId"] == card)
        .map(|artifact| artifact["instanceId"].clone())
}

fn use_lent(session: &mut Session, user: &Value) -> Option<common::Events> {
    act(session, |d| {
        d["kind"] == "activate-program" && d["userInstanceId"] == *user
    })
    .map(|(_, events)| events)
}

fn mana(session: &Session) -> u64 {
    state(session)["players"]["north"]["mana"].as_u64().unwrap()
}

#[test]
fn a_thrown_weapon_goes_to_its_victim() {
    let spear = artifact(
        "Weapon",
        &json!({"lentProgram":{"to":"bearer","program":{
            "selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
            "effects":[{"op":"special","what":"throw-lender"}]}}}),
    );
    scenario(
        &json!({"spear":spear, "plain":minion(&json!({"charge":true})),
            "prey":minion(&json!({"defense":2}))}),
        &LAND,
        &["spear", "plain", "prey", "spear", "plain", "prey"],
        |session| {
            play_site(session, "land", "C4")?;
            let thrower = summon(session, "plain", "C4", None)?;
            let prey = summon(session, "prey", "C4", None)?;
            assert!(use_lent(session, &thrower).is_none());
            let spear = carry(session, "spear", &thrower)?;
            assert!(use_lent(session, &prey).is_none());
            checkpoint(session);
            act(session, |d| {
                d["kind"] == "activate-program"
                    && d["userInstanceId"] == thrower
                    && d["target"]["instanceId"] == prey
            })?;
            assert!(unit(session, &prey).is_none());
            assert_eq!(unit(session, &thrower)?["tapped"], true);
            let lying = state(session)["realm"]["artifacts"]
                .as_array()?
                .iter()
                .find(|artifact| artifact["instanceId"] == spear)?
                .clone();
            assert_eq!(lying["location"], "C4", "{lying}");
            assert!(use_lent(session, &thrower).is_none());
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn the_bearer_pays_for_what_it_reads() {
    let scroll = artifact(
        "Document",
        &json!({"lentProgram":{"to":"bearer","program":{
            "effects":[{"op":"special","what":"draw-shown-for-pain"}]}}}),
    );
    let reader = minion(&json!({"charge":true,"attack":9,"defense":9}));
    scenario(
        &json!({"scroll":scroll, "plain":minion(&json!({})), "reader":reader, "dear":minion(&json!({"manaCost":4}))}),
        &LAND,
        &["scroll", "reader", "dear", "dear", "dear", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let reader = summon(session, "reader", "C4", None)?;
            carry(session, "scroll", &reader)?;
            let events = use_lent(session, &reader)?;
            let shown = event(&events, "top-spell-revealed")?;
            if shown["cardId"] != "dear" {
                return None;
            }
            assert_eq!(unit(session, &reader)?["damage"], 4);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn an_engine_breaks_a_wall_beside_whoever_works_it() {
    let ram = artifact(
        "Device",
        &json!({"cannotBeCarried":true,"lentProgram":{"to":"here","program":{"effects":[
            {"op":"choose-card","from":"walls-and-monuments-beside","cards":{}},
            {"op":"special","what":"destroy-chosen-card"}]}}}),
    );
    let wall = artifact(
        "Monument",
        &json!({"cannotBeCarried":true,"bearerPowerBonus":1}),
    );
    scenario(
        &json!({"ram":ram, "wall":wall, "plain":minion(&json!({"charge":true,"subtypes":["Mortal"]}))}),
        &LAND,
        &["ram", "wall", "plain", "plain", "ram", "wall"],
        |session| {
            play_site(session, "land", "C4")?;
            let worker = summon(session, "plain", "C4", None)?;
            act(session, |d| {
                d["kind"] == "cast-artifact" && d["cardId"] == "wall"
            })?;
            act(session, |d| {
                d["kind"] == "cast-artifact" && d["cardId"] == "ram"
            })?;
            checkpoint(session);
            let events = use_lent(session, &worker)?;
            assert!(event(&events, "artifact-destroyed").is_some(), "{events:?}");
            assert_eq!(state(session)["realm"]["artifacts"].as_array()?.len(), 1);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn every_minion_in_the_area_can_bring_mana() {
    let home = spell(
        "aura",
        &json!({"lentProgram":{"to":"minions-in-area","program":{"effects":[
            {"op":"special","what":"gain-one-mana"}]}}}),
    );
    scenario(
        &json!({"home":home, "plain":minion(&json!({"charge":true}))}),
        &LAND,
        &["home", "plain", "plain", "home", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let worker = summon(session, "plain", "C4", None)?;
            let before = mana(session);
            act(session, |d| {
                d["kind"] == "cast-aura" && d.to_string().contains("C4")
            })?;
            use_lent(session, &worker)?;
            assert_eq!(mana(session), before + 1);
            assert!(use_lent(session, &worker).is_none());
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_lucky_roll_banishes_the_one_who_knows() {
    let salmon = minion(
        &json!({"attack":0,"defense":1,"lentProgram":{"to":"others-at-site",
        "program":{"effects":[{"op":"special","what":"roll-for-spells"}]}}}),
    );
    scenario(
        &json!({"salmon":salmon, "plain":minion(&json!({"charge":true}))}),
        &LAND,
        &["salmon", "plain", "salmon", "plain", "salmon", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let fish = summon(session, "salmon", "C4", None)?;
            let angler = summon(session, "plain", "C4", None)?;
            assert!(use_lent(session, &fish).is_none());
            let events = use_lent(session, &angler)?;
            let rolled = event(&events, "die-rolled")?["result"].as_u64()?;
            assert_eq!(unit(session, &fish).is_none(), rolled >= 14);
            checkpoint(session);
            (rolled >= 14).then_some(())
        },
    );
}

#[test]
fn a_site_lets_one_kind_of_ally_shoot() {
    let city = json!({"cardType":"site","elements":["air"],"lentProgram":{"to":"allies-at-site",
        "subtype":"Faerie","program":{"effects":[{"op":"choose-direction"},
            {"op":"projectile","amount":1}]}}});
    scenario(
        &json!({"city":city, "fae":minion(&json!({"charge":true,"subtypes":["Faerie"]})),
            "plain":minion(&json!({"charge":true,"subtypes":["Mortal"]}))}),
        &["city", "land", "city", "land", "city", "land"],
        &["fae", "plain", "fae", "plain", "fae", "plain"],
        |session| {
            play_site(session, "city", "C4")?;
            let fae = summon(session, "fae", "C4", None)?;
            let other = summon(session, "plain", "C4", None)?;
            assert!(use_lent(session, &other).is_none());
            use_lent(session, &fae)?;
            checkpoint(session);
            let (_, events) = act(session, |d| {
                d["kind"] == "choose-ability-direction" && d["shotDirection"] == "south"
            })?;
            assert!(event(&events, "projectile-shot").is_some());
            assert_eq!(unit(session, &fae)?["tapped"], true);
            checkpoint(session);
            Some(())
        },
    );
}
