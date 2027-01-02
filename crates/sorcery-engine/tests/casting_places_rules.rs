//! Where minions may be cast. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{checkpoint, minion, pass, play_site, scenario, spell, summon};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn homebody(extra: &Value) -> Value {
    let mut card = minion(extra);
    card["summonToAnySite"] = json!(false);
    card
}

fn column(session: &mut Session, c3: &str) -> Option<()> {
    play_site(session, "land", "C4")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C1")?;
    pass(session, "atlas")?;
    play_site(session, c3, "C3")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C2")?;
    pass(session, "atlas").map(|_| ())
}

/// Where the card in hand can be cast now, `C2/underground` for below.
fn places(session: &Session, card: &str) -> Vec<String> {
    let mut found: Vec<_> = session
        .legal_actions()
        .unwrap()
        .iter()
        .map(|action| &action.descriptor)
        .filter(|d| d["kind"] == "summon-minion" && d["cardId"] == card)
        .map(|d| {
            let cell = d["cell"].as_str().unwrap();
            d.get("region")
                .and_then(Value::as_str)
                .map_or_else(|| cell.to_owned(), |region| format!("{cell}/{region}"))
        })
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

#[test]
fn own_rules_about_the_site() {
    let cards = json!({
        "scout":homebody(&json!({"castPlace":"site-without-enemies"})),
        "rats":homebody(&json!({"castPlace":"under-any-site","burrowing":true})),
        "trunks":homebody(&json!({"castPlace":"own-site-with-enemy"}))});
    scenario(
        &cards,
        &LAND,
        &["scout", "rats", "trunks", "scout", "plain", "plain"],
        |session| {
            column(session, "land")?;
            if ["scout", "rats"]
                .iter()
                .any(|card| places(session, card).is_empty())
            {
                return None;
            }
            // The enemy avatar stands on C1.
            assert_eq!(places(session, "scout"), ["C2", "C3", "C4"]);
            assert_eq!(
                places(session, "rats"),
                [
                    "C1/underground",
                    "C2/underground",
                    "C3",
                    "C3/underground",
                    "C4",
                    "C4/underground"
                ]
            );
            assert!(places(session, "trunks").is_empty());
            pass(session, "atlas")?;
            summon(session, "plain", "C3", None)?;
            pass(session, "atlas")?;
            if places(session, "trunks").is_empty() {
                return None;
            }
            assert_eq!(places(session, "trunks"), ["C3"]);
            assert_eq!(places(session, "scout"), ["C2", "C3", "C4"]);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_minion_opens_the_site_it_is_on_for_its_side() {
    let owl = json!({"effects":[{"op":"open-sites","sites":"source"}]});
    let cards = json!({"owl":minion(&json!({"staticProgram":owl})),"wolf":homebody(&json!({}))});
    scenario(
        &cards,
        &LAND,
        &["owl", "wolf", "wolf", "owl", "plain", "wolf"],
        |session| {
            column(session, "land")?;
            summon(session, "owl", "C2", None)?;
            if places(session, "wolf").is_empty() {
                return None;
            }
            assert_eq!(places(session, "wolf"), ["C2", "C3", "C4"]);
            pass(session, "atlas")?;
            if places(session, "wolf").is_empty() {
                return None;
            }
            assert_eq!(places(session, "wolf"), ["C1", "C2"]);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_site_takes_knights_without_threshold_from_anyone() {
    let program = json!({"effects":[{"op":"open-sites","sites":"source","anyone":true,
        "cards":{"subtype":"Knight","orNameWords":["Dame","Sir"]},"noThreshold":true}]});
    let dear = json!({"air":0,"earth":0,"fire":3,"water":0});
    let cards = json!({
        "grounds":{"cardType":"site","elements":["earth"],"staticProgram":program},
        "knight":homebody(&json!({"subtypes":["Knight"],"thresholds":dear})),
        "sir":homebody(&json!({"subtypes":["Mortal"],"nameWords":["Sir"],"thresholds":dear})),
        "page":homebody(&json!({"subtypes":["Mortal"],"thresholds":dear}))});
    scenario(
        &cards,
        &["grounds", "land", "grounds", "land", "grounds", "land"],
        &["knight", "sir", "page", "knight", "sir", "plain"],
        |session| {
            column(session, "grounds")?;
            if ["knight", "sir"]
                .iter()
                .any(|card| places(session, card).is_empty())
            {
                return None;
            }
            assert_eq!(places(session, "knight"), ["C3"]);
            assert_eq!(places(session, "sir"), ["C3"]);
            assert!(places(session, "page").is_empty());
            pass(session, "atlas")?;
            if places(session, "knight").is_empty() {
                return None;
            }
            assert_eq!(places(session, "knight"), ["C3"]);
            common::summon(session, "knight", "C3", None).expect("an offered cast goes through");
            Some(())
        },
    );
}

#[test]
fn an_aura_opens_every_site_it_covers() {
    let program = json!({"effects":[{"op":"open-sites","sites":"source"}]});
    let cards = json!({
        "sphere":spell("aura", &json!({"staticProgram":program})),
        "wolf":homebody(&json!({}))});
    scenario(
        &cards,
        &LAND,
        &["sphere", "wolf", "wolf", "sphere", "wolf", "plain"],
        |session| {
            column(session, "land")?;
            common::act(session, |d| {
                d["kind"] == "cast-aura"
                    && d.to_string().contains("C2")
                    && d.to_string().contains("C1")
            })?;
            if places(session, "wolf").is_empty() {
                return None;
            }
            assert_eq!(places(session, "wolf"), ["C1", "C2", "C3", "C4"]);
            checkpoint(session);
            Some(())
        },
    );
}
