//! A minion that carries another one along inside it. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, manifest, minion, pass, play_site, scenario, spell, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::game::Game;
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn frog() -> Value {
    minion(&json!({"charge":true,"defense":3,"genesisProgram":{
        "selection":{"kind":"unit","unitKind":"minion","relation":"here","excludeSource":true},
        "effects":[{"op":"disable","recipients":"target","duration":"while-source-in-realm",
            "swallows":true}]}}))
}

fn step(session: &mut Session, id: &Value, to: &str) -> Option<()> {
    act(session, |d| {
        let text = d.to_string();
        d["kind"].as_str().unwrap().starts_with("move")
            && d["unitInstanceId"] == *id
            && d["to"]["cell"] == to
            && text.contains(to)
    })
    .map(|_| ())
}

/// North has C4 and B4, and a frog at C4 with someone in it.
fn fed(session: &mut Session) -> Option<(Value, Value)> {
    play_site(session, "land", "C4")?;
    pass(session, "spellbook")?;
    play_site(session, "land", "C1")?;
    pass(session, "atlas")?;
    play_site(session, "land", "B4")?;
    let prey = summon(session, "plain", "C4", None)?;
    let frog = summon(session, "frog", "C4", None)?;
    if session
        .legal_actions()
        .unwrap()
        .iter()
        .any(|action| action.descriptor.to_string().contains("target"))
    {
        act(session, |d| d["target"]["instanceId"] == prey);
    }
    assert_eq!(unit(session, &prey).unwrap()["disabled"], Value::Null);
    Some((frog, prey))
}

#[test]
fn it_goes_wherever_its_carrier_goes() {
    let (bolt, hop) = tools();
    scenario(
        &json!({"frog":frog(),"bolt":bolt,"hop":hop}),
        &LAND,
        &["frog", "plain", "bolt", "frog", "plain", "hop"],
        |session| {
            let (frog, prey) = fed(session)?;
            checkpoint(session);
            step(session, &frog, "B4")?;
            assert_eq!(unit(session, &frog).unwrap()["location"], "B4");
            assert_eq!(unit(session, &prey).unwrap()["location"], "B4");
            assert!(!can_move(session, &prey));
            checkpoint(session);
            Some(())
        },
    );
}

/// Kills a minion; takes one to the caster.
fn tools() -> (Value, Value) {
    let pick = json!({"kind":"unit","unitKind":"minion","relation":"nearby"});
    (
        spell(
            "magic",
            &json!({"effectProgram":{"selection":pick,
                "effects":[{"op":"damage","recipients":"target","amount":9}]}}),
        ),
        spell(
            "magic",
            &json!({"effectProgram":{"effects":[{"op":"draw","zone":"spellbook","count":1}]}}),
        ),
    )
}

fn can_move(session: &Session, id: &Value) -> bool {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .any(|action| action.descriptor["unitInstanceId"] == *id)
}

#[test]
fn it_is_free_when_its_carrier_dies() {
    let (bolt, hop) = tools();
    scenario(
        &json!({"frog":frog(),"bolt":bolt,"hop":hop}),
        &LAND,
        &["frog", "plain", "bolt", "frog", "plain", "hop"],
        |session| {
            let (frog, prey) = fed(session)?;
            act(session, |d| {
                d["cardId"] == "bolt" && d["target"]["instanceId"] == frog
            })?;
            assert!(unit(session, &frog).is_none());
            pass(session, "spellbook")?;
            act(session, |d| d["kind"] == "play-site")?;
            pass(session, "spellbook")?;
            assert!(can_move(session, &prey));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_teleport_frees_it() {
    let caller = minion(&json!({"genesisProgram":{
        "selection":{"kind":"unit","unitKind":"minion","controller":"allied",
            "relation":"anywhere","excludeSource":true},
        "effects":[{"op":"teleport","recipients":"target","destination":"source"}]}}));
    scenario(
        &json!({"frog":frog(),"caller":caller}),
        &LAND,
        &["frog", "plain", "caller", "frog", "plain", "caller"],
        |session| {
            let (frog, prey) = fed(session)?;
            summon(session, "caller", "B4", None)?;
            act(session, |d| d["target"]["instanceId"] == prey)?;
            assert_eq!(unit(session, &prey).unwrap()["location"], "B4");
            assert_eq!(unit(session, &frog).unwrap()["location"], "C4");
            pass(session, "spellbook")?;
            act(session, |d| d["kind"] == "play-site")?;
            pass(session, "spellbook")?;
            assert!(can_move(session, &prey));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn only_a_lasting_hold_on_one_target_can_swallow() {
    let mut wrong = frog();
    wrong["genesisProgram"]["effects"][0]["duration"] = json!("until-your-next-turn");
    for (card, loads) in [(frog(), true), (wrong, false)] {
        let cards = json!({"frog":card});
        let game = Game::from_manifest_json(&manifest(1, &cards, &LAND, &["frog", "plain"]));
        assert_eq!(game.is_ok(), loads, "{:?}", game.err());
    }
}
