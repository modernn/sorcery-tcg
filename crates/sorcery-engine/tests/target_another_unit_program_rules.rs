//! A target that must be another unit than the source. Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, manifest, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

fn hit_another(extra: &Value) -> Value {
    json!({"selection":common::with(
            json!({"kind":"unit","unitKind":"minion","relation":"nearby","excludeSource":true}), extra),
        "effects":[{"op":"damage","amount":1,"recipients":"target"}]})
}

fn targets(session: &Session) -> Vec<Value> {
    let mut ids: Vec<_> = session
        .legal_actions()
        .unwrap()
        .iter()
        .map(|action| action.descriptor["target"]["instanceId"].clone())
        .filter(|id| !id.is_null())
        .collect();
    ids.dedup();
    ids
}

#[test]
fn a_genesis_offers_the_others_and_asks_nothing_when_alone() {
    let cards = json!({"brute":minion(&json!({"genesisProgram":hit_another(&json!({}))}))});
    scenario(
        &cards,
        &["land"; 6],
        &["brute", "brute", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let first = summon(session, "brute", "C4", None)?;
            assert_eq!(state(session)["phase"], "main", "nobody else to target");
            assert_eq!(unit(session, &first)?["damage"], 0);
            let second = summon(session, "brute", "C4", None)?;
            checkpoint(session);
            assert_eq!(targets(session), [first.clone()]);
            act(session, |d| d["target"]["instanceId"] == first)?;
            assert_eq!(unit(session, &first)?["damage"], 1);
            assert_eq!(unit(session, &second)?["damage"], 0);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn an_activated_ability_leaves_out_only_its_own_source() {
    let cards = json!({"brute":minion(&json!({"charge":true,
        "activatedProgram":{"cost":[{"cost":"tap"}],"program":hit_another(&json!({}))}}))});
    scenario(
        &cards,
        &["land"; 6],
        &["brute", "brute", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let first = summon(session, "brute", "C4", None)?;
            assert_eq!(targets(session), Vec::<Value>::new());
            let second = summon(session, "brute", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            let pairs: std::collections::BTreeSet<_> = session
                .legal_actions()
                .unwrap()
                .iter()
                .filter(|action| action.descriptor["kind"] == "activate-program")
                .map(|action| {
                    (
                        action.descriptor["sourceInstanceId"].to_string(),
                        action.descriptor["target"]["instanceId"].to_string(),
                    )
                })
                .collect();
            let (first, second) = (first.to_string(), second.to_string());
            assert_eq!(
                pairs,
                [(first.clone(), second.clone()), (second, first)].into()
            );
            Some(())
        },
    );
}

#[test]
fn it_needs_a_source_in_the_realm_and_a_unit_target() {
    let loads = |card: Value| {
        let cards = json!({"card":card});
        Game::from_manifest_json(&manifest(
            1,
            &cards,
            &["land"; 6],
            &["card", "plain", "plain"],
        ))
        .is_ok()
    };
    let genesis = |extra: &Value| minion(&json!({"genesisProgram":hit_another(extra)}));
    let magic = |extra: &Value| spell("magic", &json!({"effectProgram":hit_another(extra)}));
    assert!(loads(genesis(&json!({}))));
    assert!(loads(magic(&json!({"excludeSource":false}))));
    assert!(!loads(magic(&json!({}))));
    assert!(!loads(genesis(&json!({"excludeSource":null}))));
    assert!(!loads(genesis(&json!({"excludeSource":"yes"}))));
    let mut place = hit_another(&json!({}));
    place["selection"] = json!({"kind":"location","relation":"nearby","excludeSource":true});
    assert!(!loads(minion(
        &json!({"activatedProgram":{"cost":[{"cost":"tap"}],"program":place}})
    )));
}

#[test]
fn a_large_source_is_left_out_on_every_square_and_an_avatar_counts_as_another() {
    let mut program = hit_another(&json!({"unitKind":null}));
    program["effects"][0]["amount"] = json!(2);
    let cards = json!({"whale":minion(&json!({"occupiesSquareArea":2,"genesisProgram":program}))});
    scenario(
        &cards,
        &["land"; 10],
        &["whale", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            for (theirs, mine) in [("C1", "C3"), ("C2", "B4"), ("B1", "B3")] {
                pass(session, "atlas")?;
                play_site(session, "land", theirs)?;
                pass(session, "atlas")?;
                play_site(session, "land", mine)?;
            }
            let (whale, _) = act(session, |d| {
                d["kind"] == "summon-minion" && d["cardId"] == "whale" && d["cells"][3] == "C4"
            })?;
            let avatar = state(session)["players"]["north"]["avatar"]["card"]["instanceId"].clone();
            let offered = targets(session);
            assert!(offered.contains(&avatar));
            assert!(!offered.contains(&whale["cardInstanceId"]));
            act(session, |d| d["target"]["instanceId"] == avatar)?;
            assert_eq!(state(session)["players"]["north"]["avatar"]["life"], 18);
            checkpoint(session);
            Some(())
        },
    );
}
