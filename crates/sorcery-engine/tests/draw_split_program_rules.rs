//! Drawing several cards from either deck: the split is declared before the first card is seen.
//! Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, event, manifest, minion, play_site, scenario, spell, state};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

fn cards(count: u8) -> Value {
    json!({"study":spell("magic", &json!({"effectProgram":{"effects":[
        {"op":"draw-card","count":count}, {"op":"draw","zone":"atlas","count":1}]}}))})
}

fn hands(session: &Session) -> (usize, usize) {
    let north = &state(session)["players"]["north"]["hand"];
    let size = |zone: &str| north[zone].as_array().unwrap().len();
    (size("atlas"), size("spellbook"))
}

fn kinds(session: &Session) -> Vec<Value> {
    let mut offered: Vec<_> = session
        .legal_actions()
        .unwrap()
        .iter()
        .map(|action| action.descriptor["kind"].clone())
        .collect();
    offered.dedup();
    offered
}

/// Casts it, declares `sites`, and draws the mixed part in the order of `zones`.
fn study(session: &mut Session, sites: u8, spells: u8, zones: &[&str]) -> Option<()> {
    play_site(session, "land", "C4")?;
    let before = hands(session);
    act(session, |d| d["kind"] == "cast-magic")?;
    checkpoint(session);
    let splits: Vec<_> = session
        .legal_actions()
        .unwrap()
        .iter()
        .map(|action| {
            assert_eq!(action.descriptor["kind"], "choose-ability-draw-split");
            (
                action.descriptor["sites"].clone(),
                action.descriptor["spells"].clone(),
            )
        })
        .collect();
    let total = sites + spells;
    assert_eq!(
        splits,
        (0..=total)
            .map(|n| (json!(n), json!(total - n)))
            .collect::<Vec<_>>()
    );
    // The spell itself has left the hand; nothing is drawn yet.
    assert_eq!(hands(session), (before.0, before.1 - 1));
    act(session, |d| d["sites"] == sites)?;
    for zone in zones {
        assert_eq!(kinds(session), ["choose-ability-draw"]);
        checkpoint(session);
        act(session, |d| d["zone"] == *zone)?;
    }
    checkpoint(session);
    assert_eq!(state(session)["phase"], "main");
    // One more site comes from the next step.
    assert_eq!(
        hands(session),
        (
            before.0 + usize::from(sites) + 1,
            before.1 - 1 + usize::from(spells)
        )
    );
    Some(())
}

#[test]
fn the_split_is_declared_first_and_only_a_mixed_rest_asks_again() {
    let deck = ["study", "study", "plain", "plain", "plain", "plain"];
    for (sites, spells, zones) in [
        (2, 0, &[][..]),
        (0, 2, &[]),
        (1, 1, &["atlas"]),
        (1, 1, &["spellbook"]),
        (2, 1, &["atlas", "atlas"]),
        (2, 1, &["atlas", "spellbook"]),
        (2, 1, &["spellbook"]),
    ] {
        scenario(&cards(sites + spells), &["land"; 8], &deck, |session| {
            study(session, sites, spells, zones)
        });
    }
}

#[test]
fn an_empty_deck_can_be_declared_and_loses_the_game() {
    scenario(
        &cards(2),
        &["land"; 6],
        &["study", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            act(session, |d| d["kind"] == "cast-magic")?;
            act(session, |d| d["sites"] == 1)?;
            let (_, events) = act(session, |d| d["zone"] == "spellbook")?;
            assert_eq!(state(session)["phase"], "terminal");
            assert!(
                event(&events, "site-drawn").is_none(),
                "the rest does not happen"
            );
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn one_card_asks_only_for_the_deck_and_the_count_is_checked() {
    let one =
        json!({"study":spell("magic", &json!({"effectProgram":{"effects":[{"op":"draw-card"}]}}))});
    scenario(
        &one,
        &["land"; 6],
        &["study", "plain", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            act(session, |d| d["kind"] == "cast-magic")?;
            assert_eq!(kinds(session), ["choose-ability-draw"]);
            Some(())
        },
    );
    let loads = |step: Value| {
        let cards = json!({"study":minion(&json!({"genesisProgram":{"effects":[step]}}))});
        Game::from_manifest_json(&manifest(
            1,
            &cards,
            &["land"; 6],
            &["study", "plain", "plain"],
        ))
        .is_ok()
    };
    assert!(loads(json!({"op":"draw-card","count":32})));
    for count in [json!(0), json!(33), json!(null), json!("2")] {
        assert!(!loads(json!({"op":"draw-card","count":count})));
    }
    assert!(!loads(json!({"op":"draw-card","n":2})));
}
