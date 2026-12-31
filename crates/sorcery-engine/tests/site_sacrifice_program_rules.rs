//! A site that sacrifices itself, once its controller has enough affinity, to damage every unit
//! at the sites near it. Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, event, manifest, minion, pass, play_site, scenario, state, summon,
    unit, with,
};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

const ATLAS: [&str; 7] = [
    "volcano", "ember", "volcano", "ember", "volcano", "ember", "land",
];

fn eruption() -> Value {
    json!({"cost":[{"cost":"sacrifice-self"}],"requires":{"affinity":"fire","atLeast":3},
        "program":{"effects":[{"op":"damage","amount":3,
            "recipients":{"query":{"area":"sites-near-source"}}}]}})
}

fn volcano(elements: &Value) -> Value {
    json!({"cardType":"site","elements":elements,"activatedProgram":eruption()})
}

fn cards(extra: &Value) -> Value {
    with(
        json!({
            "volcano":volcano(&json!(["fire"])),
            "ember":{"cardType":"site","elements":["fire"],
                "siteAffinity":{"air":0,"earth":0,"fire":2,"water":0}},
            "tough":minion(&json!({"defense":9,"burrowing":true,"submerge":true})),
        }),
        extra,
    )
}

fn erupt(session: &mut Session) -> Option<Events> {
    act(session, |d| d["kind"] == "activate-program").map(|(_, events)| events)
}

/// North holds a volcano at C4 and an ember at C3; South an ember at C1.
fn settle(session: &mut Session) -> Option<()> {
    play_site(session, "volcano", "C4")?;
    assert!(erupt(session).is_none(), "one fire is not three");
    pass(session, "atlas")?;
    play_site(session, "ember", "C1")?;
    Some(())
}

fn damage(session: &Session, id: &Value) -> Option<u64> {
    unit(session, id)?["damage"].as_u64()
}

fn at(events: &Events, kind: &str) -> usize {
    events
        .iter()
        .position(|(event, _)| event == kind)
        .unwrap_or_else(|| panic!("{kind} in {events:?}"))
}

#[test]
fn it_hits_both_sides_in_every_region_near_it_and_then_becomes_rubble() {
    let spells = ["tough", "tough", "plain", "plain", "tough"];
    scenario(&cards(&json!({})), &ATLAS, &spells, |session| {
        play_site(session, "volcano", "C4")?;
        let below = summon(session, "tough", "C4", Some("underground"))?;
        assert!(erupt(session).is_none(), "one fire is not three");
        let life = |session: &Session, seat: &str| {
            state(session)["players"][seat]["avatar"]["life"]
                .as_u64()
                .unwrap()
        };
        pass(session, "atlas")?;
        play_site(session, "ember", "C1")?;
        let far = summon(session, "tough", "C1", None)?;
        pass(session, "atlas")?;
        play_site(session, "ember", "C3")?;
        let atop = summon(session, "tough", "C3", None)?;
        let weak = summon(session, "plain", "C4", None)?;
        let (north, south) = (life(session, "north"), life(session, "south"));
        checkpoint(session);
        let site = state(session)["realm"]["sites"]["C4"]["instanceId"].clone();
        let events = erupt(session)?;
        assert_eq!(event(&events, "site-sacrificed")?["instanceId"], site);
        assert!(at(&events, "site-sacrificed") < at(&events, "damage-dealt"));
        assert!(at(&events, "minion-died") < at(&events, "rubble-created"));
        assert_eq!(damage(session, &below), Some(3), "underground");
        assert_eq!(damage(session, &atop), Some(3), "at the next site");
        assert_eq!(damage(session, &far), Some(0), "two squares off");
        assert!(unit(session, &weak).is_none());
        assert_eq!(life(session, "north"), north - 3, "avatars are units");
        assert_eq!(life(session, "south"), south);
        assert_eq!(state(session)["realm"]["sites"]["C4"]["rubble"], true);
        assert!(
            state(session)["players"]["north"]["cemetery"]
                .to_string()
                .contains(site.as_str()?)
        );
        assert!(erupt(session).is_none());
        checkpoint(session);
        Some(())
    });
}

