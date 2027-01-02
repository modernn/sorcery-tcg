//! Steps in programs that had no such step before, damage to one's own site, and mana and
//! thresholds from cards that are no sites. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, event, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn near(extra: &Value) -> Value {
    common::with(
        json!({"area":"source","relation":"nearby","kind":"minion"}),
        extra,
    )
}

fn life(session: &Session, seat: &str) -> u64 {
    state(session)["players"][seat]["avatar"]["life"]
        .as_u64()
        .unwrap()
}

fn mana(session: &Session, seat: &str) -> u64 {
    state(session)["players"][seat]["mana"].as_u64().unwrap()
}

/// C4 for North, C1 for South, North to play again.
fn opening(session: &mut Session) -> Option<()> {
    play_site(session, "land", "C4")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C1")?;
    pass(session, "atlas").map(|_| ())
}

/// A spell that destroys a minion anywhere.
fn axe() -> Value {
    spell(
        "magic",
        &json!({"effectProgram":{"selection":{"kind":"unit","relation":"anywhere","unitKind":"minion"},
            "effects":[{"op":"destroy","recipients":"target"}]}}),
    )
}

fn cut(session: &mut Session, id: &Value) -> Option<common::Events> {
    act(session, |d| {
        d["cardId"] == "axe" && d.to_string().contains(id.as_str().unwrap())
    })
    .map(|(_, events)| events)
}

#[test]
fn a_dying_minion_wards_an_ally() {
    let cards = json!({"axe":axe(),"martyr":minion(&json!({"deathriteProgram":{"effects":[
        {"op":"choose-unit","relation":"anywhere","kind":"minion","alliedOnly":true},
        {"op":"give-ward","recipients":"chosen"}]}}))});
    scenario(
        &cards,
        &LAND,
        &["axe", "martyr", "plain", "axe", "martyr", "plain"],
        |session| {
            opening(session)?;
            let martyr = summon(session, "martyr", "C4", None)?;
            let friend = summon(session, "plain", "C4", None)?;
            cut(session, &martyr)?;
            checkpoint(session);
            if unit(session, &friend)?["warded"] != json!(true) {
                act(session, |d| {
                    d.to_string().contains(friend.as_str().unwrap())
                })?;
            }
            assert_eq!(unit(session, &friend)?["warded"], true);
            assert!(unit(session, &martyr).is_none());
            Some(())
        },
    );
}

