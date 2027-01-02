//! Sites that lie face down until their controller springs them. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, choose, event, manifest, minion, offered, pass, play_site, scenario,
    state, summon, unit, with,
};
use serde_json::{Value, json};
use sorcery_engine::contract::Seat;
use sorcery_engine::session::Session;

const PLAIN: [&str; 6] = ["plain"; 6];

fn trap(program: &Value, extra: &Value) -> Value {
    json!({"cardType":"site","elements":["earth"],"trap":true,"activatedProgram":with(
        json!({"limit":"once-per-game","program":program}), extra)})
}

fn burst() -> Value {
    json!({"effects":[{"op":"damage","amount":1,
        "recipients":{"query":{"area":"source","kind":"minion","relation":"adjacent-sites"}}}]})
}

fn spring(session: &mut Session) -> Option<Events> {
    act(session, |d| d["kind"] == "activate-program").map(|(_, events)| events)
}

fn springs(session: &Session) -> Vec<Value> {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .filter(|action| action.descriptor["kind"] == "activate-program")
        .map(|action| action.descriptor.clone())
        .collect()
}

fn damage(session: &Session, id: &Value) -> i64 {
    unit(session, id).unwrap()["damage"].as_i64().unwrap_or(0)
}

#[test]
fn a_trap_is_hidden_and_springs_once_through_both_levels() {
    scenario(
        &json!({"den":trap(&burst(), &json!({})),
            "mole":minion(&json!({"burrowing":true}))}),
        &["den", "land", "den", "land", "den", "land"],
        &["plain", "mole", "plain", "mole", "plain", "mole"],
        |session| {
            play_site(session, "den", "C4")?;
            let plain = summon(session, "plain", "C4", None)?;
            let mole = summon(session, "mole", "C4", Some("underground"))?;
            let site = |session: &Session, seat: Seat| {
                let view = session.public_view(seat).unwrap()["realm"]["sites"]["C4"].clone();
                (view["cardId"].clone(), view["faceDown"].clone())
            };
            assert_eq!(site(session, Seat::South), (json!("trap"), json!(true)));
            assert_eq!(site(session, Seat::North), (json!("den"), json!(true)));
            checkpoint(session);
            let events = spring(session)?;
            assert!(event(&events, "trap-sprung").is_some());
            assert_eq!((damage(session, &plain), damage(session, &mole)), (1, 1));
            let avatar = state(session)["players"]["north"]["avatar"]["life"].clone();
            assert_eq!(avatar, 20, "minions only");
            assert_eq!(site(session, Seat::South), (json!("den"), Value::Null));
            assert!(springs(session).is_empty());
            checkpoint(session);
            pass(session, "spellbook")?;
            act(session, |d| d["kind"] == "play-site")?;
            pass(session, "spellbook")?;
            assert!(springs(session).is_empty(), "never again");
            Some(())
        },
    );
}

#[test]
fn a_trap_chooses_one_adjacent_site_and_holds_its_minions() {
    let hold = json!({"query":{"area":"chosen-site","kind":"minion"}});
    let snow = json!({"effects":[{"op":"choose-site","area":"adjacent-to-source"},
        {"op":"tap","recipients":hold},{"op":"skip-next-untap","recipients":hold}]});
    scenario(
        &json!({"den":trap(&snow, &json!({"cost":[{"cost":"mana","amount":1}]}))}),
        &["den", "land", "den", "land", "den", "land"],
        &PLAIN,
        |session| {
            play_site(session, "den", "C4")?;
            let plain = summon(session, "plain", "C4", None)?;
            spring(session)?;
            assert_eq!(
                offered(session),
                ["C4"],
                "squares without a site are no site"
            );
            choose(session, "C4")?;
            assert_eq!(unit(session, &plain).unwrap()["tapped"], true);
            assert_eq!(state(session)["players"]["north"]["mana"], 0);
            pass(session, "spellbook")?;
            act(session, |d| d["kind"] == "play-site")?;
            pass(session, "spellbook")?;
            assert_eq!(unit(session, &plain).unwrap()["tapped"], true);
            Some(())
        },
    );
}

