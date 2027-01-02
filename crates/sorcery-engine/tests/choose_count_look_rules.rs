//! Alternatives, counted draws, searches and looks. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, avatar, checkpoint, event, minion, pass, play_site, scenario,
    scenario_with_collection, spell, state, summon, unit, with,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn special(what: &str) -> Value {
    json!({"op":"special","what":what})
}

fn genesis(effects: &Value) -> Value {
    minion(&json!({"genesisProgram":{"effects":effects}}))
}

fn magic(effects: &Value) -> Value {
    spell("magic", &json!({"effectProgram":{"effects":effects}}))
}

fn may(session: &mut Session, accept: bool) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "choose-ability-may" && d["accept"] == accept
    })
    .map(|(_, events)| events)
}

fn cast(session: &mut Session, card: &str) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card
    })
    .map(|(_, events)| events)
}

fn pick(session: &mut Session, chosen: bool) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "choose-ability-card" && d["cardInstanceId"].is_null() != chosen
    })
    .map(|(_, events)| events)
}

fn spells(session: &Session, seat: &str) -> Vec<String> {
    state(session)["players"][seat]["hand"]["spellbook"]
        .as_array()
        .unwrap()
        .iter()
        .map(|card| card["cardId"].as_str().unwrap().to_owned())
        .collect()
}

fn life(session: &Session, seat: &str) -> u64 {
    state(session)["players"][seat]["avatar"]["life"]
        .as_u64()
        .unwrap()
}

fn spellbook(session: &Session, seat: &str) -> usize {
    state(session)["players"][seat]["spellbook"]
        .as_array()
        .unwrap()
        .len()
}

#[test]
fn a_site_gives_one_affinity_out_of_several() {
    let grants = |element: &str| json!({"op":"provide-affinity","elements":[element]});
    let valley = json!({"cardType":"site","elements":[],"genesisProgram":{"effects":[
        {"op":"may","then":2}, grants("fire"), special("done"),
        {"op":"may","then":2}, grants("water"), special("done"),
        grants("air")]}});
    let fiery = minion(&json!({"thresholds":{"air":0,"earth":0,"fire":1,"water":0}}));
    let wet = minion(&json!({"thresholds":{"air":0,"earth":0,"fire":0,"water":1}}));
    for picked in [0, 1, 2] {
        scenario(
            &json!({"valley":valley, "fiery":fiery, "wet":wet}),
            &["valley", "land", "valley", "land", "valley", "land"],
            &["fiery", "wet", "plain", "fiery", "wet", "plain"],
            |session| {
                play_site(session, "valley", "C4")?;
                if picked > 0 {
                    may(session, false)?;
                }
                may(session, picked < 2)?;
                checkpoint(session);
                let hand = spells(session, "north");
                if !hand.contains(&"fiery".to_owned()) || !hand.contains(&"wet".to_owned()) {
                    return None;
                }
                let fire = summon(session, "fiery", "C4", None).is_some();
                let water = summon(session, "wet", "C4", None).is_some();
                assert_eq!((fire, water), (picked == 0, picked == 1));
                Some(())
            },
        );
    }
}

