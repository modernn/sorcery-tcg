//! `flood-sites`: a spell that floods every site next to water at once, until the turn ends.
//! Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, manifest, minion, pass, play_site, scenario, spell, state, summon,
    unit, with,
};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

fn lake() -> Value {
    json!({"cardType":"site","elements":["water"]})
}

fn flood() -> Value {
    json!({"op":"flood-sites","duration":"this-turn","sites":
        {"query":{"area":"realm","controller":"any","adjacentTo":"water"}}})
}

fn wave(then: &[Value]) -> Value {
    let mut effects = vec![flood()];
    effects.extend_from_slice(then);
    spell("magic", &json!({"effectProgram":{"effects":effects}}))
}

fn sink() -> Value {
    json!({"op":"submerge","recipients":{"query":{"area":"realm","kind":"minion-or-artifact"}}})
}

fn cast(session: &mut Session) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == "wave"
    })
    .map(|(_, events)| events)
}

fn flooded(events: &Events) -> Vec<&str> {
    events
        .iter()
        .filter(|(kind, _)| kind == "site-flooded")
        .map(|(_, payload)| payload["cell"].as_str().unwrap())
        .collect()
}

const MIXED: [&str; 6] = ["lake", "land", "land", "lake", "land", "land"];

/// North has a lake on C4 and land on C3; South has land on C1 and C2. North is to act.
fn column(session: &mut Session) -> Option<()> {
    play_site(session, "lake", "C4")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C1")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C3")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C2")?;
    pass(session, "atlas").map(|_| ())
}

#[test]
fn water_and_its_neighbours_flood_at_once_without_spreading_and_dry_at_the_end() {
    let cards = json!({"wave":wave(&[]), "lake":lake(),
        "digger":minion(&json!({"burrowing":true})),
        "both":minion(&json!({"burrowing":true,"submerge":true}))});
    scenario(
        &cards,
        &MIXED,
        &["wave", "digger", "both", "plain"],
        |session| {
            column(session)?;
            let digger = summon(session, "digger", "C3", Some("underground"))?;
            let both = summon(session, "both", "C3", Some("underground"))?;
            let events = cast(session)?;
            assert_eq!(flooded(&events), ["C3", "C4"], "C2 only borders new water");
            assert!(unit(session, &digger).is_none(), "cannot live underwater");
            assert_eq!(unit(session, &both)?["region"], "underwater");
            assert_eq!(state(session)["siteFloods"].as_array()?.len(), 2);
            checkpoint(session);
            act(session, |d| d["kind"] == "end-turn")?;
            assert!(state(session)["siteFloods"].is_null());
            assert_eq!(unit(session, &both)?["region"], "underground");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_later_submerge_finds_the_new_water() {
    let cards = json!({"wave":wave(&[sink()]), "lake":lake(),
        "swimmer":minion(&json!({"submerge":true}))});
    scenario(&cards, &MIXED, &["wave", "swimmer", "plain"], |session| {
        column(session)?;
        let swimmer = summon(session, "swimmer", "C3", None)?;
        let walker = summon(session, "plain", "C3", None)?;
        cast(session)?;
        assert_eq!(unit(session, &swimmer)?["region"], "underwater");
        assert!(unit(session, &walker).is_none());
        checkpoint(session);
        Some(())
    });
}

#[test]
fn without_water_nothing_floods_and_the_rest_still_happens() {
    let cards = json!({"wave":wave(&[json!({"op":"draw","zone":"atlas","count":1})])});
    scenario(
        &cards,
        &["land"; 6],
        &["wave", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let events = cast(session)?;
            assert!(flooded(&events).is_empty());
            assert!(common::event(&events, "site-drawn").is_some());
            assert!(state(session)["siteFloods"].is_null());
            Some(())
        },
    );
}

#[test]
fn a_site_that_cannot_be_modified_stays_dry() {
    let cards = json!({"wave":wave(&[]), "lake":lake(), "digger":minion(&json!({"burrowing":true})),
        "land":{"cardType":"site","elements":["earth"],"cannotBeMovedDestroyedOrModified":true}});
    scenario(&cards, &MIXED, &["wave", "digger", "plain"], |session| {
        column(session)?;
        let digger = summon(session, "digger", "C3", Some("underground"))?;
        assert_eq!(flooded(&cast(session)?), ["C4"]);
        assert_eq!(unit(session, &digger)?["region"], "underground");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn rubble_next_to_water_floods() {
    let cards = json!({"wave":wave(&[]), "lake":lake(),
        "blast":spell("aura", &json!({
            "atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf":true}))});
    scenario(
        &cards,
        &MIXED,
        &["wave", "blast", "plain", "plain", "plain"],
        |session| {
            column(session)?;
            act(session, |d| {
                d["kind"] == "cast-aura" && d["cells"] == json!(["C3"])
            })?;
            pass(session, "spellbook")?;
            act(session, |d| d["kind"] == "end-turn")?;
            while state(session)["phase"] == "start-turn" {
                act(session, |_| true)?;
            }
            act(session, |d| d["kind"] == "draw" && d["zone"] == "spellbook")?;
            assert_eq!(state(session)["realm"]["sites"]["C3"]["rubble"], true);
            assert_eq!(flooded(&cast(session)?), ["C3", "C4"]);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn only_this_exact_form_in_a_spell_loads() {
    let load = |cards: &Value| {
        Game::from_manifest_json(&manifest(
            1,
            cards,
            &["land"; 6],
            &["wave", "plain", "plain"],
        ))
    };
    assert!(load(&json!({"wave":wave(&[])})).is_ok());
    let query = |query: Value| with(flood(), &json!({"sites":{"query":query}}));
    for effect in [
        with(flood(), &json!({"duration":"until-used-again"})),
        with(flood(), &json!({"extra":1})),
        with(
            flood(),
            &json!({"sites":{"query":{"area":"realm","controller":"any","adjacentTo":"water"},"extra":1}}),
        ),
        query(json!({"area":"realm","controller":"any"})),
        query(json!({"area":"realm","controller":"allied","adjacentTo":"water"})),
        query(json!({"area":"near-source","controller":"any","adjacentTo":"water"})),
        query(json!({"area":"realm","controller":"any","adjacentTo":"land"})),
    ] {
        let card = spell("magic", &json!({"effectProgram":{"effects":[effect]}}));
        assert!(load(&json!({"wave":card})).is_err(), "{effect}");
    }
    let program = json!({"effects":[flood()]});
    for field in [
        "genesisProgram",
        "atStartOfControllerTurnProgram",
        "atEndOfControllerTurnProgram",
        "deathriteProgram",
    ] {
        let card = minion(&json!({field:program}));
        let error = load(&json!({"wave":card})).unwrap_err().to_string();
        assert!(
            error.contains("flood-sites is unsupported"),
            "{field}: {error}"
        );
    }
}
