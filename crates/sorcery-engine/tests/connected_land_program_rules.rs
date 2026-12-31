//! Power counted from the land joined to the source's own site. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, manifest, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::contract::Seat;
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

fn root(per: &Value) -> Value {
    minion(
        &json!({"attack":1,"defense":1,"burrowing":true,"staticProgram":{"effects":[
        {"op":"mod-power","amount":1,"recipients":"self","per":per}]}}),
    )
}

fn power(session: &Session, id: &Value) -> u64 {
    session.public_view(Seat::North).unwrap()["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["instanceId"] == *id)
        .unwrap()["attack"]
        .as_u64()
        .unwrap()
}

#[test]
fn it_counts_joined_land_of_either_player_from_above_and_below() {
    let cards = json!({"root":root(&json!({"connectedLand":"source"}))});
    for region in [None, Some("underground")] {
        scenario(
            &cards,
            &["land"; 6],
            &["root", "plain", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                let root = summon(session, "root", "C4", region)?;
                assert_eq!(power(session, &root), 2);
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                assert_eq!(power(session, &root), 2, "separate land is not counted");
                pass(session, "atlas")?;
                play_site(session, "land", "C3")?;
                assert_eq!(power(session, &root), 3);
                pass(session, "atlas")?;
                play_site(session, "land", "C2")?;
                assert_eq!(power(session, &root), 5, "C2 joins the two groups");
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn water_neither_counts_nor_joins_and_a_wounded_source_dies_when_its_land_floods() {
    let cards = json!({"root":root(&json!({"connectedLand":"source"})),
        "lake":{"cardType":"site","elements":["water"]},
        "bolt":spell("magic", &json!({"damageTargetUnit":2})),
        "tide":spell("aura", &json!({"affectedSitesAreFlooded":true}))});
    let atlas = ["land", "lake", "land", "lake", "land", "land"];
    let spells = ["root", "bolt", "tide", "plain"];
    scenario(&cards, &atlas, &spells, |session| {
        play_site(session, "land", "C4")?;
        let root = summon(session, "root", "C4", None)?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "land", "B4").or_else(|| play_site(session, "land", "C3"))?;
        assert_eq!(power(session, &root), 3);
        act(session, |d| {
            d["kind"] == "cast-magic" && d["target"]["instanceId"] == root
        })?;
        assert_eq!(unit(session, &root)?["damage"], 2);
        act(session, |d| {
            d["kind"] == "cast-aura" && d["cells"] == json!(["B3", "B4", "C3", "C4"])
        })?;
        assert!(unit(session, &root).is_none());
        checkpoint(session);
        Some(())
    });
    scenario(&cards, &atlas, &spells, |session| {
        play_site(session, "lake", "C4")?;
        let root = summon(session, "root", "C4", None)?;
        assert_eq!(power(session, &root), 1, "not at a land site");
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C3")?;
        assert_eq!(power(session, &root), 1);
        Some(())
    });
}

#[test]
fn rubble_joins() {
    let cards = json!({"root":root(&json!({"connectedLand":"source"})),
        "blast":spell("aura", &json!({
            "atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf":true}))});
    scenario(
        &cards,
        &["land"; 6],
        &["root", "blast", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let root = summon(session, "root", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            act(session, |d| {
                d["kind"] == "cast-aura" && d["cells"] == json!(["C3"])
            })?;
            pass(session, "atlas")?;
            act(session, |d| d["kind"] == "end-turn")?;
            while state(session)["phase"] == "start-turn" {
                act(session, |_| true)?;
            }
            assert_eq!(state(session)["realm"]["sites"]["C3"]["rubble"], true);
            assert_eq!(power(session, &root), 3);
            Some(())
        },
    );
}

#[test]
fn only_the_exact_shape_loads() {
    let load = |card: Value| {
        let cards = json!({ "root": card });
        Game::from_manifest_json(&manifest(
            1,
            &cards,
            &["land"; 6],
            &["root", "plain", "plain"],
        ))
    };
    assert!(load(root(&json!({"connectedLand":"source"}))).is_ok());
    for refused in [
        json!({"connectedLand":"realm"}),
        json!({"connectedLand":null}),
        json!({"connectedLand":"source","controller":"allied"}),
    ] {
        assert!(load(root(&refused)).is_err(), "{refused}");
    }
    let mut wide = root(&json!({"connectedLand":"source"}));
    wide["occupiesSquareArea"] = json!(2);
    assert!(load(wide).is_err());
}
