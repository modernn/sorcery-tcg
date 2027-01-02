//! A site that keeps disabled minions as they are, and a site that sets off the Genesis of others
//! again. Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, manifest, minion, pass, play_site, scenario, spell, state, summon, unit, with,
};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

fn at_target(effect: &Value) -> Value {
    spell(
        "magic",
        &json!({"effectProgram":{"effects":[effect],
            "selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"}}}),
    )
}

fn cold() -> Value {
    json!({
        "ice":{"cardType":"site","elements":["water"],"disabledHereUntilLeaving":true},
        "chill":at_target(&json!({"op":"disable","recipients":"target",
            "duration":"until-your-next-turn"})),
        "haul":minion(&json!({"genesisProgram":{
            "selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
            "effects":[{"op":"teleport","recipients":"target","destination":"source"}]}})),
    })
}

fn acts(session: &Session, id: &Value) -> bool {
    session.legal_actions().unwrap().iter().any(|action| {
        action.descriptor["kind"] == "move-and-attack" && action.descriptor["unitInstanceId"] == *id
    })
}

fn cast(session: &mut Session, card: &str, target: &Value) -> Option<()> {
    act(session, |d| {
        d["kind"] == "cast-magic"
            && d["cardId"] == card
            && d.to_string().contains(target.as_str().unwrap())
    })
    .map(|_| ())
}

/// North has chilled South's minion on `site`, and it is South's turn after the chill ran out.
fn chilled(session: &mut Session, site: &str) -> Option<Value> {
    play_site(session, "land", "C4")?;
    pass(session, "atlas")?;
    play_site(session, site, "C1")?;
    let foe = summon(session, "plain", "C1", None)?;
    pass(session, "atlas")?;
    cast(session, "chill", &foe)?;
    pass(session, "spellbook")?;
    assert!(!acts(session, &foe));
    pass(session, "atlas")?;
    checkpoint(session);
    Some(foe)
}

const SPELLS: [&str; 6] = ["chill", "haul", "plain", "chill", "haul", "plain"];

#[test]
fn a_disabled_minion_stays_disabled_on_the_site_and_is_free_once_it_leaves() {
    let atlas = ["ice", "land", "ice", "land", "ice", "land"];
    scenario(&cold(), &atlas, &SPELLS, |session| {
        // Anywhere else the chill is over by now.
        let foe = chilled(session, "land")?;
        pass(session, "atlas")?;
        assert!(acts(session, &foe));
        Some(())
    });
    scenario(&cold(), &atlas, &SPELLS, |session| {
        let foe = chilled(session, "ice")?;
        assert_eq!(
            unit(session, &foe)?["disableEffects"][0]["overstayed"],
            true
        );
        pass(session, "atlas")?;
        assert!(!acts(session, &foe));
        pass(session, "atlas")?;
        act(session, |d| {
            d["kind"] == "summon-minion" && d["cardId"] == "haul" && d["cell"] == "C4"
        })?;
        act(session, |d| d.to_string().contains(foe.as_str().unwrap()))?;
        assert!(unit(session, &foe)?.get("disableEffects").is_none());
        pass(session, "atlas")?;
        assert!(acts(session, &foe));
        Some(())
    });
}

#[test]
fn what_an_aura_disabled_there_outlasts_the_aura() {
    let mut cards = json!({"ice":cold()["ice"]});
    cards["frost"] = spell(
        "aura",
        &json!({"disableMinionsAndArtifactsAtopAffectedSites":true}),
    );
    cards["dispel"] = spell(
        "magic",
        &json!({"destroyArtifactsAndAurasAtLocationWithinTwoSteps":true}),
    );
    let atlas = ["ice", "land", "ice", "land", "ice", "land"];
    let spells = ["frost", "dispel", "plain", "frost", "dispel", "plain"];
    for (site, kept) in [("land", false), ("ice", true)] {
        scenario(&cards, &atlas, &spells, |session| {
            play_site(session, site, "C4")?;
            let mine = summon(session, "plain", "C4", None)?;
            act(session, |d| {
                d["kind"] == "cast-aura" && d.to_string().contains("\"C4\"")
            })?;
            act(session, |d| {
                d["kind"] == "cast-magic" && d.to_string().contains("\"C4\"")
            })?;
            checkpoint(session);
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            assert_eq!(acts(session, &mine), !kept);
            Some(())
        });
    }
}

fn program() -> Value {
    json!({"selection":{"kind":"site","relation":"nearby"},
        "effects":[{"op":"damage","amount":1,
            "recipients":{"query":{"area":"location","kind":"minion"}}}]})
}

fn sands() -> Value {
    json!({
        "land":{"cardType":"site","elements":["earth"],"subtypes":[]},
        "dune":{"cardType":"site","elements":["fire"],"subtypes":["Desert"],
            "genesisProgram":program()},
        "shift":{"cardType":"site","elements":["fire"],"subtypes":["Desert"],
            "genesisProgram":{"effects":[{"op":"reactivate-genesis","subtype":"Desert"}]}},
    })
}

/// Answers every open question for the burn on `cell` and counts them.
fn burns(session: &mut Session, cell: &str) -> usize {
    let mut count = 0;
    while state(session)["phase"] != "main" {
        let legal = session.legal_actions().unwrap();
        let before = legal[0].descriptor.clone();
        if before["kind"] == "order-triggers" {
            act(session, |d| *d == before).unwrap();
            continue;
        }
        act(session, |d| d.to_string().contains(&format!("\"{cell}\"")))
            .unwrap_or_else(|| panic!("{before}"));
        count += 1;
    }
    count
}

#[test]
fn nearby_deserts_of_the_same_player_burn_again() {
    scenario(
        &sands(),
        &["land", "dune", "dune", "shift", "shift", "land"],
        &["plain"; 6],
        |session| {
            play_site(session, "dune", "C4")?;
            burns(session, "C4");
            pass(session, "atlas")?;
            // The enemy's own Desert is out of it, near or not.
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "dune", "D4")?;
            burns(session, "D4");
            pass(session, "atlas")?;
            play_site(session, "dune", "C2")?;
            burns(session, "C2");
            pass(session, "atlas")?;
            let mine = summon(session, "plain", "C4", None)?;
            play_site(session, "shift", "C3")?;
            checkpoint(session);
            assert_eq!(burns(session, "C4"), 2);
            assert_eq!(unit(session, &mine)?["damage"], 2);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_realm_with_unknown_or_old_style_deserts_is_refused() {
    let loads = |extra: Value| {
        Game::from_manifest_json(&manifest(
            1,
            &with(sands(), &extra),
            &["land", "dune", "shift", "land", "dune", "shift"],
            &["plain"; 6],
        ))
        .is_ok()
    };
    assert!(loads(json!({})));
    assert!(!loads(
        json!({"land":{"cardType":"site","elements":["earth"]}})
    ));
    assert!(!loads(
        json!({"dune":{"cardType":"site","elements":["fire"],
        "subtypes":["Desert"],"genesisGainMana":1}})
    ));
    let mut paired = program();
    paired["effects"] = json!([{"op":"reactivate-genesis","subtype":"Desert"},
        {"op":"reactivate-genesis","subtype":"Desert"}]);
    assert!(!loads(
        json!({"shift":{"cardType":"site","elements":["fire"],
        "subtypes":["Desert"],"genesisProgram":paired}})
    ));
}
