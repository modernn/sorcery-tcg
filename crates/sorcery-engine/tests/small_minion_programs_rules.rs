//! Returning a chosen minion to hand, playing the top site onto Rubble, sacrificing a site for
//! cards, a keyword held while Stealthed, and being bound to the edge of the realm. Every
//! fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, choose, event, minion, offered, pass, play_site, scenario, spell,
    state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

fn genesis(effects: &Value) -> Value {
    minion(&json!({"genesisProgram":{"effects":effects}}))
}

/// A Magic that sacrifices one of its caster's sites and, if it did, draws three sites.
fn effort() -> Value {
    spell(
        "magic",
        &json!({"effectProgram":{"effects":[
        {"op":"choose-site","area":"allied"},
        {"op":"if","condition":{"site-chosen":true},"then":2},
        {"op":"sacrifice-site","site":"chosen"},
        {"op":"draw","zone":"atlas","count":3}]}}),
    )
}

fn cast(session: &mut Session, card: &str) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card
    })
    .map(|(_, events)| events)
}

fn hand(session: &Session, seat: &str, zone: &str) -> usize {
    state(session)["players"][seat]["hand"][zone]
        .as_array()
        .unwrap()
        .len()
}

fn cemetery(session: &Session) -> usize {
    state(session)["players"]["north"]["cemetery"]
        .as_array()
        .unwrap()
        .len()
}

