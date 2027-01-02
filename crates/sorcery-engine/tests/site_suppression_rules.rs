//! Abilities that silence or disable sites, and minions disabled while another card is in the
//! realm. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, minion, pass, play_site, scenario, spell, state, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const ALL: [&str; 6] = ["hall", "pond", "hall", "pond", "land", "pond"];

fn cards(extra: &Value) -> Value {
    common::with(
        json!({
            // One mana off ordinary minions shows whether a site still has its ability.
            "hall":{"cardType":"site","elements":["earth"],"activatedProgram":{
                "limit":"once-per-turn","program":{"effects":[
                    {"op":"choose-site","area":"adjacent-to-source"},
                    {"op":"flood-site","site":"chosen","duration":"this-turn"}]}}},
            "pond":{"cardType":"site","elements":["water"]},
        }),
        extra,
    )
}

fn usable(session: &Session) -> bool {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .any(|action| action.descriptor["kind"] == "activate-program")
}

fn mana(session: &Session, seat: &str) -> u64 {
    state(session)["players"][seat]["mana"].as_u64().unwrap()
}

#[test]
fn nearby_sites_are_silenced_until_the_next_turn_and_keep_their_mana() {
    let hush = minion(&json!({"genesisProgram":{"effects":[
        {"op":"suppress-sites","sites":"near-source","how":"silenced","duration":"until-your-next-turn"}]}}));
    scenario(
        &cards(&json!({"hush":hush})),
        &ALL,
        &["hush", "plain", "hush", "plain", "hush", "plain"],
        |session| {
            play_site(session, "hall", "C4")?;
            assert!(usable(session));
            let before = mana(session, "north");
            summon(session, "hush", "C4", None)?;
            assert_eq!(mana(session, "north"), before);
            assert!(!usable(session));
            checkpoint(session);
            pass(session, "atlas")?;
            play_site(session, "pond", "C1")?;
            pass(session, "atlas")?;
            assert!(usable(session), "it ended as the turn began");
            Some(())
        },
    );
}

#[test]
fn a_site_without_affinity_is_land_until_its_silencer_leaves() {
    let silencer = minion(&json!({"defense":1,"genesisProgram":{
        "selection":{"kind":"site","relation":"adjacent"},
        "effects":[{"op":"suppress-sites","sites":"target","how":"silenced-without-affinity",
            "duration":"while-source-in-realm"}]}}));
    let bolt = spell(
        "magic",
        &json!({"effectProgram":{
        "selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
        "effects":[{"op":"damage","amount":3,"recipients":"target"}]}}),
    );
    scenario(
        &cards(
            &json!({"silencer":silencer,"bolt":bolt,"swimmer":minion(&json!({"submerge":true}))}),
        ),
        &ALL,
        &["silencer", "bolt", "swimmer", "plain", "bolt", "swimmer"],
        |session| {
            play_site(session, "pond", "C4")?;
            let water = |session: &Session| {
                session.legal_actions().unwrap().iter().any(|action| {
                    action.descriptor["kind"] == "summon-minion"
                        && action.descriptor["region"] == "underwater"
                })
            };
            assert!(water(session));
            let silencer = summon(session, "silencer", "C4", None)?;
            act(session, |d| {
                d.to_string().contains("\"C4\"")
                    && d["kind"] != "summon-minion"
                    && d["kind"] != "cast-magic"
            })?;
            assert_eq!(state(session)["siteMarks"].as_array()?.len(), 1);
            assert!(!water(session));
            checkpoint(session);
            act(session, |d| {
                d["kind"] == "cast-magic" && d["target"]["instanceId"] == silencer
            })?;
            assert!(unit(session, &silencer).is_none());
            assert!(water(session), "it ends with its source");
            checkpoint(session);
            pass(session, "atlas")?;
            assert!(state(session).get("siteMarks").is_none());
            Some(())
        },
    );
}

#[test]
fn what_stands_here_stays_disabled_while_the_source_is_in_the_realm() {
    let legion = minion(
        &json!({"defense":1,"atEndOfControllerTurnProgram":{"effects":[
        {"op":"disable","recipients":{"query":{"area":"source","kind":"minion","excludeSource":true}},
            "duration":"while-source-in-realm"},
        {"op":"suppress-sites","sites":"source","how":"disabled","duration":"while-source-in-realm"}]}}),
    );
    let bolt = spell(
        "magic",
        &json!({"effectProgram":{
        "selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
        "effects":[{"op":"damage","amount":3,"recipients":"target"}]}}),
    );
    scenario(
        &cards(&json!({"legion":legion,"bolt":bolt,"sneak":minion(&json!({"stealth":true}))})),
        &ALL,
        &["legion", "sneak", "plain", "bolt", "plain", "bolt"],
        |session| {
            let moves = |session: &Session, id: &Value| {
                session.legal_actions().unwrap().iter().any(|action| {
                    action.descriptor["kind"] == "move-and-attack"
                        && action.descriptor["unitInstanceId"] == *id
                })
            };
            play_site(session, "hall", "C4")?;
            let sneak = summon(session, "sneak", "C4", None)?;
            let legion = summon(session, "legion", "C4", None)?;
            assert!(usable(session));
            pass(session, "atlas")?;
            assert_eq!(unit(session, &sneak)?["stealthed"], false);
            checkpoint(session);
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            assert!(!moves(session, &sneak));
            assert!(moves(session, &legion));
            assert!(!usable(session), "the site is disabled too");
            assert_eq!(
                mana(session, "north"),
                0,
                "a disabled site provides nothing"
            );
            pass(session, "spellbook")?;
            act(session, |d| {
                d["kind"] == "cast-magic" && d["target"]["instanceId"] == legion
            })?;
            pass(session, "atlas")?;
            assert!(moves(session, &sneak));
            assert!(usable(session));
            assert_eq!(mana(session, "north"), 1);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn unsupported_suppressions_are_refused() {
    let load = |card: Value| {
        sorcery_engine::game::Game::from_manifest_json(&common::manifest(
            1,
            &json!({"odd":card}),
            &["land"; 6],
            &["odd", "odd", "odd", "odd", "odd", "plain"],
        ))
    };
    let op = |sites: &str, duration: &str| {
        json!({"effects":[
        {"op":"suppress-sites","sites":sites,"how":"silenced","duration":duration}]})
    };
    assert!(
        load(minion(
            &json!({"genesisProgram":op("source", "while-source-in-realm")})
        ))
        .is_ok()
    );
    for card in [
        minion(&json!({"genesisProgram":op("near-source", "this-turn")})),
        minion(&json!({"genesisProgram":op("target", "until-your-next-turn")})),
        minion(&json!({"deathriteProgram":op("source", "until-your-next-turn")})),
        spell(
            "magic",
            &json!({"effectProgram":op("near-source", "until-your-next-turn")}),
        ),
        spell(
            "magic",
            &json!({"effectProgram":{"selection":{"kind":"unit","unitKind":"minion","relation":"nearby"},
            "effects":[{"op":"disable","recipients":"target","duration":"while-source-in-realm"}]}}),
        ),
    ] {
        assert!(load(card.clone()).is_err(), "{card}");
    }
}
