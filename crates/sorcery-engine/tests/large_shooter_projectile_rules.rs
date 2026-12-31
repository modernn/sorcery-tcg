//! A large shooter picks one of its squares to shoot from. Only allies on that square are behind
//! the shot; its other squares are ordinary path.

#[path = "common/turn_programs.rs"]
mod turn_programs;

use serde_json::{Value, json};
use turn_programs::{act, checkpoint, end_turn, minion, opened, state, unit};

/// North's 2x2 shooter covers C3 to D4, with north's Avatar on C4, and a 2x2 minion of north's
/// covers D3 to E4.
fn overlapping_allies(shooter: &Value) -> (turn_programs::Session, Value) {
    let large = |extra: &Value| {
        let mut card = minion(&json!({"defense":9,"occupiesSquareArea":2}));
        for (key, value) in extra.as_object().unwrap() {
            card[key] = value.clone();
        }
        card
    };
    let cards = json!({"shooter":large(shooter),"ally":large(&json!({}))});
    let mut session = opened(&["shooter", "ally", "ally"], &cards);
    for (index, cell) in ["C3", "D4", "D3", "E4", "E3"].into_iter().enumerate() {
        end_turn(&mut session);
        act(&mut session, |d| {
            d["kind"] == "draw" && d["zone"] == "atlas"
        });
        if index == 0 {
            act(&mut session, |d| {
                d["kind"] == "play-site" && d["cell"] == "C1"
            });
        }
        end_turn(&mut session);
        act(&mut session, |d| {
            d["kind"] == "draw" && d["zone"] == "atlas"
        });
        act(&mut session, |d| {
            d["kind"] == "play-site" && d["cell"] == cell
        });
    }
    let mut summon = |card: &str, cells: Value| {
        act(&mut session, |d| {
            d["kind"] == "summon-minion" && d["cardId"] == card && d["cells"] == cells
        })
        .0["cardInstanceId"]
            .clone()
    };
    summon("shooter", json!(["C3", "C4", "D3", "D4"]));
    let ally = summon("ally", json!(["D3", "D4", "E3", "E4"]));
    for _ in 0..2 {
        end_turn(&mut session);
        act(&mut session, |d| {
            d["kind"] == "draw" && d["zone"] == "atlas"
        });
    }
    (session, ally)
}

/// Each shot's starting square, direction, last square and what it hits.
fn shots(session: &turn_programs::Session, kind: &str) -> Vec<(String, String, String, Value)> {
    let cell = |location: &Value| location["cell"].as_str().unwrap().to_owned();
    let mut shots: Vec<_> = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .map(|action| action.descriptor)
        .filter(|d| d["kind"] == kind)
        .map(|d| {
            let path = d["path"].as_array().unwrap();
            (
                cell(&path[0]),
                d["direction"].as_str().unwrap().to_owned(),
                cell(path.last().unwrap()),
                d["hit"]["instanceId"].clone(),
            )
        })
        .collect();
    shots.sort_by_key(|(start, direction, ..)| (start.clone(), direction.clone()));
    shots
}

#[test]
fn a_large_shooter_hits_allies_on_its_other_squares_but_not_on_the_starting_square() {
    for (facts, kind) in [
        (
            json!({"tapToShootProjectileDamage":2}),
            "shoot-damage-projectile",
        ),
        (json!({"ranged":true}), "shoot-projectile"),
    ] {
        let (mut session, ally) = overlapping_allies(&facts);
        let avatar = state(&session)["players"]["north"]["avatar"]["card"]["instanceId"].clone();
        let expected = [
            // From the left column the ally stands in the way on the right column.
            ("C3", "east", "D3", ally.clone()),
            ("C3", "north", "C4", avatar.clone()),
            ("C3", "south", "C3", Value::Null),
            ("C3", "west", "C3", Value::Null),
            ("C4", "east", "D4", ally.clone()),
            ("C4", "north", "C4", Value::Null),
            ("C4", "south", "C3", Value::Null),
            ("C4", "west", "C4", Value::Null),
            // From the right column the ally is behind the shot all the way.
            ("D3", "east", "E3", Value::Null),
            ("D3", "north", "D4", Value::Null),
            ("D3", "south", "D3", Value::Null),
            ("D3", "west", "C3", Value::Null),
            ("D4", "east", "E4", Value::Null),
            ("D4", "north", "D4", Value::Null),
            ("D4", "south", "D3", Value::Null),
            ("D4", "west", "C4", avatar),
        ];
        let expected: Vec<_> = expected
            .into_iter()
            .map(|(start, direction, end, hit)| {
                (start.to_owned(), direction.to_owned(), end.to_owned(), hit)
            })
            .collect();
        assert_eq!(shots(&session, kind), expected);

        act(&mut session, |d| {
            d["kind"] == kind && d["direction"] == "east" && d["path"][0]["cell"] == "C4"
        });
        assert!(unit(&session, &ally).unwrap()["damage"].as_u64() > Some(0));
        checkpoint(&mut session);
    }
}

#[test]
fn a_large_hook_drags_an_overlapping_ally_onto_its_own_squares() {
    let (mut session, ally) = overlapping_allies(&json!({"shootsDragProjectile":true}));
    act(&mut session, |d| {
        d["kind"] == "shoot-drag-projectile"
            && d["fightOnArrival"] == false
            && d["direction"] == "east"
            && d["path"][0]["cell"] == "C3"
    });
    assert_eq!(
        unit(&session, &ally).unwrap()["occupiedCells"],
        json!(["C3", "C4", "D3", "D4"])
    );
    checkpoint(&mut session);
}
