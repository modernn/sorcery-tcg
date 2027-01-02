//! One unit that is pushed along joined sites, slides, or strikes the site it is at. Every definition
//! is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, minion, pass, play_site, scenario, spell, state, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn life(session: &Session, seat: &str) -> i64 {
    state(session)["players"][seat]["avatar"]["life"]
        .as_i64()
        .unwrap()
}

/// North holds C4 and B4 after this, South C1.
fn beside(session: &mut Session, first: &str, second: &str) -> Option<()> {
    play_site(session, first, "C4")?;
    pass(session, "spellbook")?;
    play_site(session, "land", "C1")?;
    pass(session, "atlas")?;
    play_site(session, second, "B4")?;
    Some(())
}

fn pick(session: &mut Session, id: &Value) -> Option<()> {
    act(session, |d| {
        d["kind"] == "choose-ability" && d["target"]["instanceId"] == *id
    })
    .map(|_| ())
}

fn place(session: &Session, id: &Value) -> (Value, Value) {
    let unit = unit(session, id).unwrap();
    (unit["location"].clone(), unit["region"].clone())
}

#[test]
fn an_ally_strikes_its_site_and_spares_only_itself() {
    let slam = spell(
        "magic",
        &json!({"effectProgram":{"effects":[
            {"op":"choose-unit","relation":"anywhere","alliedOnly":true},
            {"op":"strike-own-site","striker":"chosen"},
            {"op":"damage","recipients":{"query":{"area":"others-near-chosen"}},"amount":2}]}}),
    );
    for (at, lost_north, lost_south) in [("C4", 3 + 2, 0), ("C1", 0, 3 + 2)] {
        scenario(
            &json!({"slam":slam,"big":minion(&json!({"attack":3})),
                "mole":minion(&json!({"burrowing":true}))}),
            &LAND,
            &["slam", "big", "mole", "slam", "big", "plain"],
            |session| {
                beside(session, "land", "land")?;
                let big = summon(session, "big", at, None)?;
                let mole = summon(session, "mole", "B4", Some("underground"))?;
                act(session, |d| d["cardId"] == "slam")?;
                checkpoint(session);
                pick(session, &big)?;
                assert_eq!(
                    (20 - life(session, "north"), 20 - life(session, "south")),
                    (lost_north, lost_south)
                );
                let hurt = |id| unit(session, id).unwrap()["damage"].as_i64().unwrap_or(0);
                assert_eq!(hurt(&big), 0);
                assert_eq!(hurt(&mole), if at == "C4" { 2 } else { 0 });
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_slide_goes_on_until_its_layer_ends() {
    let slide = spell(
        "magic",
        &json!({"effectProgram":{"effects":[
            {"op":"choose-unit","relation":"anywhere","alliedOnly":true,"orDisabledEnemy":true},
            {"op":"choose-direction"},
            {"op":"slide","recipients":"chosen"},
            {"op":"draw","zone":"spellbook","count":1}]}}),
    );
    for (way, end) in [("west", "B4"), ("east", "C4"), ("north", "C4")] {
        for layer in [None, Some("underground")] {
            scenario(
                &json!({"slide":slide,"mole":minion(&json!({"burrowing":true}))}),
                &LAND,
                &["slide", "mole", "slide", "mole", "slide", "plain"],
                |session| {
                    beside(session, "land", "land")?;
                    let mole = summon(session, "mole", "C4", layer)?;
                    act(session, |d| d["cardId"] == "slide")?;
                    pick(session, &mole)?;
                    checkpoint(session);
                    let (_, events) = act(session, |d| d["shotDirection"] == way)?;
                    assert_eq!(
                        place(session, &mole),
                        (json!(end), json!(layer.unwrap_or("surface")))
                    );
                    assert!(events.iter().any(|(kind, _)| kind.contains("drawn")));
                    checkpoint(session);
                    Some(())
                },
            );
        }
    }
}

#[test]
fn joined_rivers_push_a_minion_at_any_of_them() {
    let rapids = json!({"cardType":"site","elements":["water"],"isRiver":true,"activatedProgram":{
        "limit":"once-per-turn","program":{"effects":[
            {"op":"choose-unit","relation":"source-rivers","kind":"minion","optional":true},
            {"op":"push","recipients":"chosen"}]}}});
    let river = json!({"cardType":"site","elements":["earth"],"isRiver":true});
    for joined in [true, false] {
        scenario(
            &json!({"rapids":rapids,"river":river,"mole":minion(&json!({"burrowing":true}))}),
            &["rapids", "river", "land", "rapids", "river", "land"],
            &["mole", "plain", "mole", "plain", "mole", "plain"],
            |session| {
                beside(session, "rapids", if joined { "river" } else { "land" })?;
                let near = summon(session, "plain", "B4", None)?;
                let mole = summon(session, "mole", "B4", Some("underground"))?;
                let far = summon(session, "mole", "C1", None)?;
                let used = act(session, |d| d["kind"] == "activate-program");
                if !joined {
                    // Nothing stands at the only River.
                    if used.is_some() {
                        assert!(pick(session, &near).is_none());
                    }
                    return Some(());
                }
                used?;
                checkpoint(session);
                assert!(pick(session, &far).is_none());
                let under = session
                    .legal_actions()
                    .unwrap()
                    .iter()
                    .any(|action| action.descriptor["target"]["instanceId"] == mole);
                assert!(under, "every level of the River");
                pick(session, &near)?;
                assert_eq!(place(session, &near), (json!("C4"), json!("surface")));
                checkpoint(session);
                assert!(act(session, |d| d["kind"] == "activate-program").is_none());
                Some(())
            },
        );
    }
}

#[test]
fn an_area_is_put_in_order_and_its_surface_buried() {
    let quake = spell(
        "magic",
        &json!({"effectProgram":{"effects":[{"op":"rearrange-area"},{"op":"burrow-area"}]}}),
    );
    for swap in [true, false] {
        scenario(
            &json!({"quake":quake,"rock":{"cardType":"site","elements":["fire"]},
                "mole":minion(&json!({"burrowing":true}))}),
            &["land", "rock", "land", "rock", "land", "rock"],
            &["quake", "mole", "plain", "quake", "mole", "plain"],
            |session| {
                beside(session, "land", "rock")?;
                let mole = summon(session, "mole", "C4", None)?;
                let weak = summon(session, "plain", "B4", None)?;
                act(session, |d| d["cardId"] == "quake")?;
                // B3, B4, C3, C4: two squares hold no site.
                act(session, |d| {
                    d["kind"] == "choose-ability-location" && d["location"]["cell"] == "B3"
                })?;
                checkpoint(session);
                let first = if swap { "C4" } else { "B4" };
                assert_eq!(common::offered(session), ["B4", "C4"]);
                common::choose(session, first)?;
                let now = state(session);
                let (at, other) = if swap { ("B4", "C4") } else { ("C4", "B4") };
                assert_eq!(now["realm"]["sites"][at]["cardId"], "land");
                assert_eq!(now["realm"]["sites"][other]["cardId"], "rock");
                assert_eq!(now["players"]["north"]["avatar"]["location"], at);
                assert_eq!(place(session, &mole), (json!(at), json!("underground")));
                assert!(unit(session, &weak).is_none(), "it can't live below");
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_dead_bear_or_site_gives_charge() {
    let hunter = minion(
        &json!({"staticProgram":{"condition":"cemetery-has-site-or-bear",
        "effects":[{"op":"grant-keyword","recipients":"self","keyword":"charge"}]}}),
    );
    let bolt = spell(
        "magic",
        &json!({"effectProgram":{"selection":{"kind":"unit","relation":"anywhere"},
            "effects":[{"op":"damage","recipients":"target","amount":9}]}}),
    );
    for bear in [true, false] {
        let mut dead = minion(&json!({}));
        if bear {
            dead["isBear"] = json!(true);
        }
        scenario(
            &json!({"hunter":hunter,"bolt":bolt,"dead":dead}),
            &LAND,
            &["hunter", "bolt", "dead", "hunter", "bolt", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                let hunter = summon(session, "hunter", "C4", None)?;
                let dead = summon(session, "dead", "C4", None)?;
                let moves = |session: &Session| {
                    session.legal_actions().unwrap().iter().any(|action| {
                        action.descriptor["kind"] == "move-and-attack"
                            && action.descriptor["unitInstanceId"] == hunter
                    })
                };
                assert!(!moves(session));
                act(session, |d| {
                    d["cardId"] == "bolt" && d["target"]["instanceId"] == dead
                })?;
                assert_eq!(moves(session), bear);
                Some(())
            },
        );
    }
}
