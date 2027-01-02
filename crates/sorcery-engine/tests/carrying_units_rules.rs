//! Units that carry other units. Every definition is synthetic.
//! Rules: the published Codex entry on carrying units.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, minion, pass, play_site, scenario, state, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn column(session: &mut Session) -> Option<()> {
    play_site(session, "land", "C4")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C1")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C3")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C2")?;
    pass(session, "atlas").map(|_| ())
}

fn pick_up(session: &mut Session, riders: &[&Value]) -> Option<()> {
    let mut ids: Vec<_> = riders.iter().map(|id| (*id).clone()).collect();
    ids.sort_by_key(ToString::to_string);
    act(session, |d| {
        d["kind"] == "pick-up-artifacts" && d["unitInstanceIds"] == json!(ids)
    })
    .map(|_| ())
}

fn walk(session: &mut Session, id: &Value, to: &str, region: &str) -> Option<()> {
    act(session, |d| {
        d["kind"] == "move-and-attack"
            && d["unitInstanceId"] == *id
            && d["path"].as_array().is_some_and(|path| {
                path.len() == 2 && path[1]["cell"] == to && path[1]["region"] == region
            })
            && d.get("attackTarget").is_none_or(Value::is_null)
    })
    .map(|_| ())
}

fn at(session: &Session, id: &Value) -> Option<(String, String)> {
    let unit = unit(session, id)?;
    Some((
        unit["location"].as_str()?.to_owned(),
        unit["region"].as_str().unwrap_or("surface").to_owned(),
    ))
}

fn place(cell: &str, region: &str) -> Option<(String, String)> {
    Some((cell.to_owned(), region.to_owned()))
}

#[test]
fn a_carried_minion_rides_and_gets_off_by_itself() {
    let cards = json!({
        "steed":minion(&json!({"charge":true,"voidwalk":true,"mayCarry":{"who":"allied-minion"}})),
        "troll":minion(&json!({"charge":true}))});
    scenario(
        &cards,
        &LAND,
        &["steed", "troll", "troll", "plain", "steed", "troll"],
        |session| {
            column(session)?;
            let steed = summon(session, "steed", "C3", None)?;
            let troll = summon(session, "troll", "C3", None)?;
            pick_up(session, &[&troll])?;
            walk(session, &steed, "D3", "void")?;
            assert_eq!(at(session, &troll), place("D3", "void"));
            assert_eq!(state(session)["carriedUnits"].as_array().unwrap().len(), 1);
            checkpoint(session);
            // Its one step starts with the Voidwalk of its carrier.
            act(session, |d| d["kind"] == "decline-attack")?;
            walk(session, &troll, "C3", "surface")?;
            assert_eq!(at(session, &troll), place("C3", "surface"));
            assert!(state(session).get("carriedUnits").is_none());
            assert_eq!(at(session, &steed), place("D3", "void"));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn only_as_many_and_only_those_it_may_carry() {
    let cards = json!({
        "horse":minion(&json!({"attack":3,"defense":3,"mayCarry":{"who":"ally","weaker":true}})),
        "ox":minion(&json!({"mayCarry":{"who":"allied-minion","any":true}})),
        "giant":minion(&json!({"attack":5,"defense":5}))});
    scenario(
        &cards,
        &LAND,
        &["horse", "ox", "giant", "plain", "plain", "horse"],
        |session| {
            column(session)?;
            let horse = summon(session, "horse", "C4", None)?;
            let giant = summon(session, "giant", "C4", None)?;
            let small = summon(session, "plain", "C4", None)?;
            let offers = |session: &Session, id: &Value| -> Vec<Vec<Value>> {
                session
                    .legal_actions()
                    .unwrap()
                    .iter()
                    .map(|action| &action.descriptor)
                    .filter(|d| d["kind"] == "pick-up-artifacts" && d["unit"]["instanceId"] == *id)
                    .map(|d| d["unitInstanceIds"].as_array().unwrap().clone())
                    .collect()
            };
            // The avatar and the small one are weaker; one at a time.
            let found = offers(session, &horse);
            assert_eq!(found.len(), 2);
            assert!(found.iter().all(|ids| ids.len() == 1 && ids[0] != giant));
            assert!(found.contains(&vec![small.clone()]));
            pass(session, "atlas")?;
            pass(session, "spellbook")?;
            let ox = summon(session, "ox", "C4", None)?;
            // Horse, giant and small one, in every combination.
            assert_eq!(offers(session, &ox).len(), 7);
            pick_up(session, &[&horse, &giant, &small])?;
            // Nobody picks up its own carrier, and once a turn is enough.
            assert!(offers(session, &horse).iter().all(|ids| !ids.contains(&ox)));
            assert!(offers(session, &ox).is_empty());
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_ridden_avatar_comes_along() {
    let cards = json!({"horse":minion(&json!({"charge":true,"mayCarry":{"who":"ally"}}))});
    scenario(
        &cards,
        &LAND,
        &["horse", "plain", "horse", "plain", "horse", "plain"],
        |session| {
            column(session)?;
            let horse = summon(session, "horse", "C4", None)?;
            let king = state(session)["players"]["north"]["avatar"]["instanceId"].clone();
            let king = if king.is_null() {
                state(session)["players"]["north"]["avatar"]["card"]["instanceId"].clone()
            } else {
                king
            };
            pick_up(session, &[&king])?;
            walk(session, &horse, "C3", "surface")?;
            assert_eq!(
                state(session)["players"]["north"]["avatar"]["location"],
                "C3"
            );
            act(session, |d| {
                d["kind"] == "drop-artifacts" && d["unitInstanceIds"] == json!([king])
            });
            Some(())
        },
    );
}

#[test]
fn a_site_that_keeps_the_rider_out_leaves_it_behind() {
    let cards = json!({
        "horse":minion(&json!({"charge":true,"attack":1,"defense":1,"mayCarry":{"who":"ally"}})),
        "giant":minion(&json!({"attack":5,"defense":5})),
        "hollow":{"cardType":"site","elements":["earth"],
            "preventsUnitsWithPowerAtLeastFromEntering":3}});
    scenario(
        &cards,
        &["land", "hollow", "land", "hollow", "land", "land"],
        &["horse", "giant", "horse", "giant", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "hollow", "C3")?;
            let horse = summon(session, "horse", "C4", None)?;
            let giant = summon(session, "giant", "C4", None)?;
            pick_up(session, &[&giant])?;
            walk(session, &horse, "C3", "surface")?;
            assert_eq!(at(session, &horse), place("C3", "surface"));
            assert_eq!(at(session, &giant), place("C4", "surface"));
            assert!(state(session).get("carriedUnits").is_none());
            Some(())
        },
    );
}
