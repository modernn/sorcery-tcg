//! Small faults of printed site abilities: what flies along with a site, a protected site and
//! Ward, healing beside the void, and range that adds up. Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, event, minion, pass, play_site, scenario, spell, state, summon};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

/// Casts `card` with a choice that names `text`.
fn cast_at(session: &mut Session, card: &str, text: &str) -> Option<()> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card && d.to_string().contains(text)
    })
    .map(|_| ())
}

#[test]
fn an_aura_on_one_square_flies_along_with_its_site() {
    let cards = json!({
        "cloud":{"cardType":"site","elements":["air"],"flyToNearbyVoidOncePerTurnAtAirThreshold":3},
        "breeze":minion(&json!({"provides":"air","defense":9})),
        "wander":spell("aura", &json!({
            "atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent":3})),
    });
    let spells = ["wander", "breeze", "breeze", "plain"];
    let atlas = ["cloud", "cloud", "cloud", "land", "land", "land"];
    scenario(&cards, &atlas, &spells, |session| {
        play_site(session, "cloud", "C4")?;
        summon(session, "breeze", "C4", None)?;
        summon(session, "breeze", "C4", None)?;
        act(session, |d| {
            d["kind"] == "cast-aura" && d["cells"] == json!(["C4"])
        })?;
        let (_, events) = act(session, |d| {
            d["kind"].as_str().is_some_and(|kind| kind.contains("fl"))
                && d.to_string().contains("\"C3\"")
        })?;
        let flown = event(&events, "site-flown").expect("the site flies");
        let aura = &state(session)["realm"]["auras"][0];
        assert_eq!(aura["cells"], json!(["C3"]));
        assert_eq!(
            flown["carriedAuraInstanceIds"],
            json!([aura["instanceId"]]),
            "{aura}"
        );
        checkpoint(session);
        // It burns what flew along, and has nowhere to go from the only site.
        let (_, events) = act(session, |d| d["kind"] == "end-turn")?;
        assert!(event(&events, "aura-end-turn-damage-allocated").is_some());
        Some(())
    });
}

#[test]
fn a_site_that_cannot_be_modified_gets_no_ward() {
    for protected in [false, true] {
        let mut rock = json!({"cardType":"site","elements":["earth"]});
        if protected {
            rock["cannotBeMovedDestroyedOrModified"] = json!(true);
        }
        let cards =
            json!({"rock":rock, "bless":spell("magic", &json!({"wardNearbyMinionOrSite":true}))});
        let atlas = ["rock", "rock", "rock", "land", "land", "land"];
        scenario(&cards, &atlas, &["bless", "plain", "plain"], |session| {
            play_site(session, "rock", "C4")?;
            cast_at(session, "bless", "ite")?;
            let warded = state(session).to_string().contains("\"warded\":true");
            assert_eq!(warded, !protected);
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn an_avatar_in_the_void_is_at_no_site_to_be_healed_at() {
    let cards = json!({
        "holy":{"cardType":"site","elements":["earth"],"genesisHealNearbyAvatars":3},
        "hurt":spell("magic", &json!({"effectProgram":{"effects":[
            {"op":"lose-life","who":"controller","amount":5}]}})),
        "bounce":spell("magic", &json!({"returnTargetSiteToOwnerHand":true})),
    });
    let atlas = ["holy", "land", "holy", "land", "land", "holy"];
    for void in [false, true] {
        scenario(&cards, &atlas, &["hurt", "bounce", "plain"], |session| {
            let life =
                |session: &Session| state(session)["players"]["south"]["avatar"]["life"].clone();
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            act(session, |d| {
                d["kind"] == "cast-magic" && d["cardId"] == "hurt"
            })?;
            assert_eq!(life(session), 15);
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            pass(session, "atlas")?;
            pass(session, "atlas")?;
            if void {
                cast_at(session, "bounce", "\"C1\"")?;
            }
            play_site(session, "holy", "C2")?;
            assert_eq!(life(session), if void { 15 } else { 18 });
            Some(())
        });
    }
}

#[test]
fn each_range_site_under_a_large_shooter_adds_a_step() {
    let cards = json!({
        "hill":{"cardType":"site","elements":["earth"],"rangedUnitsHereRangeBonus":1},
        "giant":minion(&json!({"ranged":true,"charge":true,"occupiesSquareArea":2})),
    });
    let atlas = [
        "hill", "hill", "hill", "hill", "hill", "hill", "land", "land",
    ];
    scenario(&cards, &atlas, &["giant", "plain", "plain"], |session| {
        play_site(session, "land", "C4")?;
        for cell in ["C3", "B3", "B4"] {
            pass(session, "atlas")?;
            match cell {
                "C3" => {
                    act(session, |d| d["kind"] == "play-site" && d["cell"] == "C1").map(|_| ())?
                }
                "B3" => {
                    act(session, |d| d["kind"] == "play-site" && d["cell"] == "C2").map(|_| ())?
                }
                _ => {}
            }
            pass(session, "atlas")?;
            play_site(session, "hill", cell)?;
        }
        act(session, |d| {
            d["kind"] == "summon-minion" && d["cardId"] == "giant"
        })?;
        let longest = session
            .legal_actions()
            .unwrap()
            .iter()
            .map(|action| &action.descriptor)
            .filter(|d| d["kind"] == "shoot-projectile")
            .map(|d| d["path"].as_array().unwrap().len())
            .max()?;
        assert!(longest >= 3, "three hills reach past two steps: {longest}");
        Some(())
    });
}
