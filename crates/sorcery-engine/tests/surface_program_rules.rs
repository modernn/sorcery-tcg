//! `surface` for an ability's own source, and steps that happen only if it surfaced.
//! Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, event, manifest, minion, pass, play_site, spell, state, summon, unit,
    with,
};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

const LAKES: [&str; 5] = ["lake"; 5];

fn surface() -> Value {
    json!({"op":"surface","recipients":"source"})
}

fn if_surfaced(surfaced: bool) -> Value {
    json!({"op":"if","condition":{"source-surfaced":surfaced},"then":1})
}

fn ability(effects: &Value) -> Value {
    json!({"activatedProgram":{"cost":[{"cost":"tap"}],"program":{"effects":effects}}})
}

/// Surfaces, and if it did, strikes every other unit near it.
fn kraken(extra: &Value) -> Value {
    let effects = json!([surface(), if_surfaced(true), {"op":"strike","striker":"source",
        "recipients":{"query":{"area":"source","relation":"nearby","excludeSource":true}}}]);
    let base = json!({"attack":4,"defense":4,"submerge":true,"charge":true,"stealth":true});
    minion(&with(with(base, &ability(&effects)), extra))
}

fn scenario(cards: &Value, spells: &[&str], play: impl Fn(&mut Session) -> Option<()>) {
    let mut cards = cards.clone();
    cards["lake"] = json!({"cardType":"site","elements":["water"]});
    let atlas = [&LAKES[..], &["land"]].concat();
    common::scenario(&cards, &atlas, &[spells, &["plain"]].concat(), play);
}

fn activate(session: &mut Session) -> Option<Events> {
    act(session, |d| d["kind"] == "activate-program").map(|(_, events)| events)
}

fn count(events: &Events, kind: &str) -> usize {
    events.iter().filter(|(event, _)| event == kind).count()
}

fn life(session: &Session, seat: &str) -> i64 {
    state(session)["players"][seat]["avatar"]["life"]
        .as_i64()
        .or_else(|| state(session)["players"][seat]["life"].as_i64())
        .unwrap()
}

