//! A minion that disables every other one at rest here or one step ahead. Every definition is
//! synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, minion, pass, play_site, scenario, state, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::contract::Seat;
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn gazer(extra: &Value) -> Value {
    common::with(
        minion(&json!({"charge":true,"attack":3,"defense":3,
            "disablesRestingMinionsHereAndAhead":true})),
        extra,
    )
}

fn disabled(session: &Session, id: &Value) -> bool {
    let view = session.public_view(Seat::North).unwrap();
    view["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["instanceId"] == *id)
        .unwrap()["disabled"]
        == true
}

/// North has C4, C3 and South C1, C2; it is North's turn.
fn column(session: &mut Session) -> Option<()> {
    play_site(session, "land", "C4")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C1")?;
    pass(session, "spellbook")?;
    play_site(session, "land", "C3")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C2")?;
    pass(session, "spellbook")?;
    Some(())
}

fn walk(session: &mut Session, id: &Value, to: &str) -> Option<()> {
    act(session, |d| {
        d["kind"] == "move-and-attack" && d["unitInstanceId"] == *id && d["to"]["cell"] == to
    })?;
    while act(session, |d| {
        matches!(
            d["kind"].as_str(),
            Some("decline-attack" | "close-intercept")
        ) || d["kind"] == "continue-basic-movement"
    })
    .is_some()
    {}
    Some(())
}

#[test]
fn it_disables_who_rests_here_or_one_step_ahead_and_follows_its_steps() {
    scenario(
        &json!({"gazer":gazer(&json!({})),"warded":minion(&json!({"stealth":true})),
            "reader":minion(&json!({"genesisDrawSpells":1}))}),
        &LAND,
        &["gazer", "plain", "warded", "reader", "plain", "plain"],
        |session| {
            column(session)?;
            let here = summon(session, "plain", "C4", None)?;
            let ahead = summon(session, "warded", "C3", None)?;
            let far = summon(session, "plain", "C2", None)?;
            assert_eq!(unit(session, &ahead).unwrap()["stealthed"], true);
            let gazer = summon(session, "gazer", "C4", None)?;
            assert!(disabled(session, &here) && disabled(session, &ahead));
            assert!(!disabled(session, &far) && !disabled(session, &gazer));
            assert_eq!(unit(session, &ahead).unwrap()["stealthed"], false);
            checkpoint(session);
            // Who comes in later still gets its Genesis, and then rests.
            let hand = |session: &Session| {
                state(session)["players"]["north"]["spellbook"]
                    .as_array()
                    .unwrap()
                    .len()
            };
            let before = hand(session);
            let reader = summon(session, "reader", "C4", None)?;
            assert_eq!(hand(session), before - 1);
            assert!(disabled(session, &reader));
            walk(session, &gazer, "C3")?;
            assert!(!disabled(session, &here), "left behind");
            assert!(disabled(session, &ahead) && disabled(session, &far));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn of_two_that_meet_the_one_that_moved_in_wins_and_keeps_winning() {
    scenario(
        &json!({"gazer":gazer(&json!({}))}),
        &LAND,
        &["gazer", "plain", "plain", "gazer", "plain", "plain"],
        |session| {
            column(session)?;
            let older = summon(session, "gazer", "C3", None)?;
            act(session, |d| d["kind"] == "end-turn")?;
            act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas")?;
            // South's comes in front of the other while that one rests.
            let younger = summon(session, "gazer", "C2", None)?;
            assert!(disabled(session, &older) && !disabled(session, &younger));
            checkpoint(session);
            pass(session, "atlas")?;
            assert!(disabled(session, &older) && !disabled(session, &younger));
            Some(())
        },
    );
}

#[test]
fn whoever_it_attacks_at_rest_cannot_strike_back() {
    for gazes in [true, false] {
        let mut card = gazer(&json!({}));
        if !gazes {
            card.as_object_mut()
                .unwrap()
                .remove("disablesRestingMinionsHereAndAhead");
        }
        scenario(
            &json!({"gazer":card,"wall":minion(&json!({"attack":2,"defense":9}))}),
            &LAND,
            &["gazer", "wall", "plain", "gazer", "wall", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                let wall = summon(session, "wall", "C1", None)?;
                pass(session, "atlas")?;
                play_site(session, "land", "C3")?;
                let gazer = summon(session, "gazer", "C1", None)?;
                act(session, |d| {
                    d["kind"] == "move-and-attack"
                        && d["unitInstanceId"] == gazer
                        && d["to"]["cell"] == "C1"
                })?;
                act(session, |d| d.to_string().contains(wall.as_str().unwrap()))?;
                while act(session, |d| {
                    d["kind"].as_str().unwrap().starts_with("close-")
                })
                .is_some()
                {}
                let hurt = |id: &Value| unit(session, id).unwrap()["damage"].clone();
                assert_eq!(hurt(&wall), 3);
                assert_eq!(hurt(&gazer), if gazes { 0 } else { 2 });
                Some(())
            },
        );
    }
}
