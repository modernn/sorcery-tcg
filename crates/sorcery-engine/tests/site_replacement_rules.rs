//! Replacing a column of sites, a one-sided damage grid and silenced Rubble. Every definition is
//! synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, minion, pass, play_site, scenario, spell, state, summon, unit};
use serde_json::json;
use sorcery_engine::contract::Seat;

const LAND: [&str; 6] = ["land"; 6];

fn places(events: &common::Events) -> Vec<(String, String, String)> {
    events
        .iter()
        .filter(|(kind, _)| kind == "site-banished" || kind == "site-played")
        .map(|(kind, event)| {
            (
                kind.clone(),
                event["cell"].as_str().unwrap().to_owned(),
                event["seat"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[test]
fn a_column_is_replaced_from_the_casters_back_row_forward() {
    let cards = json!({
        "remake": spell("magic", &json!({"effectProgram":{"effects":[
            {"op":"replace-sites","sites":"column-forward"}, {"op":"heal","amount":1,"who":"controller"}]}})),
        "rich": {"cardType":"site","elements":["water"],"genesisGainMana":1},
    });
    for first in ["land", "rich"] {
        scenario(
            &cards,
            &["land", "land", "rich", "land", "rich", "land"],
            &["remake", "plain", "plain", "remake", "plain", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C3")?;
                let before = state(session);
                let top =
                    |seat: &str, at: usize| before["players"][seat]["atlas"][at]["cardId"].clone();
                (top("north", 0) == first).then_some(())?;
                let (_, events) = act(session, |d| d["kind"] == "cast-magic")?;
                let after = state(session);
                let step = |kind: &str, cell: &str, seat: &str| {
                    (kind.to_owned(), cell.to_owned(), seat.to_owned())
                };
                let mut expected = Vec::new();
                for (cell, seat) in [("C4", "north"), ("C3", "north"), ("C1", "south")] {
                    expected.extend([
                        step("site-banished", cell, seat),
                        step("site-played", cell, seat),
                    ]);
                }
                assert_eq!(places(&events), expected);
                let gained = |seat, at| u64::from(top(seat, at) == "rich");
                assert_eq!(
                    after["players"]["north"]["mana"].as_u64().unwrap(),
                    2 + gained("north", 0) + gained("north", 1)
                );
                assert_eq!(after["realm"]["sites"]["C1"]["cardId"], top("south", 0));
                for seat in ["north", "south"] {
                    let sites = after["players"][seat]["cemetery"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|card| card["cardId"] != "remake")
                        .count();
                    assert_eq!(sites, 0, "a banished site is in no cemetery");
                }
                let act_next = session.legal_actions().unwrap();
                assert!(act_next.iter().all(|action| action.seat == Seat::North));
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_new_site_that_asks_is_answered_before_the_next_goes() {
    let cards = json!({
        "remake": spell("magic", &json!({"effectProgram":{"effects":[{"op":"replace-sites","sites":"column-forward"}]}})),
        "seer": {"cardType":"site","elements":["air"],"genesisMayBottomNextSpell":true},
    });
    scenario(
        &cards,
        &["land", "seer", "seer", "land", "seer", "seer"],
        &["remake", "plain", "plain", "remake", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "spellbook")?;
            let before = state(session);
            for seat in ["north", "south"] {
                (before["players"][seat]["atlas"][0]["cardId"] == "seer").then_some(())?;
            }
            let (_, events) = act(session, |d| d["kind"] == "cast-magic")?;
            assert_eq!(places(&events).len(), 2);
            for seat in ["north", "south"] {
                assert_eq!(state(session)["phase"], "genesis");
                let actions = session.legal_actions().unwrap();
                assert!(actions.iter().all(|action| json!(action.seat) == *seat));
                checkpoint(session);
                act(session, |d| d["kind"] == "resolve-genesis-spell")?;
            }
            let after = state(session);
            assert_eq!(after["phase"], "main");
            assert_eq!(after["decisionSeat"], "north");
            assert!(after.get("afterGenesisAnswer").is_none());
            assert!(
                after["players"]["north"]["cemetery"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|card| card["cardId"] == "remake")
            );
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_one_sided_grid_turns_and_is_never_mirrored() {
    let grid = |one_sided: bool| {
        let mut grid = json!({"op":"damage-grid","anchor":"shot-origin","squares":[
            {"forward":0,"side":-1,"amount":1},{"forward":1,"side":0,"amount":2}]});
        if one_sided {
            grid["oneSided"] = json!(true);
        }
        json!({"hitter":minion(&json!({"charge":true,"activatedProgram":{"cost":[{"cost":"mana","amount":1}],
            "program":{"effects":[{"op":"choose-direction"}, grid]}}})),
            "tough":minion(&json!({"defense":9}))})
    };
    let refused = common::manifest(1, &grid(false), &LAND, &["hitter", "tough", "plain"]);
    assert!(sorcery_engine::session::Session::new(&refused).is_err());
    scenario(
        &grid(true),
        &LAND,
        &["hitter", "tough", "plain", "tough", "hitter", "tough"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "spellbook")?;
            play_site(session, "land", "C3")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C2")?;
            pass(session, "spellbook")?;
            play_site(session, "land", "B3")?;
            let left = summon(session, "tough", "C2", None)?;
            let ahead = summon(session, "tough", "B3", None)?;
            let hitter = summon(session, "hitter", "C3", None)?;
            act(session, |d| {
                d["kind"] == "activate-program" && d["sourceInstanceId"] == hitter
            })?;
            // Facing west: ahead is B3 and the left hand is towards C2.
            act(session, |d| d.to_string().contains("\"west\""))?;
            assert_eq!(unit(session, &ahead)?["damage"], 2);
            assert_eq!(unit(session, &left)?["damage"], 1);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn what_silences_sites_nearby_reaches_rubble() {
    let hush = minion(&json!({"genesisProgram":{"effects":[{"op":"suppress-sites",
        "sites":"near-source","how":"silenced-without-affinity","duration":"until-your-next-turn"}]}}));
    let broken = spell(
        "magic",
        &json!({"effectProgram":{"effects":[
        {"op":"choose-site","area":"allied"},{"op":"sacrifice-site","site":"chosen"}]}}),
    );
    scenario(
        &json!({"hush":hush,"break":broken}),
        &LAND,
        &["hush", "break", "plain", "hush", "break", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            act(session, |d| {
                d["kind"] == "cast-magic" && d["cardId"] == "break"
            })?;
            act(session, |d| d.to_string().contains("\"C4\""))?;
            assert_eq!(state(session)["realm"]["sites"]["C4"]["rubble"], true);
            let (_, events) = act(session, |d| d["cardId"] == "hush" && d["cell"] == "C3")?;
            let cells: Vec<_> = events
                .iter()
                .filter(|(kind, _)| kind == "site-suppressed")
                .map(|(_, event)| event["cell"].clone())
                .collect();
            assert_eq!(cells, ["C3", "C4"]);
            checkpoint(session);
            Some(())
        },
    );
}