#[test]
fn it_stays_until_the_deaths_it_caused_have_resolved() {
    let extra = json!({"mourner":minion(&json!({
        "deathriteProgram":{"effects":[{"op":"draw-card"}]}}))});
    scenario(
        &cards(&extra),
        &ATLAS,
        &["mourner", "tough", "plain"],
        |session| {
            settle(session)?;
            pass(session, "atlas")?;
            play_site(session, "ember", "C3")?;
            summon(session, "mourner", "C4", None)?;
            let events = erupt(session)?;
            assert!(event(&events, "rubble-created").is_none());
            assert_eq!(state(session)["phase"], "ability-choice");
            assert!(state(session)["realm"]["sites"]["C4"]["rubble"].is_null());
            checkpoint(session);
            let (_, events) = act(session, |d| {
                d["kind"] == "choose-ability-draw" && d["zone"] == "atlas"
            })?;
            assert!(event(&events, "rubble-created").is_some());
            assert_eq!(state(session)["realm"]["sites"]["C4"]["rubble"], true);
            assert_eq!(state(session)["phase"], "main");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn units_that_need_its_water_die_only_after_the_damage() {
    let extra = json!({"volcano":volcano(&json!(["fire", "water"])),
        "swimmer":minion(&json!({"defense":9,"submerge":true}))});
    scenario(
        &cards(&extra),
        &ATLAS,
        &["swimmer", "tough", "plain"],
        |session| {
            settle(session)?;
            pass(session, "atlas")?;
            play_site(session, "ember", "C3")?;
            let below = summon(session, "swimmer", "C4", Some("underwater"))?;
            let events = erupt(session)?;
            assert!(at(&events, "damage-dealt") < at(&events, "rubble-created"));
            assert!(at(&events, "rubble-created") < at(&events, "minion-died"));
            assert!(unit(session, &below).is_none(), "Rubble is dry");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn unsettled_costs_requirements_and_places_are_refused_at_load() {
    let change = |path: &str, value: Value| {
        let mut program = eruption();
        *program.pointer_mut(path).unwrap() = value;
        volcano(&json!(["fire"]))
            .as_object()
            .map(|site| {
                let mut site = site.clone();
                site["activatedProgram"] = program;
                Value::Object(site)
            })
            .unwrap()
    };
    let refused = |cards: Value, expected: &str| {
        let encoded = manifest(1, &cards, &ATLAS, &["plain", "tough", "plain"]);
        let error = Game::from_manifest_json(&encoded)
            .expect_err("unsettled site ability admitted")
            .to_string();
        assert!(error.contains(expected), "{expected}: {error}");
    };
    let flood = json!([{"op":"choose-site","area":"adjacent-to-source"},
        {"op":"flood-site","site":"chosen","duration":"this-turn"}]);
    let query = |extra: &Value| with(json!({"area":"sites-near-source"}), extra);
    for (path, value, expected) in [
        ("/cost", json!([]), "needs a cost or"),
        (
            "/cost",
            json!([{"cost":"sacrifice-self"},{"cost":"sacrifice-self"}]),
            "at most once",
        ),
        (
            "/cost",
            json!([{"cost":"sacrifice-self"},{"cost":"mana","amount":1}]),
            "cost is unsupported",
        ),
        (
            "/cost/0",
            json!({"cost":"sacrifice-self","kind":"site"}),
            "unknown field",
        ),
        ("/requires/atLeast", json!(0), "atLeast must be 1-20"),
        ("/requires/affinity", json!("wood"), "unknown variant"),
        (
            "/requires",
            json!({"affinity":"fire","atLeast":3,"extra":1}),
            "unknown field",
        ),
        ("/program/effects", flood, "effects[0] is unsupported"),
        (
            "/program/effects/0/recipients/query",
            query(&json!({"relation":"nearby"})),
            "cannot use a relation",
        ),
        (
            "/program/effects/0/recipients/query",
            query(&json!({"kind":"minion","subtype":"Beast"})),
            "is unsupported",
        ),
        (
            "/program/effects/0/recipients/query",
            json!({"area":"source"}),
            "is unsupported",
        ),
    ] {
        refused(cards(&json!({"volcano":change(path, value)})), expected);
    }
    let unit_ability = |program: Value| minion(&json!({"activatedProgram":program}));
    refused(
        cards(&json!({"plain":unit_ability(eruption())})),
        "supported only on sites",
    );
    refused(
        cards(&json!({"plain":unit_ability(json!({"cost":[{"cost":"tap"}],
            "program":eruption()["program"]}))})),
        "sites-near-source is unsupported",
    );
}

/// The site's water held one minion up, and counting it kept the other alive.
#[test]
fn everything_its_departure_kills_dies_together_and_the_player_orders_the_deathrites() {
    let last =
        |amount: u8| json!({"effects":[{"op":"lose-life","who":"opponent","amount":amount}]});
    let extra = json!({
        "volcano":volcano(&json!(["fire","water"])),
        "swimmer":minion(&json!({"defense":9,"submerge":true,"deathriteProgram":last(1)})),
        "proud":minion(&json!({"defense":2,"deathriteProgram":last(2),
            "staticProgram":{"effects":[{"op":"mod-power","recipients":"self","amount":1,
                "per":{"sites":{"area":"realm","controller":"allied"}}}]}})),
    });
    let spells = ["swimmer", "proud", "tough", "plain"];
    scenario(&cards(&extra), &ATLAS, &spells, |session| {
        play_site(session, "volcano", "C4")?;
        let swimmer = summon(session, "swimmer", "C4", Some("underwater"))?;
        pass(session, "atlas")?;
        play_site(session, "ember", "C1")?;
        let foe = summon(session, "tough", "C4", None)?;
        pass(session, "atlas")?;
        play_site(session, "ember", "C3")?;
        let proud = summon(session, "proud", "C3", None)?;
        let events = erupt(session)?;
        assert_eq!(damage(session, &foe), Some(3), "an enemy unit");
        assert!(event(&events, "rubble-created").is_some());
        assert_eq!(state(session)["phase"], "trigger-order");
        let offered: Vec<_> = session
            .legal_actions()
            .unwrap()
            .iter()
            .map(|action| action.descriptor["sourceInstanceId"].clone())
            .collect();
        assert_eq!(offered.len(), 2);
        assert!(offered.contains(&swimmer) && offered.contains(&proud));
        checkpoint(session);
        act(session, |d| d["sourceInstanceId"] == proud)?;
        assert!(unit(session, &swimmer).is_none() && unit(session, &proud).is_none());
        assert_eq!(state(session)["players"]["south"]["avatar"]["life"], 20 - 3);
        checkpoint(session);
        Some(())
    });
}
