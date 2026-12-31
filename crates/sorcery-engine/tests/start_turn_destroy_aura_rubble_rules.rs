//! An Aura that destroys its site as its controller's turn starts can also sit on Rubble, which
//! is an Ordinary site: the minions on top die, the Aura goes, and Rubble remains.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, minion, pass, play_site, scenario, spell, state, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

fn cast(session: &mut Session, cell: &str) -> Option<Value> {
    act(session, |d| {
        d["kind"] == "cast-aura" && d["cells"] == json!([cell])
    })
    .map(|(d, _)| d["cardInstanceId"].clone())
}

/// Ends the turn, resolves whatever starts the next one, and draws from the Atlas.
fn next_turn(session: &mut Session) -> Option<()> {
    act(session, |d| d["kind"] == "end-turn")?;
    while state(session)["phase"] == "start-turn" {
        act(session, |_| true)?;
        checkpoint(session);
    }
    act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas").map(|_| ())
}

#[test]
fn it_can_be_cast_on_rubble_and_leaves_rubble_behind() {
    let cards = json!({
        "blaze":spell("aura", &json!({
            "atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf":true})),
        "body":minion(&json!({"defense":9,"ward":true})),
    });
    scenario(
        &cards,
        &["land"; 6],
        &["blaze", "blaze", "body", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            // Its Ward saves the minion from the first Aura, so it stands on the Rubble.
            let body = summon(session, "body", "C1", None)?;
            cast(session, "C1")?;
            next_turn(session)?;
            next_turn(session)?;
            let rubble = state(session)["realm"]["sites"]["C1"].clone();
            assert_eq!(rubble["rubble"], true);
            assert!(cast(session, "D2").is_none(), "an empty square is no site");
            let second = cast(session, "C1")?;
            checkpoint(session);
            next_turn(session)?;
            assert!(unit(session, &body).is_some());
            next_turn(session)?;
            let after = state(session);
            assert!(unit(session, &body).is_none());
            assert_eq!(after["realm"]["sites"]["C1"], rubble);
            assert!(after["realm"]["auras"].is_null());
            assert!(
                after["players"]["north"]["cemetery"]
                    .to_string()
                    .contains(second.as_str().unwrap())
            );
            checkpoint(session);
            Some(())
        },
    );
}