#[test]
fn it_surfaces_and_strikes_everything_near_it_at_once() {
    let cards = json!({"kraken":kraken(&json!({})),
        "deep":minion(&json!({"submerge":true})),
        "warded":minion(&json!({"ward":true}))});
    scenario(&cards, &["kraken", "deep", "warded"], |session| {
        play_site(session, "lake", "C4")?;
        let kraken = summon(session, "kraken", "C4", Some("underwater"))?;
        let deep = summon(session, "deep", "C4", Some("underwater"))?;
        pass(session, "atlas")?;
        play_site(session, "lake", "C1")?;
        pass(session, "spellbook")?;
        let warded = summon(session, "warded", "C4", None)?;
        let plain = summon(session, "plain", "C4", None)?;
        let before = life(session, "north");
        let events = activate(session)?;
        assert_eq!(count(&events, "minion-surfaced"), 1);
        let kraken = unit(session, &kraken)?;
        assert_eq!(kraken["region"], "surface");
        assert_eq!(kraken["tapped"], true);
        assert_eq!(kraken["stealthed"], false, "its strikes end Stealth");
        assert_eq!(kraken["damage"], 0, "nothing strikes back");
        assert!(unit(session, &plain).is_none());
        assert_eq!(unit(session, &warded)?["warded"], false);
        assert_eq!(unit(session, &warded)?["damage"], 0);
        assert_eq!(unit(session, &deep)?["damage"], 0, "still under water");
        assert_eq!(life(session, "north"), before - 4, "its own Avatar too");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn on_the_surface_it_may_be_used_for_nothing() {
    let cards = json!({"kraken":kraken(&json!({}))});
    scenario(&cards, &["kraken", "plain", "plain"], |session| {
        play_site(session, "lake", "C4")?;
        let kraken = summon(session, "kraken", "C4", None)?;
        let plain = summon(session, "plain", "C4", None)?;
        let events = activate(session)?;
        assert_eq!(count(&events, "minion-surfaced"), 0);
        assert_eq!(count(&events, "strike-damage-allocated"), 0);
        assert_eq!(unit(session, &kraken)?["tapped"], true, "no refund");
        assert_eq!(unit(session, &plain)?["damage"], 0);
        checkpoint(session);
        Some(())
    });
}

#[test]
fn surfacing_is_not_entering_so_a_sites_power_bar_does_not_stop_it() {
    let effects = json!([surface(), if_surfaced(false), {"op":"draw","zone":"atlas","count":1}]);
    let cards = json!({"riser":minion(&with(json!({"submerge":true,"charge":true}), &ability(&effects))),
        "relic":spell("artifact", &json!({"grantsBearerPower":2})),
        "sink":spell("magic", &json!({"effectProgram":{
            "selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
            "effects":[{"op":"submerge","recipients":"target"}]}})),
        "bar":{"cardType":"site","elements":["water"],
            "preventsUnitsWithPowerAtLeastFromEntering":3}});
    let atlas = ["bar", "bar", "bar", "bar", "land"];
    let spells = ["riser", "relic", "sink", "plain"];
    common::scenario(&cards, &atlas, &spells, |session| {
        play_site(session, "bar", "C4")?;
        let riser = summon(session, "riser", "C4", None)?;
        let (relic, _) = act(session, |d| {
            d["kind"] == "cast-artifact" && d["bearer"]["instanceId"] == riser
        })?;
        act(session, |d| {
            d["kind"] == "cast-magic" && d["target"]["instanceId"] == riser
        })?;
        assert_eq!(unit(session, &riser)?["region"], "underwater");
        let events = activate(session)?;
        assert_eq!(event(&events, "minion-surfaced")?["cell"], "C4");
        assert_eq!(count(&events, "site-drawn"), 0);
        assert_eq!(unit(session, &riser)?["region"], "surface");
        let artifacts = state(session)["realm"]["artifacts"].clone();
        assert_eq!(artifacts[0]["instanceId"], relic["cardInstanceId"]);
        assert_eq!(artifacts[0]["bearer"]["instanceId"], riser);
        checkpoint(session);
        Some(())
    });
}

/// A minion that gives its nearby allies, in its own region, three more power.
fn booster(extra: &Value) -> Value {
    with(
        json!({"staticProgram":{"effects":[{"op":"mod-power","amount":3,"recipients":
            {"area":"source","relation":"nearby","kind":"minion","controller":"allied",
                "excludeSource":true}}]}}),
        extra,
    )
}

/// Summons both, damages `hurt` by two, and sends both under water.
fn hurt_and_sunk(session: &mut Session, hurt: &str, other: &str) -> Option<(Value, Value)> {
    play_site(session, "lake", "C4")?;
    pass(session, "atlas")?;
    play_site(session, "lake", "C1")?;
    pass(session, "spellbook")?;
    let other = summon(session, other, "C4", None)?;
    let hurt = summon(session, hurt, "C4", None)?;
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == "bolt" && d["target"]["instanceId"] == hurt
    })?;
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == "sink"
    })?;
    assert_eq!(unit(session, &hurt)?["region"], "underwater");
    assert_eq!(unit(session, &hurt)?["damage"], 2);
    Some((hurt, other))
}

fn sinking(cards: &mut Value) {
    cards["bolt"] = spell("magic", &json!({"damageTargetUnit":2}));
    cards["sink"] = spell(
        "magic",
        &json!({"effectProgram":{"effects":[{"op":"submerge",
            "recipients":{"query":{"area":"realm","kind":"minion-or-artifact"}}}]}}),
    );
}

#[test]
fn a_source_that_dies_as_it_surfaces_strikes_nothing() {
    let mut cards = json!({"kraken":kraken(&json!({"defense":1})),
        "helper":minion(&booster(&json!({"submerge":true})))});
    sinking(&mut cards);
    scenario(&cards, &["kraken", "helper", "bolt", "sink"], |session| {
        let (kraken, _) = hurt_and_sunk(session, "kraken", "helper")?;
        let before = life(session, "north");
        let events = activate(session)?;
        assert_eq!(count(&events, "minion-surfaced"), 1);
        assert_eq!(count(&events, "strike-damage-allocated"), 0);
        assert!(unit(session, &kraken).is_none());
        assert_eq!(life(session, "north"), before);
        checkpoint(session);
        Some(())
    });
}