#[test]
fn a_trap_chooses_any_unit_at_its_own_site() {
    let spike = json!({"effects":[{"op":"choose-unit","relation":"source-site"},
        {"op":"damage","recipients":"chosen","amount":2}]});
    scenario(
        &json!({"den":trap(&spike, &json!({})),"mole":minion(&json!({"burrowing":true}))}),
        &["den", "land", "den", "land", "den", "land"],
        &["plain", "mole", "plain", "mole", "plain", "mole"],
        |session| {
            play_site(session, "den", "C4")?;
            let mole = summon(session, "mole", "C4", Some("underground"))?;
            spring(session)?;
            assert_eq!(
                session.legal_actions().unwrap().len(),
                2,
                "the Avatar and the mole"
            );
            act(session, |d| d["target"]["instanceId"] == mole)?;
            assert_eq!(damage(session, &mole), 2);
            Some(())
        },
    );
}

#[test]
fn a_trap_targets_a_bordering_location_on_one_level() {
    let blast = json!({"selection":{"kind":"location","relation":"bordering-sites"},
        "effects":[{"op":"damage","amount":2,"recipients":{"query":{"area":"location"}}}]});
    scenario(
        &json!({"den":trap(&blast, &json!({})),"mole":minion(&json!({"burrowing":true}))}),
        &["den", "land", "den", "land", "den", "land"],
        &["plain", "mole", "plain", "mole", "plain", "mole"],
        |session| {
            play_site(session, "den", "C4")?;
            assert!(springs(session).is_empty(), "no bordering site yet");
            pass(session, "spellbook")?;
            act(session, |d| d["kind"] == "play-site")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            let plain = summon(session, "plain", "C3", None)?;
            let mole = summon(session, "mole", "C3", Some("underground"))?;
            assert_eq!(springs(session).len(), 2);
            act(session, |d| {
                d["kind"] == "activate-program" && d["targetLocation"]["region"] == "underground"
            })?;
            assert_eq!((damage(session, &plain), damage(session, &mole)), (0, 2));
            Some(())
        },
    );
}

#[test]
fn a_trap_destroys_a_target_that_is_disabled_or_immobile() {
    let dome = json!({"selection":{"kind":"unit","unitKind":"minion","relation":"adjacent-sites",
        "disabled":true,"orImmobile":true},"effects":[{"op":"destroy","recipients":"target"}]});
    scenario(
        &json!({"den":trap(&dome, &json!({})),"rock":minion(&json!({"immobile":true}))}),
        &["den", "land", "den", "land", "den", "land"],
        &["plain", "rock", "plain", "rock", "plain", "rock"],
        |session| {
            play_site(session, "den", "C4")?;
            summon(session, "plain", "C4", None)?;
            assert!(springs(session).is_empty());
            let rock = summon(session, "rock", "C4", None)?;
            assert_eq!(springs(session).len(), 1);
            spring(session)?;
            assert!(unit(session, &rock).is_none());
            Some(())
        },
    );
}

#[test]
fn a_trap_shows_nothing_else_and_only_sites_reach_every_level() {
    let refused = |card: Value| {
        let cards = json!({"den":card});
        Session::new(&manifest(
            1,
            &cards,
            &["den", "land", "den", "land", "den", "land"],
            &PLAIN,
        ))
        .is_err()
    };
    assert!(!refused(trap(&burst(), &json!({}))));
    assert!(refused(with(
        trap(&burst(), &json!({})),
        &json!({"isTower":true})
    )));
    assert!(refused(with(
        trap(&burst(), &json!({})),
        &json!({"elements":["earth","fire"]})
    )));
    assert!(refused(trap(&burst(), &json!({"limit":"once-per-turn"}))));
    assert!(refused(trap(
        &json!({"effects":[{"op":"draw","zone":"spellbook","count":1}]}),
        &json!({})
    )));
    let mut plain = trap(&burst(), &json!({}));
    plain.as_object_mut().unwrap().remove("trap");
    assert!(refused(plain), "once per game goes with a Trap");
    let creature = minion(&json!({"genesisProgram":burst()}));
    let cards = json!({"creature":creature});
    assert!(
        Session::new(&manifest(
            1,
            &cards,
            &["land"; 6],
            &[
                "creature", "plain", "creature", "plain", "creature", "plain"
            ]
        ))
        .is_err()
    );
}