#[test]
fn a_chosen_minion_here_may_go_back_to_its_owner() {
    let fetcher = genesis(&json!([
        {"op":"choose-unit","relation":"here","kind":"minion","optional":true},
        {"op":"return-to-hand","recipients":"chosen"}]));
    for pick in ["other", "itself", "none"] {
        scenario(
            &json!({"fetcher":fetcher.clone(), "guarded":minion(&json!({"ward":true}))}),
            &["land"; 6],
            &["guarded", "fetcher", "plain", "plain", "plain", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                let guarded = summon(session, "guarded", "C4", None)?;
                pass(session, "spellbook")?;
                play_site(session, "land", "C1")?;
                let far = summon(session, "plain", "C1", None)?;
                let fetcher = summon(session, "fetcher", "C4", None)?;
                let targets: Vec<_> = session
                    .legal_actions()
                    .unwrap()
                    .iter()
                    .map(|a| a.descriptor["target"]["instanceId"].clone())
                    .collect();
                assert_eq!(targets.len(), 3, "both minions here, or nobody");
                assert!(!targets.contains(&far));
                checkpoint(session);
                let wanted = match pick {
                    "other" => guarded.clone(),
                    "itself" => fetcher.clone(),
                    _ => Value::Null,
                };
                let (_, events) = act(session, |d| d["target"]["instanceId"] == wanted)?;
                let back = event(&events, "minion-returned-to-hand");
                assert_eq!(back.is_some(), pick != "none");
                // Nobody is targeted, so the other player's Ward neither stops it nor breaks.
                assert!(event(&events, "ward-broken").is_none());
                assert_eq!(unit(session, &guarded).is_none(), pick == "other");
                assert_eq!(unit(session, &fetcher).is_none(), pick == "itself");
                if pick == "other" {
                    assert_eq!(back.unwrap()["owner"], "north");
                }
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_site_is_sacrificed_for_cards_and_rubble_is_built_on() {
    let builder = genesis(&json!([
        {"op":"choose-site","area":"adjacent-rubble"},
        {"op":"play-top-site","site":"chosen"}]));
    scenario(
        &json!({"builder":builder, "effort":effort(),
            "rich":{"cardType":"site","elements":["fire"],"genesisDiscardTopSpells":2}}),
        &[
            "land", "rich", "rich", "rich", "rich", "rich", "rich", "rich", "land",
        ],
        &[
            "builder", "effort", "plain", "plain", "builder", "effort", "plain", "plain", "plain",
            "plain",
        ],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "spellbook")?;
            play_site(session, "land", "C1")?;
            pass(session, "spellbook")?;
            play_site(session, "rich", "C3")?;
            cast(session, "effort")?;
            assert_eq!(offered(session), ["C3", "C4"], "its caster's own sites");
            let before = hand(session, "north", "atlas");
            let events = choose(session, "C3")?;
            assert_eq!(event(&events, "site-sacrificed").unwrap()["cell"], "C3");
            assert_eq!(hand(session, "north", "atlas"), before + 3);
            let builder = summon(session, "builder", "C4", None)?;
            assert_eq!(offered(session), ["C3"]);
            checkpoint(session);
            let dead = cemetery(session);
            let events = choose(session, "C3")?;
            let played = event(&events, "site-played")?;
            assert_eq!(played["cell"], "C3");
            if played["cardId"] == "rich" {
                assert_eq!(cemetery(session), dead + 2, "its own Genesis");
            }
            // The Avatar tapped for its own site only, and the builder stays.
            assert!(unit(session, &builder).is_some());
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_keyword_lasts_as_long_as_the_stealth() {
    let assassin = minion(&json!({"stealth":true,"charge":true,"staticProgram":{
        "condition":"source-has-stealth",
        "effects":[{"op":"grant-keyword","keyword":"lethal","recipients":"self"}]}}));
    scenario(
        &json!({"assassin":assassin, "ox":minion(&json!({"defense":9}))}),
        &["land"; 6],
        &["ox", "assassin", "ox", "assassin", "plain", "ox"],
        |session| {
            play_site(session, "land", "C4")?;
            let first = summon(session, "ox", "C4", None)?;
            let second = summon(session, "ox", "C4", None)?;
            pass(session, "spellbook")?;
            play_site(session, "land", "C1")?;
            let assassin = summon(session, "assassin", "C4", None)?;
            let strike = |session: &mut Session, target: &Value| {
                act(session, |d| {
                    d["kind"] == "move-and-attack"
                        && d["unitInstanceId"] == assassin
                        && d["path"].as_array().unwrap().len() == 1
                })?;
                act(session, |d| {
                    d["kind"] == "declare-attack" && d["target"]["instanceId"] == *target
                })?;
                while act(session, |d| {
                    d["kind"].as_str().unwrap().starts_with("decline")
                        || d["kind"] == "close-defend"
                })
                .is_some()
                {}
                Some(())
            };
            strike(session, &first)?;
            assert!(unit(session, &first).is_none(), "one damage kills");
            assert_eq!(unit(session, &assassin)?["stealthed"], false);
            pass(session, "spellbook")?;
            pass(session, "spellbook")?;
            strike(session, &second)?;
            assert!(unit(session, &second).is_some(), "the Stealth is gone");
            Some(())
        },
    );
}

#[test]
fn away_from_the_edge_it_is_disabled() {
    scenario(
        &json!({"rim":minion(&json!({"outerbound":true,"stealth":true}))}),
        &["land"; 6],
        &["rim", "rim", "plain", "rim", "rim", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let edge = summon(session, "rim", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            let inner = summon(session, "rim", "C3", None)?;
            assert_eq!(unit(session, &edge)?["stealthed"], true);
            assert_eq!(unit(session, &inner)?["stealthed"], false);
            Some(())
        },
    );
}

#[test]
fn unsettled_shapes_are_refused() {
    for bad in [
        json!([{"op":"return-to-hand","recipients":"chosen"}]),
        json!([{"op":"choose-unit","relation":"here"},{"op":"return-to-hand","recipients":"chosen"}]),
        json!([{"op":"choose-site","area":"allied"},{"op":"play-top-site","site":"chosen"}]),
        json!([{"op":"choose-site","area":"adjacent-rubble"},{"op":"play-top-site","site":"chosen"},{"op":"draw-card"}]),
        json!([{"op":"choose-site","area":"allied"},{"op":"sacrifice-site","site":"chosen"}]),
        json!([{"op":"if","condition":{"site-chosen":true},"then":1},{"op":"draw-card"}]),
    ] {
        let manifest = common::manifest(
            1,
            &json!({"bad":genesis(&bad)}),
            &["land"; 6],
            &["bad", "plain", "plain", "plain", "plain", "plain"],
        );
        assert!(Session::new(&manifest).is_err(), "{bad}");
    }
}
