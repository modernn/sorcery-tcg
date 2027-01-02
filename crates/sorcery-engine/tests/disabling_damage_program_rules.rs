//! Damage that disables in the same event, shots with a range, effects around an impact, grids
//! over whole sites, and a printed Ranged reach. Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const NAP: &str = "until-your-next-turn";

fn magic(effects: &Value) -> Value {
    spell("magic", &json!({"effectProgram":{"effects":effects}}))
}

fn cast(session: &mut Session, card: &str) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card
    })
    .map(|(_, events)| events)
}

fn aim(session: &mut Session, way: &str) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "choose-ability-direction" && d["shotDirection"] == way
    })
    .map(|(_, events)| events)
}

fn asleep(session: &Session, id: &Value) -> bool {
    unit(session, id).is_some_and(|unit| unit["disableEffects"].is_array())
}

fn life(session: &Session, seat: &str) -> Value {
    state(session)["players"][seat]["avatar"]["life"].clone()
}

#[test]
fn one_location_is_hurt_and_disabled_at_once() {
    let hail = minion(&json!({"genesisProgram":{
        "selection":{"kind":"location","relation":"adjacent"},
        "effects":[{"op":"damage","amount":1,"disables":NAP,
            "recipients":{"query":{"area":"location","kind":"minion"}}}]}}));
    let lasting = minion(&json!({"defense":1,"deathriteProgram":{"effects":[
        {"op":"draw","zone":"spellbook","count":1}]}}));
    scenario(
        &json!({"hail":hail, "guarded":minion(&json!({"ward":true})), "lasting":lasting}),
        &["land"; 6],
        &[
            "guarded", "lasting", "hail", "plain", "guarded", "lasting", "hail", "plain",
        ],
        |session| {
            play_site(session, "land", "C4")?;
            let guarded = summon(session, "guarded", "C4", None)?;
            let lasting = summon(session, "lasting", "C4", None)?;
            pass(session, "spellbook")?;
            play_site(session, "land", "C1")?;
            let before = state(session)["players"]["north"]["hand"]["spellbook"].clone();
            let (played, _) = act(session, |d| {
                d["kind"] == "summon-minion" && d["cardId"] == "hail" && d["cell"] == "C4"
            })?;
            let hail = played["cardInstanceId"].clone();
            common::choose(session, "C4")?;
            // The Ward took the damage, and the minion sleeps all the same.
            let target = unit(session, &guarded)?;
            assert_eq!(
                (&target["damage"], &target["warded"]),
                (&json!(0), &json!(false))
            );
            assert!(asleep(session, &guarded));
            // Dead and disabled in one event: no Deathrite is left to trigger.
            assert!(unit(session, &lasting).is_none());
            assert_eq!(
                state(session)["players"]["north"]["hand"]["spellbook"],
                before
            );
            // The source stands there too.
            assert!(asleep(session, &hail));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn an_impact_disables_around_it_even_when_it_kills() {
    let bolt = magic(&json!([
        {"op":"choose-direction"},
        {"op":"projectile","amount":3},
        {"op":"disable","duration":NAP,"recipients":{"query":{"area":"impact","relation":"adjacent"}}}]));
    scenario(
        &json!({"bolt":bolt}),
        &["land"; 6],
        &[
            "bolt", "plain", "plain", "plain", "bolt", "plain", "plain", "plain",
        ],
        |session| {
            play_site(session, "land", "C4")?;
            let here = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let hit = summon(session, "plain", "C4", None)?;
            let far = summon(session, "plain", "C1", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            let next = summon(session, "plain", "C3", None)?;
            cast(session, "bolt")?;
            aim(session, "south")?;
            // The enemy beside the caster is hit before the shot leaves the square.
            assert!(unit(session, &hit).is_none());
            assert!(asleep(session, &here) && asleep(session, &next));
            assert!(!asleep(session, &far));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn shots_end_at_their_range_and_are_aimed_one_by_one() {
    let shards = magic(&json!([
        {"op":"choose-direction"}, {"op":"projectile","amount":1,"range":1},
        {"op":"choose-direction"}, {"op":"projectile","amount":1,"range":2}]));
    scenario(
        &json!({"shards":shards}),
        &["land"; 6],
        &[
            "shards", "plain", "plain", "plain", "shards", "plain", "plain", "plain",
        ],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C2")?;
            let target = summon(session, "plain", "C2", None)?;
            pass(session, "spellbook")?;
            cast(session, "shards")?;
            aim(session, "south")?;
            assert_eq!(unit(session, &target)?["damage"], 0, "two steps away");
            aim(session, "south")?;
            assert_eq!(unit(session, &target)?["damage"], 1);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_grid_over_sites_reaches_below_and_spares_its_caster() {
    let flow = magic(&json!([
        {"op":"choose-direction"},
        {"op":"damage-grid","anchor":"shot-origin","atSites":true,"excludeCaster":true,"squares":[
            {"forward":0,"side":0,"amount":5},{"forward":1,"side":0,"amount":4},
            {"forward":2,"side":0,"amount":2}]}]));
    scenario(
        &json!({"flow":flow,"mole":minion(&json!({"burrowing":true,"defense":9}))}),
        &["land"; 6],
        &[
            "flow", "mole", "mole", "plain", "flow", "mole", "mole", "plain",
        ],
        |session| {
            play_site(session, "land", "C4")?;
            let below = summon(session, "mole", "C4", Some("underground"))?;
            pass(session, "spellbook")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            let next = summon(session, "mole", "C3", Some("underground"))?;
            let before = life(session, "north");
            cast(session, "flow")?;
            aim(session, "south")?;
            assert_eq!(unit(session, &below)?["damage"], 5);
            assert_eq!(unit(session, &next)?["damage"], 4);
            assert_eq!(life(session, "north"), before);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_printed_reach_lets_a_ranged_minion_shoot_further() {
    scenario(
        &json!({"archer":minion(&json!({"ranged":true,"rangedSteps":3,"charge":true}))}),
        &["land"; 6],
        &["archer", "plain", "archer", "plain", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C2")?;
            pass(session, "spellbook")?;
            let archer = summon(session, "archer", "C4", None)?;
            act(session, |d| {
                d["kind"] == "shoot-projectile"
                    && d["shooterInstanceId"] == archer
                    && d["path"].as_array().unwrap().len() == 4
            })?;
            assert_eq!(life(session, "south"), 19);
            Some(())
        },
    );
}

#[test]
fn unsettled_shapes_are_refused() {
    let hurt = |extra: Value| {
        common::with(
            json!({"op":"damage","amount":1,"recipients":{"query":{"area":{"realm":{}},"kind":"minion"}}}),
            &extra,
        )
    };
    for (bad, place) in [
        (
            json!([hurt(json!({"disables":"this-turn"}))]),
            "genesisProgram",
        ),
        (json!([hurt(json!({"disables":NAP}))]), "deathriteProgram"),
        (
            json!([{"op":"disable","duration":NAP,"recipients":{"query":{"area":"impact"}}}]),
            "genesisProgram",
        ),
        (
            json!([{"op":"choose-direction"},{"op":"projectile","amount":1,"range":0}]),
            "genesisProgram",
        ),
    ] {
        let manifest = common::manifest(
            1,
            &json!({"bad":minion(&json!({place:{"effects":bad}}))}),
            &["land"; 6],
            &["bad", "plain", "plain", "plain", "plain", "plain"],
        );
        assert!(Session::new(&manifest).is_err(), "{bad}");
    }
}