#[test]
fn a_dying_minion_may_ward_its_site() {
    for accept in [true, false] {
        let cards = json!({"axe":axe(),"stag":minion(&json!({"deathriteProgram":{"effects":[
            {"op":"may","then":1},{"op":"ward-source-site"}]}}))});
        scenario(
            &cards,
            &LAND,
            &["axe", "stag", "plain", "axe", "stag", "plain"],
            |session| {
                opening(session)?;
                let stag = summon(session, "stag", "C4", None)?;
                cut(session, &stag)?;
                checkpoint(session);
                act(session, |d| {
                    d["kind"] == "choose-ability-may" && d["accept"] == accept
                })?;
                let site = state(session)["realm"]["sites"].to_string();
                assert_eq!(site.contains("\"warded\":true"), accept);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_site_taps_and_hides_by_type_as_it_enters() {
    let cards = json!({
        "wood":{"cardType":"site","elements":["earth"],"genesisProgram":{"effects":[
            {"op":"tap","recipients":{"query":near(&json!({"subtype":"Mortal"}))}},
            {"op":"give-stealth","recipients":{"query":near(&json!({"subtype":"Beast"}))}}]}},
        "knight":minion(&json!({"subtypes":["Mortal"]})),
        "wolf":minion(&json!({"subtypes":["Beast"]}))});
    scenario(
        &cards,
        &["wood", "land", "land", "wood", "land", "land"],
        &["knight", "wolf", "plain", "knight", "wolf", "plain"],
        |session| {
            opening(session)?;
            let knight = summon(session, "knight", "C4", None)?;
            let wolf = summon(session, "wolf", "C4", None)?;
            play_site(session, "wood", "C3")?;
            assert_eq!(unit(session, &knight)?["tapped"], true);
            assert_eq!(unit(session, &wolf)?["tapped"], false);
            assert_eq!(unit(session, &wolf)?["stealthed"], true);
            assert_eq!(unit(session, &knight)?["stealthed"], false);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_site_costs_the_enemy_life_for_each_of_their_sites_near() {
    let cards = json!({"well":{"cardType":"site","elements":["water"],"genesisProgram":{"effects":[
        {"op":"lose-life","who":"opponent","amount":{"sites":{"area":"near-source","controller":"allied"}}}]}}});
    scenario(
        &cards,
        &["well", "land", "land", "well", "land", "land"],
        &["plain"; 6],
        |session| {
            opening(session)?;
            play_site(session, "land", "C3")?;
            pass(session, "atlas")?;
            // C3 alone is near C2 and not South's.
            play_site(session, "well", "C2")?;
            assert_eq!((life(session, "north"), life(session, "south")), (19, 20));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_minion_damages_the_site_it_is_at_as_its_turn_ends() {
    let cards = json!({"larva":minion(&json!({"burrowing":true,"atEndOfControllerTurnProgram":{"effects":[
        {"op":"damage-source-site","amount":2}]}}))});
    for (cell, region, north, south) in [
        ("C4", None, 18, 20),
        ("C1", None, 20, 18),
        ("C1", Some("underground"), 20, 18),
    ] {
        scenario(
            &cards,
            &LAND,
            &["larva", "plain", "larva", "plain", "larva", "plain"],
            |session| {
                opening(session)?;
                summon(session, "larva", cell, region)?;
                pass(session, "atlas")?;
                assert_eq!(life(session, "north"), north);
                assert_eq!(life(session, "south"), south);
                checkpoint(session);
                // Nothing happens as the other player's turn ends.
                pass(session, "atlas")?;
                assert_eq!(life(session, "north") + life(session, "south"), 38);
                Some(())
            },
        );
    }
}

#[test]
fn a_carried_core_gives_its_bearers_side_mana_and_a_threshold() {
    let cards = json!({
        "core":spell("artifact", &json!({"staticProgram":{"effects":[
            {"op":"provide","mana":1,"elements":["fire"]}]}})),
        "flame":spell("minion", &json!({"attack":1,"defense":1,"summonToAnySite":true,"manaCost":2,
            "thresholds":{"air":0,"earth":0,"fire":1,"water":0}}))});
    scenario(
        &cards,
        &LAND,
        &["core", "flame", "plain", "core", "flame", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let bearer = summon(session, "plain", "C4", None)?;
            assert_eq!(mana(session, "north"), 1);
            act(session, |d| {
                d["kind"] == "cast-artifact"
                    && d["cardId"] == "core"
                    && d.to_string().contains(bearer.as_str().unwrap())
            })?;
            assert_eq!(mana(session, "north"), 2);
            checkpoint(session);
            summon(session, "flame", "C4", None)?;
            assert_eq!(mana(session, "north"), 0);
            // Dropped, nobody has it. What was spent stays spent.
            act(session, |d| d["kind"].to_string().contains("drop"))?;
            assert_eq!(mana(session, "north"), 0);
            act(session, |d| d["kind"].to_string().contains("pick-up"));
            assert_eq!(mana(session, "north"), 0);
            pass(session, "atlas")?;
            assert_eq!(mana(session, "north"), 0);
            assert_eq!(mana(session, "south"), 0);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_bloom_provides_for_one_turn() {
    let cards = json!({
        "bloom":{"cardType":"site","elements":["earth"],"genesisProgram":{"effects":[
            {"op":"provide-affinity","elements":["fire","water"]}]}},
        "steam":spell("minion", &json!({"attack":1,"defense":1,"summonToAnySite":true,
            "thresholds":{"air":0,"earth":1,"fire":1,"water":1}}))});
    scenario(
        &cards,
        &["bloom", "land", "land", "bloom", "land", "land"],
        &["steam", "steam", "plain", "steam", "steam", "plain"],
        |session| {
            let events = play_site(session, "bloom", "C4")?;
            assert!(event(&events, "affinity-provided").is_some());
            checkpoint(session);
            let castable = |session: &Session| {
                session
                    .legal_actions()
                    .unwrap()
                    .iter()
                    .any(|action| action.descriptor["cardId"] == "steam")
            };
            assert!(castable(session));
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            state(session)["players"]["north"]["hand"]
                .to_string()
                .contains("steam")
                .then_some(())?;
            assert!(!castable(session));
            Some(())
        },
    );
}

#[test]
fn a_tapped_target_misses_its_next_untap() {
    let cards = json!({"singer":minion(&json!({"charge":true,"activatedProgram":{
        "limit":"once-per-turn","cost":[],"program":{
            "selection":{"kind":"unit","relation":"nearby","unitKind":"minion","controller":"enemy"},
            "effects":[{"op":"tap","recipients":"target"},{"op":"skip-next-untap","recipients":"target"}]}}}))});
    scenario(
        &cards,
        &LAND,
        &["singer", "plain", "plain", "singer", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let foe = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            let singer = summon(session, "singer", "C4", None)?;
            act(session, |d| {
                d["kind"].to_string().contains("activate")
                    && d.to_string().contains(singer.as_str().unwrap())
                    && d.to_string().contains(foe.as_str().unwrap())
            })?;
            assert_eq!(unit(session, &foe)?["tapped"], true);
            pass(session, "atlas")?;
            assert_eq!(unit(session, &foe)?["tapped"], true);
            checkpoint(session);
            pass(session, "atlas")?;
            pass(session, "atlas")?;
            assert_eq!(unit(session, &foe)?["tapped"], false);
            Some(())
        },
    );
}

#[test]
fn a_dying_minion_strikes_every_enemy_near() {
    let cards = json!({"axe":axe(),"knight":minion(&json!({"attack":3,"deathriteProgram":{"effects":[
        {"op":"strike","striker":"source","recipients":{"query":{"area":"source","relation":"nearby","controller":"enemy"}}}]}}))});
    scenario(
        &cards,
        &LAND,
        &["axe", "knight", "plain", "axe", "knight", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let knight = summon(session, "knight", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let near = summon(session, "plain", "C4", None)?;
            let far = summon(session, "plain", "C1", None).or_else(|| None);
            cut(session, &knight)?;
            assert!(unit(session, &knight).is_none());
            assert!(unit(session, &near).is_none());
            if let Some(far) = far {
                assert!(unit(session, &far).is_some());
            }
            checkpoint(session);
            Some(())
        },
    );
}
