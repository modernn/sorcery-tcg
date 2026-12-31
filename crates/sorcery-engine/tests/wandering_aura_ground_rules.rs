//! The wandering end-of-turn Aura stays on sites and Rubble, or in the void once its site leaves.
//! Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, event, minion, pass, play_site, scenario, spell, state, summon,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn cards() -> Value {
    json!({
        "wander":spell("aura", &json!({
            "atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent":3})),
        "wreck":spell("magic", &json!({"destroyTargetSite":true})),
        "plain":minion(&json!({"defense":9})),
    })
}

fn cast_wander(session: &mut Session, cell: &str) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "cast-aura" && d["cells"] == json!([cell])
    })
    .map(|(_, events)| events)
}

fn wreck(session: &mut Session, cell: &str) -> Option<Events> {
    let cell = json!(cell).to_string();
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == "wreck" && d.to_string().contains(&cell)
    })
    .map(|(_, events)| events)
}

/// Every offered move, which must be the only decisions.
fn moves(session: &Session) -> Vec<Value> {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .map(|action| {
            assert_eq!(action.descriptor["kind"], "resolve-end-turn-aura-move");
            action.descriptor["cells"].clone()
        })
        .collect()
}

#[test]
fn with_only_void_around_it_deals_its_damage_and_leaves_play() {
    scenario(&cards(), &LAND, &["wander", "wreck", "plain"], |session| {
        play_site(session, "land", "C4")?;
        let hit = summon(session, "plain", "C4", None)?;
        cast_wander(session, "C4")?;
        let (_, events) = act(session, |d| d["kind"] == "end-turn")?;
        assert!(events.iter().any(|(kind, payload)| {
            kind == "aura-end-turn-damage-allocated" && payload["targetInstanceId"] == hit
        }));
        assert!(event(&events, "aura-moved").is_none());
        assert!(event(&events, "aura-dispelled").is_some());
        assert_eq!(state(session)["phase"], "draw");
        assert!(state(session)["realm"].get("auras").is_none());
        checkpoint(session);
        Some(())
    });
}

#[test]
fn it_can_be_cast_on_rubble_and_move_onto_rubble() {
    scenario(&cards(), &LAND, &["wander", "wreck", "plain"], |session| {
        play_site(session, "land", "C4")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C3")?;
        wreck(session, "C3")?;
        let mut on_rubble = session.clone();
        cast_wander(&mut on_rubble, "C3").expect("Rubble is a legal place");
        act(&mut on_rubble, |d| d["kind"] == "end-turn")?;
        assert_eq!(moves(&on_rubble), [json!(["C4"])]);
        checkpoint(&mut on_rubble);

        cast_wander(session, "C4")?;
        act(session, |d| d["kind"] == "end-turn")?;
        assert_eq!(moves(session), [json!(["C3"])], "never an empty square");
        act(session, |d| d["kind"] == "resolve-end-turn-aura-move")?;
        assert_eq!(state(session)["realm"]["auras"][0]["cells"], json!(["C3"]));
        checkpoint(session);
        Some(())
    });
}

#[test]
fn it_is_never_offered_an_empty_square_to_be_cast_on() {
    scenario(&cards(), &LAND, &["wander", "wreck", "plain"], |session| {
        play_site(session, "land", "C4")?;
        assert!(cast_wander(&mut session.clone(), "C4").is_some());
        for cell in ["B3", "B4", "C3", "D3", "D4"] {
            assert!(cast_wander(session, cell).is_none(), "{cell}");
        }
        Some(())
    });
}

#[test]
fn once_its_site_leaves_it_burns_and_wanders_the_void() {
    let mut cards = cards();
    cards["bounce"] = spell("magic", &json!({"returnTargetSiteToOwnerHand":true}));
    cards["ghost"] = minion(&json!({"defense":9,"voidwalk":true}));
    let spells = ["wander", "wreck", "bounce", "ghost", "plain"];
    scenario(&cards, &LAND, &spells, |session| {
        play_site(session, "land", "C4")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C3")?;
        cast_wander(session, "C3")?;
        act(session, |d| {
            d["kind"] == "cast-magic" && d["cardId"] == "bounce" && d.to_string().contains("\"C3\"")
        })?;
        let ghost = summon(session, "ghost", "C3", Some("void"))?;
        let (_, events) = act(session, |d| d["kind"] == "end-turn")?;
        assert!(events.iter().any(|(kind, payload)| {
            kind == "aura-end-turn-damage-allocated" && payload["targetInstanceId"] == ghost
        }));
        assert_eq!(
            moves(session),
            [json!(["B3"]), json!(["C2"]), json!(["D3"])],
            "empty squares only"
        );
        checkpoint(session);
        act(session, |d| {
            d["kind"] == "resolve-end-turn-aura-move" && d["cells"] == json!(["C2"])
        })?;
        assert_eq!(state(session)["realm"]["auras"][0]["cells"], json!(["C2"]));
        checkpoint(session);
        Some(())
    });
}