#[test]
fn a_sacrifice_ends_the_program_and_otherwise_the_hit_follows() {
    let maw = genesis(&json!([
        {"op":"choose-card","from":"own-realm","cards":{"kind":"minion"},"optional":true},
        special("sacrifice-card-then-done"),
        {"op":"damage","amount":4,"recipients":{"query":{"area":{"realm":{}},"kind":"avatar",
            "controller":"allied"}}}]));
    for fed in [true, false] {
        scenario(
            &json!({"maw":maw}),
            &LAND,
            &["maw", "plain", "maw", "plain", "maw", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                let food = summon(session, "plain", "C4", None)?;
                summon(session, "maw", "C4", None)?;
                if fed {
                    act(session, |d| {
                        d["kind"] == "choose-ability-card" && d["cardInstanceId"] == food
                    })?;
                } else {
                    pick(session, false)?;
                }
                assert_eq!(unit(session, &food).is_none(), fed);
                assert_eq!(life(session, "north"), if fed { 20 } else { 16 });
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_kiss_wards_the_wounded_or_heals_its_player() {
    let kisser = genesis(&json!([
        {"op":"choose-unit","relation":"nearby","kind":"minion","only":"wounded","optional":true},
        {"op":"give-ward","recipients":"chosen"},
        special("done-if-chosen"),
        {"op":"heal","who":"controller","amount":2}]));
    let sting = genesis(&json!([
        {"op":"damage","amount":1,"recipients":{"query":{"area":{"realm":{}}}}}]));
    for warding in [true, false] {
        scenario(
            &json!({"kisser":kisser, "sting":sting}),
            &LAND,
            &["kisser", "sting", "plain", "kisser", "sting", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                let hurt = summon(session, "plain", "C4", None)?;
                summon(session, "sting", "C4", None)?;
                assert_eq!(life(session, "north"), 19);
                summon(session, "kisser", "C4", None)?;
                act(session, |d| {
                    d["kind"] == "choose-ability"
                        && (if warding {
                            d["target"]["instanceId"] == hurt
                        } else {
                            d["target"].is_null()
                        })
                })?;
                assert_eq!(unit(session, &hurt)?["warded"], warding);
                assert_eq!(life(session, "north"), if warding { 19 } else { 20 });
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_minion_is_a_spellcaster_until_the_turn_ends() {
    let wizard = genesis(&json!([
        {"op":"may","then":2},
        {"op":"grant","recipients":"source","modifier":"spellcaster","amount":1,"duration":"this-turn"},
        special("done"),
        {"op":"choose-direction"}, {"op":"projectile","amount":1}]));
    scenario(
        &json!({"wizard":wizard, "trick":magic(&json!([{"op":"heal","who":"controller","amount":1}]))}),
        &LAND,
        &["wizard", "trick", "plain", "wizard", "trick", "trick"],
        |session| {
            play_site(session, "land", "C4")?;
            let wizard = summon(session, "wizard", "C4", None)?;
            may(session, true)?;
            let can = |session: &Session| {
                session.legal_actions().unwrap().iter().any(|action| {
                    action.descriptor["kind"] == "cast-magic"
                        && action.descriptor["casterInstanceId"] == wizard
                })
            };
            if !spells(session, "north").contains(&"trick".to_owned()) {
                return None;
            }
            assert!(can(session));
            checkpoint(session);
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            assert!(!can(session));
            Some(())
        },
    );
}

#[test]
fn a_search_brings_a_cheap_flier_and_shuffles() {
    let falconer = genesis(&json!([
        {"op":"may","then":3},
        {"op":"choose-card","from":"hand-or-spellbook",
            "cards":{"kind":"minion","airborne":true,"maxCost":2,"subtypes":["Beast"]}},
        {"op":"bring-in-card","at":"source"},
        special("shuffle-spellbook")]));
    let bird = |cost: u64| minion(&json!({"airborne":true,"manaCost":cost,"subtypes":["Beast"]}));
    scenario(
        &json!({"falconer":with(falconer, &json!({"subtypes":["Mortal"]})),
            "falcon":bird(2), "roc":bird(3), "plain":minion(&json!({"subtypes":["Mortal"]}))}),
        &LAND,
        &["falconer", "falcon", "roc", "plain", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            summon(session, "falconer", "C4", None)?;
            let held = spells(session, "north").contains(&"falcon".to_owned());
            let before = spellbook(session, "north");
            let events = may(session, true)?;
            assert!(event(&events, "ability-card-choice-committed").is_none());
            let units = state(session)["realm"]["units"].clone();
            let names: Vec<_> = units
                .as_array()
                .unwrap()
                .iter()
                .map(|u| u["cardId"].clone())
                .collect();
            assert!(names.contains(&json!("falcon")) && !names.contains(&json!("roc")));
            assert_eq!(spellbook(session, "north"), before - usize::from(!held));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn draws_are_counted_on_the_board() {
    let council = magic(&json!([special("draw-per-unique-ally")]));
    let alliance = magic(&json!([special("draw-per-rarity")]));
    let cards = json!({"council":council, "alliance":alliance,
        "king":minion(&json!({"rarity":"unique"})), "plain":minion(&json!({"rarity":"elite"}))});
    scenario(
        &cards,
        &LAND,
        &["council", "alliance", "king", "plain", "king", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            summon(session, "king", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "spellbook")?;
            summon(session, "plain", "C4", None)?;
            let events = cast(session, "alliance")?;
            assert!(event(&events, "ability-draw-split-committed").is_none());
            act(session, |d| {
                d["kind"] == "choose-ability-draw-split" && d["sites"] == 1 && d["spells"] == 1
            })?;
            checkpoint(session);
            act(session, |d| {
                d["kind"] == "choose-ability-draw" && d["zone"] == "spellbook"
            })?;
            assert!(
                session
                    .legal_actions()
                    .unwrap()
                    .iter()
                    .any(|action| action.descriptor["kind"] == "end-turn")
            );
            let atlas = state(session)["players"]["north"]["atlas"]
                .as_array()
                .unwrap()
                .len();
            cast(session, "council")?;
            act(session, |d| {
                d["kind"] == "choose-ability-draw" && d["zone"] == "atlas"
            })?;
            assert_eq!(
                state(session)["players"]["north"]["atlas"]
                    .as_array()
                    .unwrap()
                    .len(),
                atlas - 1
            );
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn evil_costs_life_and_halved_life_stays_halved() {
    let reckoning = genesis(&json!([special("lose-per-evil")]));
    let wish = magic(&json!([special("halve-most-life")]));
    let fill = magic(&json!([special("fill-life")]));
    scenario(
        &json!({"reckoning":reckoning, "wish":wish, "fill":fill,
            "plain":minion(&json!({"subtypes":["Demon"]})),
            "avatar":avatar(&json!({"life":17}))}),
        &LAND,
        &["reckoning", "wish", "fill", "plain", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            summon(session, "plain", "C4", None)?;
            pass(session, "spellbook")?;
            play_site(session, "land", "C1")?;
            pass(session, "spellbook")?;
            summon(session, "reckoning", "C4", None)?;
            assert_eq!((life(session, "north"), life(session, "south")), (16, 17));
            cast(session, "wish")?;
            assert_eq!((life(session, "north"), life(session, "south")), (9, 9));
            pass(session, "spellbook")?;
            pass(session, "spellbook")?;
            cast(session, "fill")?;
            assert_eq!((life(session, "north"), life(session, "south")), (9, 9));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn faeries_and_the_void_feed_the_hand() {
    let court = minion(
        &json!({"subtypes":["Faerie"],"atStartOfControllerTurnProgram":
        {"effects":[special("each-draws-per-faerie")]}}),
    );
    scenario(
        &json!({"court":court, "plain":minion(&json!({"subtypes":["Mortal"]}))}),
        &LAND,
        &["court", "plain", "court", "plain", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            summon(session, "court", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let before = (
                spells(session, "north").len(),
                spells(session, "south").len(),
            );
            pass(session, "atlas")?;
            let after = (
                spells(session, "north").len(),
                spells(session, "south").len(),
            );
            assert_eq!(after, (before.0 + 1, before.1 + 1));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn the_top_seven_give_up_evil_minions_of_different_names() {
    let take = json!({"op":"choose-card","from":"looked","cards":{"kind":"minion","evil":true},
        "optional":true});
    let mass = magic(&json!([
        special("look-top-seven"),
        take,
        special("take-looked"),
        take,
        special("take-looked"),
        take,
        special("take-looked"),
        special("looked-to-bottom")
    ]));
    let evil = minion(&json!({"subtypes":["Undead"]}));
    scenario(
        &json!({"mass":mass, "ghoul":evil, "wight":evil, "plain":minion(&json!({"subtypes":["Mortal"]}))}),
        &LAND,
        &["mass", "ghoul", "ghoul", "ghoul", "wight", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let held = spells(session, "north");
            if held.iter().filter(|card| *card == "ghoul").count() != 1
                || held.contains(&"wight".to_owned())
            {
                return None;
            }
            cast(session, "mass")?;
            act(session, |d| {
                d["kind"] == "choose-ability-card" && !d["cardInstanceId"].is_null()
            })?;
            checkpoint(session);
            pick(session, true)?;
            // Only a second ghoul and a mortal are left.
            assert!(
                session
                    .legal_actions()
                    .unwrap()
                    .iter()
                    .any(|action| action.descriptor["kind"] == "end-turn")
            );
            let now = spells(session, "north");
            assert!(now.contains(&"wight".to_owned()));
            assert_eq!(now.len(), held.len() + 1);
            assert_eq!(spellbook(session, "north"), 1);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn the_opponents_top_spell_joins_or_goes_to_the_bottom() {
    let lure = minion(&json!({"atEndOfControllerTurnProgram":{"effects":[
        special("reveal-top-spell"), {"op":"bring-in-card","at":"source"}]}}));
    for lured in [true, false] {
        scenario(
            &json!({"lure":lure, "trick":magic(&json!([{"op":"heal","who":"controller","amount":1}]))}),
            &LAND,
            &["lure", "trick", "plain", "lure", "trick", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                summon(session, "lure", "C4", None)?;
                let top = state(session)["players"]["south"]["spellbook"][0].clone();
                if (top["cardId"] == "plain") != lured || top["cardId"] == "lure" {
                    return None;
                }
                let (_, events) = act(session, |d| d["kind"] == "end-turn")?;
                assert_eq!(event(&events, "spell-revealed")?["cardId"], top["cardId"]);
                let stolen = unit(session, &top["instanceId"]);
                assert_eq!(stolen.is_some(), lured);
                if let Some(stolen) = stolen {
                    assert_eq!(
                        (&stolen["controller"], &stolen["location"]),
                        (&json!("north"), &json!("C4"))
                    );
                } else {
                    let left = state(session)["players"]["south"]["spellbook"].clone();
                    assert_eq!(
                        left.as_array().unwrap().last().unwrap()["instanceId"],
                        top["instanceId"]
                    );
                }
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn an_artifact_in_hand_is_traded_for_one_as_rare() {
    let post = json!({"cardType":"site","elements":["earth"],"genesisProgram":{"effects":[
        {"op":"choose-card","from":"hand","cards":{"kind":"artifact"},"optional":true},
        special("hold-card"),
        {"op":"choose-card","from":"collection-like-held","cards":{"kind":"artifact"}},
        special("trade-held-card")]}});
    let tool = |rarity: &str| spell("artifact", &json!({"rarity":rarity,"bearerPowerBonus":1}));
    scenario_with_collection(
        &json!({"post":post, "spoon":tool("ordinary"), "fork":tool("ordinary"), "crown":tool("unique")}),
        &["post", "land", "post", "land", "post", "land"],
        &["spoon", "plain", "spoon", "plain", "spoon", "plain"],
        &["fork", "crown"],
        |session| {
            play_site(session, "post", "C4")?;
            pick(session, true)?;
            assert!(spells(session, "north").contains(&"fork".to_owned()));
            let left = state(session)["players"]["north"]["collection"].clone();
            let left: Vec<_> = left
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["cardId"].clone())
                .collect();
            assert!(left.contains(&json!("spoon")) && left.contains(&json!("crown")));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn two_of_three_dead_are_banished_for_the_third() {
    let pick = json!({"op":"choose-card","from":"own-cemetery","cards":{"kind":"minion"}});
    let konrul = minion(&json!({"atEndOfControllerTurnProgram":{"effects":[
        special("done-unless-three-dead"), {"op":"may","then":6},
        pick, {"op":"move-card","to":"banished"}, pick, {"op":"move-card","to":"banished"},
        pick, {"op":"move-card","to":"hand"}]}}));
    let doom = magic(
        &json!([{"op":"destroy","recipients":{"query":{"area":{"realm":{}},"kind":"minion"}}}]),
    );
    scenario(
        &json!({"konrul":konrul, "doom":doom}),
        &LAND,
        &["plain", "plain", "plain", "konrul", "doom", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            summon(session, "plain", "C4", None)?;
            summon(session, "plain", "C4", None)?;
            pass(session, "spellbook")?;
            play_site(session, "land", "C1")?;
            pass(session, "spellbook")?;
            summon(session, "plain", "C4", None)?;
            cast(session, "doom")?;
            pass(session, "spellbook")?;
            pass(session, "spellbook")?;
            summon(session, "konrul", "C4", None)?;
            act(session, |d| d["kind"] == "end-turn")?;
            may(session, true)?;
            checkpoint(session);
            let player = state(session)["players"]["north"].clone();
            assert!(spells(session, "north").contains(&"plain".to_owned()));
            assert_eq!(player["cemetery"].as_array().unwrap().len(), 1);
            Some(())
        },
    );
}
