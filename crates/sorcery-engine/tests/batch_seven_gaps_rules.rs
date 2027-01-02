//! Gaps that converting real cards showed: both levels of a site from a Genesis, walks that end
//! in death, and a spell that needs a stronger ally. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, minion, pass, play_site, scenario, spell, state, summon, unit};
use serde_json::json;

const LAND: [&str; 6] = ["land"; 6];

#[test]
fn a_genesis_reaches_both_levels_of_sites() {
    let sting = |relation: &str| {
        json!({"effects":[{"op":"damage","amount":1,
        "recipients":{"query":{"area":"source","relation":relation,"kind":"minion"}}}]})
    };
    let cards = json!({"mole":minion(&json!({"burrowing":true})),
        "hole":minion(&json!({"genesisProgram":sting("adjacent-sites")})),
        "kelp":{"cardType":"site","elements":["earth"],"genesisProgram":{
            "selection":{"kind":"site","relation":"nearby"},
            "effects":[{"op":"damage","amount":1,
                "recipients":{"query":{"area":"location","relation":"source-site","kind":"minion"}}}]}}});
    scenario(
        &cards,
        &["land", "kelp", "land", "kelp", "land", "kelp"],
        &["mole", "hole", "mole", "plain", "plain", "hole"],
        |session| {
            play_site(session, "land", "C4")?;
            let below = summon(session, "mole", "C4", Some("underground"))?;
            let above = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "kelp", "C3")?;
            act(session, |d| d.to_string().contains("C4"))?;
            assert_eq!(unit(session, &below)?["damage"], 1);
            summon(session, "hole", "C3", None)?;
            assert_eq!(unit(session, &below)?["damage"], 2);
            assert_eq!(unit(session, &above)?["damage"], 2);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_walk_ends_where_the_walker_dies() {
    let blow = json!({"op":"damage","amount":1,
        "recipients":{"query":{"area":"source","kind":"minion","relation":"here","excludeSource":true}}});
    let advance = json!({"op":"special","what":"advance"});
    let cards = json!({
        "runner":minion(&json!({"burrowing":true,"genesisProgram":{"effects":[
            {"op":"choose-direction"}, advance, blow, advance, blow]}})),
        "ash":{"cardType":"site","elements":["earth"],
            "staticProgram":{"effects":[{"op":"special","what":"kill-below-near"}]}}});
    scenario(
        &cards,
        &["land", "ash", "land", "ash", "land", "land"],
        &["runner", "plain", "runner", "plain", "runner", "plain"],
        |session| {
            for (card, cell) in [
                ("land", "C4"),
                ("ash", "C1"),
                ("land", "C3"),
                ("land", "C2"),
            ] {
                play_site(session, card, cell)?;
                pass(session, "atlas")?;
            }
            let runner = summon(session, "runner", "C4", Some("underground"))?;
            act(session, |d| d["shotDirection"] == "south")?;
            // The ash at C1 reaches C2, the second step.
            assert!(unit(session, &runner).is_none());
            assert_eq!(state(session)["phase"], "main");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_spell_for_a_stronger_ally_needs_one() {
    let cards = json!({"urge":spell("magic", &json!({"effectProgram":{
            "selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
            "effects":[{"op":"choose-unit","relation":"anywhere","alliedOnly":true,"only":"stronger-than-target"},
                {"op":"damage","amount":1,"recipients":"chosen"}]}})),
        "giant":minion(&json!({"attack":5,"defense":5}))});
    scenario(
        &cards,
        &LAND,
        &["urge", "giant", "urge", "plain", "giant", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let plain = summon(session, "plain", "C4", None)?;
            let aims = |session: &sorcery_engine::session::Session| {
                session.legal_actions().unwrap().iter().any(|action| {
                    action.descriptor["cardId"] == "urge"
                        && action.descriptor["target"]["instanceId"] == plain
                })
            };
            assert!(!aims(session));
            summon(session, "giant", "C4", None)?;
            aims(session).then_some(())?;
            checkpoint(session);
            Some(())
        },
    );
}
