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
    assert!(!refused(with(
        trap(&burst(), &json!({})),
        &json!({"ordinary":true})
    )));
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
    let creature = minion(&json!({"deathriteProgram":burst()}));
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

/// North holds C4 and C3, South C1 and, with `four`, C2; North's `den` is at C4.
fn two_sites(session: &mut Session, near: &str) -> Option<()> {
    play_site(session, "den", "C4")?;
    pass(session, "spellbook")?;
    play_site(session, "land", "C1")?;
    pass(session, "atlas")?;
    play_site(session, near, "C3")?;
    Some(())
}

const DENS: [&str; 6] = ["den", "land", "den", "land", "den", "land"];

#[test]
fn a_thrown_unit_lands_on_the_chosen_site() {
    let program = json!({"effects":[{"op":"choose-unit","relation":"here"},
        {"op":"choose-site","area":"near-source"},
        {"op":"throw","recipients":"chosen","site":"chosen"}]});
    scenario(
        &json!({"den":trap(&program, &json!({}))}),
        &DENS,
        &PLAIN,
        |session| {
            two_sites(session, "land")?;
            let plain = summon(session, "plain", "C4", None)?;
            spring(session)?;
            act(session, |d| d["target"]["instanceId"] == plain)?;
            assert_eq!(offered(session), ["C3", "C4"]);
            checkpoint(session);
            let events = choose(session, "C3")?;
            assert!(event(&events, "unit-thrown").is_some());
            assert_eq!(unit(session, &plain).unwrap()["location"], "C3");
            Some(())
        },
    );
}

#[test]
fn a_trap_shoots_once_in_each_of_several_directions() {
    let program = json!({"effects":[{"op":"choose-direction"},{"op":"projectile","amount":1},
        {"op":"choose-direction","another":true},{"op":"projectile","amount":1}]});
    scenario(
        &json!({"den":trap(&program, &json!({}))}),
        &DENS,
        &PLAIN,
        |session| {
            two_sites(session, "land")?;
            let plain = summon(session, "plain", "C3", None)?;
            spring(session)?;
            let directions = |session: &Session| session.legal_actions().unwrap().len();
            assert_eq!(directions(session), 4);
            act(session, |d| d["shotDirection"] == "south")?;
            assert_eq!(damage(session, &plain), 1);
            assert_eq!(directions(session), 3, "not south again");
            checkpoint(session);
            act(session, |d| d["shotDirection"] == "east")?;
            assert!(springs(session).is_empty());
            Some(())
        },
    );
}

#[test]
fn a_trap_trades_places_with_a_bordering_site_and_everyone_there() {
    let program = json!({"effects":[{"op":"choose-site","area":"bordering-source"},
        {"op":"swap-sites","site":"chosen"}]});
    scenario(
        &json!({"den":trap(&program, &json!({})),"mole":minion(&json!({"burrowing":true}))}),
        &DENS,
        &["plain", "mole", "plain", "mole", "plain", "mole"],
        |session| {
            two_sites(session, "land")?;
            let plain = summon(session, "plain", "C3", None)?;
            let mole = summon(session, "mole", "C4", Some("underground"))?;
            spring(session)?;
            assert_eq!(offered(session), ["C3"]);
            choose(session, "C3")?;
            let now = state(session);
            assert_eq!(now["realm"]["sites"]["C3"]["cardId"], "den");
            assert_eq!(now["realm"]["sites"]["C4"]["cardId"], "land");
            assert_eq!(now["players"]["north"]["avatar"]["location"], "C3");
            assert_eq!(unit(session, &plain).unwrap()["location"], "C4");
            let mole = unit(session, &mole).unwrap();
            assert_eq!(
                (&mole["location"], &mole["region"]),
                (&json!("C3"), &json!("underground"))
            );
            checkpoint(session);
            assert!(springs(session).is_empty());
            Some(())
        },
    );
}

#[test]
fn a_sweep_takes_everyone_to_the_last_site_and_disables_the_minions() {
    let program = json!({"effects":[{"op":"carry-forward","disables":"until-your-next-turn"}]});
    scenario(
        &json!({"den":trap(&program, &json!({})),"mole":minion(&json!({"burrowing":true}))}),
        &DENS,
        &["plain", "mole", "plain", "mole", "plain", "mole"],
        |session| {
            two_sites(session, "land")?;
            let plain = summon(session, "plain", "C4", None)?;
            let mole = summon(session, "mole", "C4", Some("underground"))?;
            spring(session)?;
            let now = state(session);
            assert_eq!(
                now["players"]["north"]["avatar"]["location"], "C3",
                "C2 is void"
            );
            let swept = unit(session, &plain).unwrap();
            assert_eq!(swept["location"], "C3");
            assert!(swept.to_string().contains("disableEffects"));
            assert_eq!(unit(session, &mole).unwrap()["location"], "C4");
            checkpoint(session);
            Some(())
        },
    );
}

fn rest() -> Value {
    json!({"cardType":"site","elements":["earth"],
        "genesisProgram":{"effects":[{"op":"use-trap-again","discount":1}]}})
}

#[test]
fn a_site_lets_a_sprung_trap_beside_it_be_used_again_for_less_whoever_has_it() {
    let cards = json!({"rest":rest(),
        "den":trap(&burst(), &json!({"cost":[{"cost":"mana","amount":2}]}))});
    for refused in [false, true] {
        scenario(
            &cards,
            &["den", "den", "rest", "rest", "land", "land"],
            &PLAIN,
            |session| {
                play_site(session, "land", "C4")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                pass(session, "atlas")?;
                play_site(session, "den", "D4")?;
                let plain = summon(session, "plain", "D4", None)?;
                pass(session, "atlas")?;
                play_site(session, "den", "C2")?;
                let theirs = summon(session, "plain", "C2", None)?;
                spring(session)?;
                pass(session, "atlas")?;
                let mana = state(session)["players"]["north"]["mana"].as_u64().unwrap();
                play_site(session, "rest", "C3")?;
                checkpoint(session);
                // Only the enemy's Trap lies face up, and nothing else may be done meanwhile.
                assert_eq!(springs(session).len(), 1);
                assert_eq!(session.legal_actions().unwrap().len(), 2);
                let before = damage(session, &theirs);
                if refused {
                    act(session, |d| d["kind"] == "choose-ability-may")?;
                } else {
                    let events = spring(session)?;
                    assert_eq!(event(&events, "trap-used-again").unwrap()["seat"], "north");
                }
                checkpoint(session);
                let after = state(session);
                assert!(after["trapReuse"].is_null());
                // The new site gives one mana, and the Trap costs one instead of two.
                let paid = u64::from(!refused);
                assert_eq!(
                    after["players"]["north"]["mana"].as_u64().unwrap(),
                    mana + 1 - paid
                );
                assert_eq!(damage(session, &theirs), before + i64::from(!refused));
                assert_eq!(damage(session, &plain), 0);
                // Its own, never sprung, can still be used as usual.
                assert_eq!(after["phase"], "main");
                Some(())
            },
        );
    }
}

#[test]
fn without_a_sprung_trap_or_the_mana_nothing_is_asked() {
    let costly = trap(&burst(), &json!({"cost":[{"cost":"mana","amount":5}]}));
    scenario(
        &json!({"rest":rest(),"den":costly}),
        &["den", "rest", "land", "den", "rest", "land"],
        &PLAIN,
        |session| {
            play_site(session, "den", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "rest", "C3")?;
            assert!(state(session)["trapReuse"].is_null());
            assert!(act(session, |d| d["kind"] == "end-turn").is_some());
            Some(())
        },
    );
}
