//! A site is played onto the void or Rubble. Flood and Drought change what a site counts as, not
//! whether another site may be played on top of it.

#[path = "common/turn_programs.rs"]
mod turn_programs;

use serde_json::{Value, json};
use turn_programs::{Session, act, checkpoint, end_turn, opened, state};

fn playable_cells(session: &Session) -> Vec<Value> {
    let mut cells: Vec<_> = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .filter(|action| action.descriptor["kind"] == "play-site")
        .map(|action| action.descriptor["cell"].clone())
        .collect();
    cells.sort_by_key(ToString::to_string);
    cells.dedup();
    cells
}

#[test]
fn a_covered_site_takes_no_new_site_until_it_is_rubble() {
    for fact in [
        "affectedSitesAreFlooded",
        "affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold",
    ] {
        let mut session = opened(
            &["aura", "aura", "aura"],
            &json!({
                "aura":{"cardType":"aura","manaCost":0,fact:true,
                    "thresholds":{"air":0,"earth":0,"fire":0,"water":0}},
                "site":{"cardType":"site","elements":["earth"],
                    "sacrificeToDestroyNearbySite":true},
            }),
        );
        act(&mut session, |d| {
            d["kind"] == "cast-aura"
                && d["cells"]
                    .as_array()
                    .is_some_and(|cells| cells.contains(&json!("C4")))
        });
        for cell in [Some("C1"), Some("C3"), None, None] {
            end_turn(&mut session);
            act(&mut session, |d| {
                d["kind"] == "draw" && d["zone"] == "atlas"
            });
            if let Some(cell) = cell {
                act(&mut session, |d| {
                    d["kind"] == "play-site" && d["cell"] == cell
                });
            }
        }
        assert_eq!(
            playable_cells(&session),
            ["B3", "B4", "C2", "D3", "D4"],
            "{fact}"
        );
        let site = state(&session)["realm"]["sites"]["C4"]["instanceId"].clone();
        act(&mut session, |d| {
            d["kind"] == "activate-site-destruction"
                && d["sourceSiteInstanceId"] == site
                && d["targetCell"] == "C4"
        });
        assert_eq!(playable_cells(&session), ["B3", "C2", "C4", "D3"], "{fact}");
        act(&mut session, |d| {
            d["kind"] == "play-site" && d["cell"] == "C4"
        });
        checkpoint(&mut session);
    }
}
