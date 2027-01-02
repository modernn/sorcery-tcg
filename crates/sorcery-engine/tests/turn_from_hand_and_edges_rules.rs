//! A minion that turns into a card from the hand, and edges that nothing crosses. Every definition
//! is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, event, manifest, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn bear(cost: u8, earth: u8) -> Value {
    minion(
        &json!({"attack":4,"defense":4,"manaCost":cost,"subtypes":["Beast"],
        "turnsFromHand":{"subtypes":["Mortal"],
            "thresholds":{"air":0,"earth":earth,"fire":0,"water":0}}}),
    )
}

fn mortal(cost: u8, defense: u8) -> Value {
    minion(&json!({"manaCost":cost,"defense":defense,"subtypes":["Mortal"]}))
}

fn turns(session: &Session) -> Vec<Value> {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .filter(|action| action.descriptor["kind"] == "activate-program")
        .map(|action| action.descriptor.clone())
        .collect()
}

fn others() -> Value {
    json!({"plain":minion(&json!({"subtypes":["Beast"]}))})
}

#[test]
fn the_same_minion_goes_on_as_the_card_from_the_hand() {
    let scratch = spell(
        "magic",
        &json!({"effectProgram":{"effects":[{"op":"choose-direction","sideways":true},
            {"op":"damage-wave","amounts":[2,2,2,2,2]}]}}),
    );
    let cards = json!({"bear":bear(1, 1),"mortal":mortal(0, 3),"wave":scratch,
        "plain":others()["plain"]});
    scenario(
        &cards,
        &LAND,
        &["bear", "mortal", "wave", "bear", "mortal", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let man = summon(session, "mortal", "C4", None)?;
            act(session, |d| d["cardId"] == "wave")?;
            act(session, |d| d["shotDirection"] == "east")?;
            let offers = turns(session);
            if offers.is_empty() {
                return None;
            }
            assert!(offers.iter().all(|d| d["target"]["instanceId"] == man));
            let (_, events) = act(session, |d| d["kind"] == "activate-program")?;
            let turned = event(&events, "minion-turned").unwrap();
            assert_eq!(turned["formerCardId"], "mortal");
            assert_eq!(turned["manaPaid"], 1);
            let now = unit(session, &man).unwrap();
            assert_eq!(now["cardId"], "bear");
            assert_eq!(now["damage"], 2);
            assert_eq!(state(session)["players"]["north"]["mana"], 0);
            assert!(event(&events, "minion-summoned").is_none());
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn an_enemy_keeps_what_its_minion_becomes_and_a_dearer_one_is_free() {
    scenario(
        &json!({"bear":bear(1, 1),"mortal":mortal(2, 3),"plain":others()["plain"]}),
        &LAND,
        &["bear", "mortal", "plain", "bear", "mortal", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "spellbook")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            let man = summon(session, "mortal", "C4", None)?;
            assert_eq!(state(session)["players"]["north"]["mana"], 0);
            act(session, |d| d["kind"] == "end-turn")?;
            act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas")?;
            let mana = state(session)["players"]["south"]["mana"].clone();
            act(session, |d| d["kind"] == "activate-program")?;
            let now = unit(session, &man).unwrap();
            assert_eq!(
                (&now["cardId"], &now["controller"]),
                (&json!("bear"), &json!("north"))
            );
            assert_eq!(state(session)["players"]["south"]["mana"], mana);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn without_the_affinity_nothing_is_offered() {
    scenario(
        &json!({"bear":bear(1, 2),"mortal":mortal(0, 3),"plain":others()["plain"]}),
        &LAND,
        &["bear", "mortal", "plain", "bear", "mortal", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            summon(session, "mortal", "C4", None)?;
            assert!(turns(session).is_empty());
            Some(())
        },
    );
}

#[test]
fn sealed_edges_stop_a_walker_and_the_moving_rows() {
    let rows = spell(
        "magic",
        &json!({"effectProgram":{"effects":[
            {"op":"choose-direction","lengthways":true},{"op":"shift-rows"}]}}),
    );
    let cards = json!({"rows":rows,
        "walker":minion(&json!({"charge":true,"connectsTopBottom":true})),
        "warden":minion(&json!({"sealsRealmEdges":true}))});
    for sealed in [false, true] {
        scenario(
            &cards,
            &LAND,
            &["rows", "walker", "warden", "rows", "walker", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                pass(session, "spellbook")?;
                play_site(session, "land", "C1")?;
                pass(session, "spellbook")?;
                let walker = summon(session, "walker", "C4", None)?;
                if sealed {
                    summon(session, "warden", "C4", None)?;
                }
                let crosses = session.legal_actions().unwrap().iter().any(|action| {
                    let text = action.descriptor.to_string();
                    text.contains(walker.as_str().unwrap()) && text.contains("C1")
                });
                assert_eq!(crosses, !sealed);
                act(session, |d| d["cardId"] == "rows")?;
                act(session, |d| d["shotDirection"] == "north")?;
                let home = state(session)["players"]["north"]["avatar"]["location"].clone();
                assert_eq!(home, if sealed { "C4" } else { "C1" });
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn large_minions_it_could_turn_or_strand_are_refused() {
    let giant = |extra: &Value| {
        common::with(
            minion(&json!({"occupiesSquareArea":2,"subtypes":["Mortal"]})),
            extra,
        )
    };
    for (cards, loads) in [
        (json!({"bear":bear(1, 1),"giant":giant(&json!({}))}), false),
        (
            json!({"bear":minion(&json!({"sealsRealmEdges":true})),
                "giant":giant(&json!({"connectsTopBottom":true}))}),
            false,
        ),
        (
            json!({"bear":minion(&json!({"sealsRealmEdges":true})),"giant":giant(&json!({}))}),
            true,
        ),
    ] {
        let mut cards = cards;
        cards["plain"] = others()["plain"].clone();
        let game =
            Game::from_manifest_json(&manifest(1, &cards, &LAND, &["bear", "giant", "plain"]));
        assert_eq!(game.is_ok(), loads, "{:?}", game.err());
    }
}

#[test]
fn the_terrain_it_carries_follows_the_new_card() {
    let flood = json!({"staticProgram":{"effects":[{"op":"flood","site":"source"}]}});
    for floods_after in [false, true] {
        let (mut man, mut beast) = (mortal(0, 3), bear(1, 1));
        let wet = if floods_after { &mut beast } else { &mut man };
        *wet = common::with(wet.clone(), &flood);
        scenario(
            &json!({"bear":beast,"mortal":man,"plain":others()["plain"]}),
            &LAND,
            &["bear", "mortal", "plain", "bear", "mortal", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                summon(session, "mortal", "C4", None)?;
                act(session, |d| d["kind"] == "activate-program")?;
                let water = session
                    .public_view(sorcery_engine::contract::Seat::North)
                    .unwrap()["players"]["north"]["affinity"]["water"]
                    .as_u64();
                assert_eq!(water, Some(u64::from(floods_after)));
                checkpoint(session);
                Some(())
            },
        );
    }
}
