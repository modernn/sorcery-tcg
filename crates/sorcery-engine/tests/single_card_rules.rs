//! Rules that only a card or two have, and gaps found while converting cards. Every definition
//! is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, event, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn step(what: &str) -> Value {
    json!({"op":"special","what":what})
}

fn rule(what: &str) -> Value {
    json!({"effects":[step(what)]})
}

fn magic(effects: &Value) -> Value {
    spell("magic", &json!({"effectProgram":{"effects":effects}}))
}

/// Deals this much to any unit.
fn bolt(amount: u8) -> Value {
    magic(&json!([{"op":"choose-unit","relation":"anywhere"},
        {"op":"damage","recipients":"chosen","amount":amount}]))
}

fn artifact(subtype: &str, extra: &Value) -> Value {
    let mut card = json!({"cardType":"artifact","elements":["earth"],"manaCost":0,
        "subtypes":[subtype],"thresholds":{"air":0,"earth":0,"fire":0,"water":0}});
    for (key, value) in extra.as_object().unwrap() {
        card[key] = value.clone();
    }
    card
}

fn cast(session: &mut Session, card: &str) -> Option<common::Events> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card
    })
    .map(|(_, events)| events)
}

fn pick(session: &mut Session, id: &Value) -> Option<common::Events> {
    act(session, |d| {
        d["kind"] == "choose-ability" && d["target"]["instanceId"] == *id
    })
    .map(|(_, events)| events)
}

fn offers(session: &Session, id: &Value) -> bool {
    session.legal_actions().unwrap().iter().any(|action| {
        action.descriptor["kind"] == "choose-ability"
            && action.descriptor["target"]["instanceId"] == *id
    })
}

fn artifacts(session: &Session) -> usize {
    state(session)["realm"]["artifacts"]
        .as_array()
        .map_or(0, Vec::len)
}

