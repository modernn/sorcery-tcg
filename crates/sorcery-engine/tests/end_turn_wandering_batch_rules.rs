//! The wandering Aura is one trigger of the ordered end-of-turn batch, beside authored programs
//! and other such Auras. Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, event, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn wander() -> Value {
    spell(
        "aura",
        &json!({"atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent":3}),
    )
}

/// At the end of its controller's turn: one damage to each other minion here, then a site draw.
fn legion(defense: u8) -> Value {
    minion(
        &json!({"defense":defense,"atEndOfControllerTurnProgram":{"effects":[
        {"op":"damage","amount":1,"recipients":{"query":
            {"area":"source","kind":"minion","excludeSource":true}}},
        {"op":"draw","zone":"atlas","count":1}]}}),
    )
}

fn cast(session: &mut Session, cell: &str) -> Option<Value> {
    act(session, |d| {
        d["kind"] == "cast-aura" && d["cells"] == json!([cell])
    })
    .map(|(d, _)| d["cardInstanceId"].clone())
}

fn end(session: &mut Session) -> Option<Events> {
    act(session, |d| d["kind"] == "end-turn").map(|(_, events)| events)
}

fn order(session: &mut Session, source: &Value) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "order-triggers" && d["sourceInstanceId"] == *source
    })
    .map(|(_, events)| events)
}

fn wander_to(session: &mut Session, cell: &str) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "resolve-end-turn-aura-move" && d["cells"] == json!([cell])
    })
    .map(|(_, events)| events)
}

/// North has C4 and C3 and it is North's second turn.
fn two_sites(session: &mut Session) -> Option<()> {
    play_site(session, "land", "C4")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C1")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C3").map(|_| ())
}

#[test]
fn its_controller_orders_it_with_an_authored_program() {
    let cards = json!({"wander":wander(), "legion":legion(9)});
    for aura_first in [true, false] {
        scenario(&cards, &LAND, &["wander", "legion", "plain"], |session| {
            two_sites(session)?;
            let legion = summon(session, "legion", "C4", None)?;
            let aura = cast(session, "C4")?;
            end(session)?;
            assert_eq!(state(session)["phase"], "trigger-order");
            checkpoint(session);
            let events = order(session, if aura_first { &aura } else { &legion })?;
            assert!(event(&events, "aura-end-turn-triggered").is_some());
            assert_eq!(event(&events, "site-drawn").is_some(), !aura_first);
            assert_eq!(state(session)["phase"], "end-turn-aura");
            checkpoint(session);
            let events = wander_to(session, "C3")?;
            assert_eq!(event(&events, "site-drawn").is_some(), aura_first);
            assert!(event(&events, "turn-ended").is_some());
            let after = state(session);
            assert_eq!(after["phase"], "draw");
            assert_eq!(after["activeSeat"], "south");
            assert_eq!(after["realm"]["auras"][0]["cells"], json!(["C3"]));
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn a_program_whose_source_burned_first_is_ignored() {
    let cards = json!({"wander":wander(), "legion":legion(1)});
    scenario(&cards, &LAND, &["wander", "legion", "plain"], |session| {
        two_sites(session)?;
        let legion = summon(session, "legion", "C4", None)?;
        let aura = cast(session, "C4")?;
        end(session)?;
        order(session, &aura)?;
        assert!(unit(session, &legion).is_none());
        let events = wander_to(session, "C3")?;
        assert!(event(&events, "site-drawn").is_none());
        assert!(event(&events, "turn-ended").is_some());
        checkpoint(session);
        Some(())
    });
}

#[test]
fn the_other_players_aura_acts_before_the_active_players_program() {
    let cards = json!({"wander":wander(), "legion":legion(9)});
    scenario(&cards, &LAND, &["wander", "legion", "plain"], |session| {
        two_sites(session)?;
        cast(session, "C4")?;
        end(session)?;
        wander_to(session, "C3")?;
        act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas")?;
        play_site(session, "land", "C2")?;
        summon(session, "legion", "C2", None)?;
        let events = end(session)?;
        assert!(event(&events, "aura-end-turn-triggered").is_some());
        assert!(event(&events, "site-drawn").is_none());
        assert_eq!(state(session)["decisionSeat"], "north");
        checkpoint(session);
        let events = wander_to(session, "C2")?;
        assert!(event(&events, "site-drawn").is_some());
        assert_eq!(state(session)["activeSeat"], "north");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_player_orders_their_own_auras_and_both_move() {
    let cards = json!({"wander":wander()});
    for reversed in [false, true] {
        scenario(&cards, &LAND, &["wander", "wander", "plain"], |session| {
            two_sites(session)?;
            let mut auras = [cast(session, "C4")?, cast(session, "C3")?];
            if reversed {
                auras.reverse();
            }
            end(session)?;
            let events = order(session, &auras[0])?;
            assert_eq!(
                event(&events, "aura-end-turn-triggered").unwrap()["instanceId"],
                auras[0]
            );
            wander_to(session, if reversed { "C4" } else { "C3" })?;
            checkpoint(session);
            let events = wander_to(session, if reversed { "C3" } else { "C4" })?;
            assert!(event(&events, "turn-ended").is_some());
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn deaths_with_a_choice_finish_before_the_move_and_the_next_trigger() {
    let mourner = minion(&json!({"defense":1,"deathriteProgram":{"effects":[
        {"op":"draw-card"}]}}));
    let cards = json!({"wander":wander(), "legion":legion(9), "mourner":mourner});
    let spells = ["wander", "legion", "mourner", "plain"];
    scenario(&cards, &LAND, &spells, |session| {
        two_sites(session)?;
        summon(session, "legion", "C4", None)?;
        let mourner = summon(session, "mourner", "C4", None)?;
        let aura = cast(session, "C4")?;
        end(session)?;
        order(session, &aura)?;
        assert_eq!(state(session)["phase"], "ability-choice");
        checkpoint(session);
        act(session, |d| d["kind"] == "choose-ability-draw")?;
        assert!(unit(session, &mourner).is_none());
        assert_eq!(state(session)["phase"], "end-turn-aura");
        checkpoint(session);
        let events = wander_to(session, "C3")?;
        assert!(event(&events, "site-drawn").is_some());
        assert!(event(&events, "turn-ended").is_some());
        checkpoint(session);
        Some(())
    });
}
