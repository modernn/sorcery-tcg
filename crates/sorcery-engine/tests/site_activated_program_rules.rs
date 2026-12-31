//! `activatedProgram` on a site: free, once each turn, and for now only to flood a site.
//! Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, choose, event, manifest, minion, offered, pass, play_site, scenario,
    spell, state, summon, unit, with,
};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

const BASINS: [&str; 6] = ["basin", "land", "basin", "land", "basin", "land"];

fn site(program: &Value) -> Value {
    json!({"cardType":"site","elements":["water"],"activatedProgram":program})
}

fn basin() -> Value {
    site(&json!({"limit":"once-per-turn","program":{"effects":[
        {"op":"choose-site","area":"adjacent-to-source"},
        {"op":"flood-site","site":"chosen","duration":"this-turn"}]}}))
}

/// The squares of the sites that can use their ability now.
fn ready(session: &Session) -> Vec<String> {
    let sites = state(session)["realm"]["sites"].clone();
    let sites = sites.as_object().unwrap();
    let mut cells: Vec<_> = session
        .legal_actions()
        .unwrap()
        .iter()
        .filter(|action| action.descriptor["kind"] == "activate-program")
        .map(|action| {
            let source = &action.descriptor["sourceInstanceId"];
            let at = sites.iter().find(|(_, site)| site["instanceId"] == *source);
            at.expect("a site in the realm").0.clone()
        })
        .collect();
    cells.sort();
    cells
}

fn activate(session: &mut Session) -> Option<Events> {
    act(session, |d| d["kind"] == "activate-program").map(|(_, events)| events)
}

#[test]
fn a_site_floods_itself_or_a_neighbour_once_each_turn_of_its_controller() {
    let cards = json!({"basin":basin(), "swimmer":minion(&json!({"submerge":true}))});
    scenario(&cards, &BASINS, &["swimmer", "plain", "plain"], |session| {
        play_site(session, "basin", "C4")?;
        assert_eq!(ready(session), ["C4"], "the turn it enters");
        assert!(state(session).get("siteActivations").is_none());
        checkpoint(session);
        let events = activate(session)?;
        let used = event(&events, "ability-activated")?;
        assert_eq!(used["tapped"], false);
        assert_eq!(used["manaPaid"], 0);
        assert_eq!(offered(session), ["C4"]);
        checkpoint(session);
        let events = choose(session, "C4")?;
        assert_eq!(event(&events, "site-flooded")?["cell"], "C4");
        assert_eq!(state(session)["phase"], "main");
        assert!(ready(session).is_empty(), "once a turn");
        assert_eq!(state(session)["siteActivations"].as_array()?.len(), 1);
        let below = summon(session, "swimmer", "C4", Some("underwater"))?;
        assert_eq!(unit(session, &below)?["region"], "underwater");
        checkpoint(session);

        pass(session, "atlas")?;
        assert!(state(session).get("siteActivations").is_none());
        assert!(ready(session).is_empty(), "not on the opponent's turn");
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C3")?;
        assert_eq!(ready(session), ["C4"]);
        activate(session)?;
        assert_eq!(offered(session), ["C3", "C4"]);
        let events = choose(session, "C3")?;
        assert_eq!(event(&events, "site-flooded")?["cell"], "C3");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn two_copies_each_have_their_own_use() {
    let cards = json!({"basin":basin()});
    scenario(&cards, &BASINS, &["plain"; 3], |session| {
        play_site(session, "basin", "C4")?;
        activate(session)?;
        choose(session, "C4")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "basin", "C3")?;
        assert_eq!(ready(session).len(), 2);
        activate(session)?;
        choose(session, "C4")?;
        assert_eq!(ready(session).len(), 1);
        activate(session)?;
        choose(session, "C3")?;
        assert!(ready(session).is_empty());
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_silenced_site_cannot_use_its_ability() {
    let cards = json!({"basin":basin(),
        "hush":spell("aura", &json!({"silenceAffectedSitesAndArtifactsThere":true}))});
    scenario(&cards, &BASINS, &["hush", "plain", "plain"], |session| {
        play_site(session, "basin", "C4")?;
        assert_eq!(ready(session), ["C4"]);
        act(session, |d| {
            d["kind"] == "cast-aura" && d["cells"].as_array().unwrap().contains(&json!("C4"))
        })?;
        assert!(ready(session).is_empty());
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_destroyed_site_takes_its_ability_with_it() {
    let cards =
        json!({"basin":basin(), "wreck":spell("magic", &json!({"destroyTargetSite":true}))});
    scenario(&cards, &BASINS, &["wreck", "plain", "plain"], |session| {
        play_site(session, "basin", "C4")?;
        activate(session)?;
        choose(session, "C4")?;
        act(session, |d| d["kind"] == "cast-magic")?;
        assert!(ready(session).is_empty());
        checkpoint(session);
        Some(())
    });
}

#[test]
fn anything_unsettled_for_a_site_is_refused_at_load() {
    let choice = json!({"op":"choose-site","area":"adjacent-to-source"});
    let flood = json!({"op":"flood-site","site":"chosen","duration":"this-turn"});
    let steps = json!([choice, flood]);
    let limited = |effects: &Value| json!({"limit":"once-per-turn","program":{"effects":effects}});
    let paid = |cost: Value| with(limited(&steps), &json!({"cost":[cost]}));
    let lasting = with(flood.clone(), &json!({"duration":"until-used-again"}));
    let mut aimed = limited(&steps);
    aimed["program"]["selection"] = json!({"kind":"unit","unitKind":"minion","relation":"nearby"});
    for (program, expected) in [
        (json!({"program":{"effects":steps}}), "needs a cost or"),
        (paid(json!({"cost":"tap"})), "cost is unsupported"),
        (
            paid(json!({"cost":"mana","amount":1})),
            "cost is unsupported",
        ),
        (
            paid(json!({"cost":"banish-dead","kind":"minion","element":"fire"})),
            "cost is unsupported",
        ),
        (
            limited(&json!([choice, lasting])),
            "requires an avatar source",
        ),
        (
            limited(&json!([{"op":"draw-card"}])),
            "effects[0] is unsupported",
        ),
        (
            limited(&json!([choice, flood, {"op":"tap","recipients":
                {"query":{"area":"chosen-site","kind":"minion"}}}])),
            "effects[2] is unsupported",
        ),
        (aimed, "declared selection is unsupported"),
        (with(limited(&steps), &json!({"extra":1})), "unknown field"),
    ] {
        let encoded = manifest(1, &json!({"basin":site(&program)}), &BASINS, &["plain"; 3]);
        let error = Game::from_manifest_json(&encoded)
            .expect_err("unsettled site ability admitted")
            .to_string();
        assert!(error.contains(expected), "{expected}: {error}");
    }
}