#[test]
fn the_answer_is_kept_while_a_deathrite_waits() {
    let mut cards = json!({"kraken":kraken(&booster(&json!({}))),
        "mourner":minion(&json!({"defense":1,"submerge":true,
            "deathriteProgram":{"effects":[{"op":"draw-card"}]}}))});
    sinking(&mut cards);
    scenario(&cards, &["kraken", "mourner", "bolt", "sink"], |session| {
        let (mourner, _) = hurt_and_sunk(session, "mourner", "kraken")?;
        let before = life(session, "north");
        let events = activate(session)?;
        assert_eq!(count(&events, "minion-surfaced"), 1);
        assert_eq!(count(&events, "strike-damage-allocated"), 0);
        assert_eq!(state(session)["phase"], "ability-choice");
        checkpoint(session);
        act(session, |d| {
            d["kind"] == "choose-ability-draw" && d["zone"] == "atlas"
        })?;
        assert!(unit(session, &mourner).is_none());
        assert_eq!(life(session, "north"), before - 4, "then it strikes");
        checkpoint(session);
        Some(())
    });
}

#[test]
fn an_immobile_source_strikes_the_next_squares_and_hidden_units() {
    let cards = json!({"kraken":kraken(&json!({"immobile":true})),
        "hidden":minion(&json!({"stealth":true}))});
    scenario(&cards, &["kraken", "hidden", "plain"], |session| {
        play_site(session, "lake", "C4")?;
        let kraken = summon(session, "kraken", "C4", Some("underwater"))?;
        pass(session, "atlas")?;
        play_site(session, "lake", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "lake", "C3")?;
        let hidden = summon(session, "hidden", "C3", None)?;
        activate(session)?;
        assert_eq!(unit(session, &kraken)?["region"], "surface");
        assert!(unit(session, &hidden).is_none());
        checkpoint(session);
        Some(())
    });
}

#[test]
fn a_large_minion_surfaces_on_all_its_squares() {
    let cards = json!({"kraken":kraken(&json!({"occupiesSquareArea":2}))});
    scenario(&cards, &["kraken", "plain", "plain"], |session| {
        for (north, south) in [("C4", "C1"), ("B4", "B1"), ("C3", "C2"), ("B3", "B2")] {
            play_site(session, "lake", north)?;
            if north == "B3" {
                break;
            }
            pass(session, "atlas")?;
            play_site(session, "lake", south).or_else(|| play_site(session, "land", south))?;
            pass(session, "atlas")?;
        }
        let (summoned, _) = act(session, |d| {
            d["kind"] == "summon-minion" && d["cardId"] == "kraken" && d["region"] == "underwater"
        })?;
        let kraken = &summoned["cardInstanceId"];
        activate(session)?;
        let kraken = unit(session, kraken)?;
        assert_eq!(kraken["region"], "surface");
        assert_eq!(kraken["occupiedCells"].as_array()?.len(), 4);
        checkpoint(session);
        Some(())
    });
}

#[test]
fn only_settled_shapes_load() {
    let load = |extra: &Value| {
        let cards = json!({"source":minion(extra)});
        Game::from_manifest_json(&manifest(
            1,
            &cards,
            &["land"; 5],
            &["source", "source", "plain"],
        ))
        .map(|_| ())
        .map_err(|error| error.to_string())
    };
    let draw = json!({"op":"draw-card"});
    load(&ability(&json!([surface(), if_surfaced(true), draw]))).unwrap();
    for (effects, expected) in [
        (
            json!([if_surfaced(true), draw]),
            "requires an earlier surface",
        ),
        (
            json!([if_surfaced(true), surface()]),
            "requires an earlier surface",
        ),
        (
            json!([surface(), {"op":"damage","amount":1,
                "recipients":{"query":{"area":"source","relation":"nearby"}}}]),
            "location after a surface",
        ),
        (json!([{"op":"surface"}]), "recipients"),
        (json!([{"op":"surface","recipients":"target"}]), "source"),
        (
            json!([{"op":"surface","recipients":"source","cell":"C4"}]),
            "cell",
        ),
        (
            json!([surface(), {"op":"if","condition":"source-surfaced","then":1}, draw]),
            "activatedProgram",
        ),
    ] {
        let error = load(&ability(&effects)).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
    for field in [
        "genesisProgram",
        "atEndOfControllerTurnProgram",
        "atStartOfControllerTurnProgram",
        "deathriteProgram",
    ] {
        let error = load(&json!({field:{"effects":[surface()]}})).unwrap_err();
        assert!(error.contains("surface is unsupported"), "{error}");
    }
}