#[test]
fn armour_goes_in_place_of_its_bearer() {
    scenario(
        &json!({"plain":minion(&json!({})), "bolt":bolt(5),
            "aegis":artifact("Armor", &json!({"staticProgram":rule("dies-for-bearer")}))}),
        &LAND,
        &["plain", "bolt", "aegis", "plain", "bolt", "bolt"],
        |session| {
            play_site(session, "land", "C4")?;
            let bearer = summon(session, "plain", "C4", None)?;
            act(session, |d| {
                d["kind"] == "cast-artifact" && d["bearer"]["instanceId"] == bearer
            })?;
            cast(session, "bolt")?;
            let events = pick(session, &bearer)?;
            assert!(event(&events, "minion-spared").is_some());
            assert_eq!(unit(session, &bearer)?["damage"], 0);
            assert_eq!(artifacts(session), 0);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_barricade_stops_damage_and_breaks_at_three() {
    for (amount, left) in [(2, 1), (3, 0)] {
        scenario(
            &json!({"plain":minion(&json!({})), "bolt":bolt(amount),
                "wall":artifact("Monument", &json!({"staticProgram":rule("barricade")}))}),
            &LAND,
            &["plain", "bolt", "wall", "plain", "bolt", "wall"],
            |session| {
                play_site(session, "land", "C4")?;
                let ally = summon(session, "plain", "C4", None)?;
                act(session, |d| {
                    d["kind"] == "cast-artifact" && d["cell"] == "C4"
                })?;
                assert_eq!(artifacts(session), 1);
                cast(session, "bolt")?;
                let events = pick(session, &ally)?;
                assert!(event(&events, "damage-stopped").is_some());
                assert_eq!(unit(session, &ally)?["damage"], 0);
                assert_eq!(artifacts(session), left);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn an_enduring_minion_survives_harm_but_not_a_sacrifice() {
    let sweep = magic(&json!([step("destroy-everything")]));
    let price = magic(&json!([
        {"op":"choose-card","from":"own-realm","cards":{"kind":"minion"}}, step("sacrifice-card")]));
    scenario(
        &json!({"doom":minion(&json!({"staticProgram":rule("enduring")})), "bolt":bolt(9),
            "sweep":sweep, "price":price}),
        &LAND,
        &["doom", "bolt", "sweep", "price", "doom", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let doom = summon(session, "doom", "C4", None)?;
            cast(session, "bolt")?;
            pick(session, &doom)?;
            assert_eq!(unit(session, &doom)?["damage"], 9);
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "spellbook")?;
            if cast(session, "price").is_some() {
                assert!(unit(session, &doom).is_none());
            } else {
                return None;
            }
            checkpoint(session);
            Some(())
        },
    );
    scenario(
        &json!({"doom":minion(&json!({"staticProgram":rule("enduring"), "voidwalk":true})),
            "sweep":magic(&json!([step("destroy-everything")]))}),
        &LAND,
        &["doom", "sweep", "doom", "sweep", "doom", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let doom = summon(session, "doom", "C4", None)?;
            cast(session, "sweep")?;
            assert!(unit(session, &doom).is_some());
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_slayer_is_lethal_to_evil_alone() {
    for (subtypes, dies) in [(json!(["Demon"]), true), (json!(["Mortal"]), false)] {
        let foe = json!({"attack":0,"defense":9,"subtypes":subtypes});
        scenario(
            &json!({"hero":minion(&json!({"charge":true,"defense":9,
                    "staticProgram":rule("lethal-to-evil")})),
                "foe":minion(&foe)}),
            &LAND,
            &["hero", "foe", "plain", "hero", "foe", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                let foe = summon(session, "foe", "C4", None)?;
                pass(session, "atlas")?;
                let hero = summon(session, "hero", "C4", None)?;
                act(session, |d| {
                    d["kind"] == "move-and-attack"
                        && d["unitInstanceId"] == hero
                        && d["to"]["cell"] == "C4"
                })?;
                act(session, |d| {
                    d["kind"] == "declare-attack" && d["target"]["instanceId"] == foe
                })?;
                while act(session, |d| d["kind"] == "close-defend").is_some() {}
                assert_eq!(unit(session, &foe).is_none(), dies);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn allies_break_an_undefended_site() {
    scenario(
        &json!({"queen":minion(&json!({"staticProgram":rule("allies-break-sites")})),
            "raider":minion(&json!({"charge":true}))}),
        &LAND,
        &["queen", "raider", "plain", "queen", "raider", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            summon(session, "queen", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C2")?;
            pass(session, "atlas")?;
            let raider = summon(session, "raider", "C3", None)?;
            act(session, |d| {
                d["kind"] == "move-and-attack"
                    && d["unitInstanceId"] == raider
                    && d["to"]["cell"] == "C2"
            })?;
            act(session, |d| {
                d["kind"] == "declare-attack" && d["target"]["kind"] == "site"
            })?;
            while act(session, |d| d["kind"] == "close-defend").is_some() {}
            assert_eq!(state(session)["players"]["south"]["avatar"]["life"], 16);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn evil_on_a_site_costs_its_controller_life() {
    let spire =
        json!({"cardType":"site","elements":["air"],"staticProgram":rule("evil-costs-life")});
    scenario(
        &json!({"spire":spire, "fiend":minion(&json!({"subtypes":["Demon"]}))}),
        &["spire", "land", "spire", "land", "spire", "land"],
        &["fiend", "plain", "fiend", "plain", "fiend", "plain"],
        |session| {
            play_site(session, "spire", "C4")?;
            summon(session, "fiend", "C4", None)?;
            summon(session, "fiend", "C4", None)?;
            pass(session, "atlas")?;
            assert_eq!(state(session)["players"]["north"]["avatar"]["life"], 19);
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            assert_eq!(state(session)["players"]["south"]["avatar"]["life"], 20);
            assert_eq!(state(session)["players"]["north"]["avatar"]["life"], 19);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_gaze_can_reach_every_place_beside() {
    scenario(
        &json!({"gorgon":minion(&json!({"staticProgram":rule("gaze-beside")}))}),
        &LAND,
        &["gorgon", "plain", "plain", "gorgon", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let ally = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let far = summon(session, "plain", "C1", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "B4")?;
            let gorgon = summon(session, "gorgon", "B4", None)?;
            let gazes = state(session)["gazes"]["disabled"].clone();
            let hit = |id: &Value| {
                gazes
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|entry| entry["unit"]["instanceId"] == *id)
            };
            assert!(hit(&ally) && !hit(&far) && !hit(&gorgon), "{gazes}");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_random_boon_lasts_for_the_turn() {
    scenario(
        &json!({"imp":minion(&json!({"atStartOfControllerTurnProgram":{"effects":[step("random-boon")]}}))}),
        &LAND,
        &["imp", "plain", "plain", "imp", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let imp = summon(session, "imp", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let events = act(session, |d| d["kind"] == "end-turn")?.1;
            assert!(event(&events, "die-rolled").is_some());
            assert_eq!(
                unit(session, &imp)?["temporaryModifiers"].as_array()?.len(),
                1
            );
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn the_witching_hour_lifts_evil_spirits_and_casters() {
    scenario(
        &json!({"hour":magic(&json!([step("witching-hour")])),
            "ghost":minion(&json!({"subtypes":["Spirit"]})),
            "mage":minion(&json!({"subtypes":["Mortal"],"spellcaster":true})),
            "plain":minion(&json!({"subtypes":["Mortal"]}))}),
        &LAND,
        &["hour", "ghost", "mage", "plain", "hour", "ghost"],
        |session| {
            play_site(session, "land", "C4")?;
            let ghost = summon(session, "ghost", "C4", None)?;
            let other = summon(session, "plain", "C4", None)
                .or_else(|| summon(session, "mage", "C4", None))?;
            cast(session, "hour")?;
            let boons = |id: &Value| {
                unit(session, id).unwrap()["temporaryModifiers"]
                    .as_array()
                    .map_or(0, Vec::len)
            };
            assert_eq!(boons(&ghost), 2);
            let lifted = unit(session, &other)?["cardId"] == "mage";
            assert_eq!(boons(&other), if lifted { 2 } else { 0 });
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn warded_enemies_near_change_sides() {
    scenario(
        &json!({"bane":minion(&json!({"genesisProgram":{"effects":[step("take-warded-near")]}})),
            "saint":minion(&json!({"ward":true}))}),
        &LAND,
        &["bane", "saint", "plain", "bane", "saint", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let saint = summon(session, "saint", "C4", None)?;
            let other = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            summon(session, "bane", "C4", None)?;
            assert_eq!(unit(session, &saint)?["controller"], "north");
            assert_eq!(unit(session, &saint)?["warded"], true);
            assert_eq!(unit(session, &other)?["controller"], "south");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_dying_squeaker_calls_the_pigs_it_finds() {
    let found = json!({"op":"choose-card","from":"looked","cards":{"card":"pig","kind":"minion"}});
    let enter = json!({"op":"bring-in-card","at":"source"});
    let squeaker = minion(
        &json!({"defense":1,"deathriteProgram":{"effects":[step("look-next-five"),
        found, enter, found, enter, found, enter, step("looked-to-bottom-shuffled")]}}),
    );
    scenario(
        &json!({"squeaker":squeaker, "pig":minion(&json!({})), "bolt":bolt(5)}),
        &LAND,
        &["squeaker", "bolt", "pig", "pig", "pig", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let squeaker = summon(session, "squeaker", "C4", None)?;
            cast(session, "bolt")?;
            pick(session, &squeaker)?;
            let after = state(session);
            let pigs = after["realm"]["units"].as_array()?.len();
            if pigs < 2 {
                return None;
            }
            assert!(
                after["realm"]["units"]
                    .as_array()?
                    .iter()
                    .all(|unit| unit["cardId"] == "pig")
            );
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_tribute_untaps_an_evil_neighbour() {
    let tribute = minion(
        &json!({"charge":true,"activatedProgram":{"program":{"effects":[
        {"op":"choose-unit","relation":"adjacent","kind":"minion","alliedOnly":true,"only":"evil","excludeSource":true},
        {"op":"untap","recipients":"chosen"}, step("sacrifice-self")]}}}),
    );
    scenario(
        &json!({"tribute":tribute, "fiend":minion(&json!({"charge":true,"subtypes":["Demon"],
            "activatedProgram":{"cost":[{"cost":"tap"}],"program":{"effects":[
                {"op":"heal","who":"controller","amount":1}]}}}))}),
        &LAND,
        &["tribute", "fiend", "plain", "tribute", "fiend", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let fiend = summon(session, "fiend", "C4", None)?;
            let tribute = summon(session, "tribute", "C4", None)?;
            act(session, |d| {
                d["kind"] == "activate-program" && d["sourceInstanceId"] == fiend
            })?;
            assert_eq!(unit(session, &fiend)?["tapped"], true);
            act(session, |d| {
                d["kind"] == "activate-program" && d["sourceInstanceId"] == tribute
            })?;
            pick(session, &fiend)?;
            assert_eq!(unit(session, &fiend)?["tapped"], false);
            assert!(unit(session, &tribute).is_none());
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_dying_knight_strikes_a_target_near() {
    let knight = minion(
        &json!({"attack":3,"defense":3,"deathriteProgram":{"effects":[
        {"op":"choose-unit","relation":"nearby","kind":"minion","only":"enemy","targets":true},
        {"op":"strike","striker":"source","recipients":"chosen"}]}}),
    );
    scenario(
        &json!({"knight":knight, "bolt":bolt(5), "shade":minion(&json!({"stealth":true}))}),
        &LAND,
        &["knight", "bolt", "plain", "shade", "bolt", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let foe = summon(session, "plain", "C4", None)?;
            let shade = summon(session, "shade", "C4", None)?;
            pass(session, "atlas")?;
            let knight = summon(session, "knight", "C4", None)?;
            cast(session, "bolt")?;
            pick(session, &knight)?;
            assert!(!offers(session, &shade));
            pick(session, &foe)?;
            assert!(unit(session, &foe).is_none());
            assert!(unit(session, &shade).is_some());
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_chosen_minion_becomes_a_token() {
    let shrink = magic(&json!([
        {"op":"choose-unit","relation":"anywhere","kind":"minion","subtype":"Mortal"},
        {"op":"summon-token","token":"page","count":1,"destination":"instead-of-target"}]));
    scenario(
        &json!({"shrink":shrink, "page":minion(&json!({"token":true,"manaCost":null,"subtypes":["Mortal"]})),
            "plain":minion(&json!({"subtypes":["Mortal"],"stealth":true}))}),
        &LAND,
        &["shrink", "plain", "plain", "shrink", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let foe = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            cast(session, "shrink")?;
            pick(session, &foe)?;
            assert_eq!(unit(session, &foe)?["cardId"], "page");
            checkpoint(session);
            Some(())
        },
    );
}
