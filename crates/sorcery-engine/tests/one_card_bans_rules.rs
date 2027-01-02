//! Continuous bans that only a card or two have. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, event, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn bans(what: &str) -> Value {
    json!({"effects":[{"op":"special","what":what}]})
}

fn guard(what: &str) -> Value {
    minion(&json!({"burrowing":true,"staticProgram":bans(what)}))
}

fn ground(what: &str) -> Value {
    json!({"cardType":"site","elements":["earth"],"staticProgram":bans(what)})
}

fn can(session: &Session, wanted: impl Fn(&Value) -> bool) -> bool {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .any(|action| wanted(&action.descriptor))
}

fn can_summon(session: &Session, card: &str, cell: &str) -> bool {
    can(session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == card && d["cell"] == cell
    })
}

fn walk(session: &mut Session, id: &Value, to: &str) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "move-and-attack" && d["unitInstanceId"] == *id && d["to"]["cell"] == to
    })
    .map(|(_, events)| events)
}

fn cast(session: &mut Session, card: &str, key: &str, value: &Value) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card && d[key] == *value
    })
    .map(|(_, events)| events)
}

#[test]
fn nobody_is_summoned_to_a_waste_or_in_front_of_it() {
    let cards = json!({"waste":ground("bar-summons-ahead")});
    scenario(
        &cards,
        &["waste", "land", "waste", "land", "waste", "land"],
        &["plain"; 6],
        |session| {
            play_site(session, "land", "C4")?;
            let walker = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "waste", "C1")?;
            assert!(!can_summon(session, "plain", "C1"));
            assert!(can_summon(session, "plain", "C4"));
            pass(session, "atlas")?;
            play_site(session, "waste", "C3")?;
            assert!(!can_summon(session, "plain", "C3"));
            assert!(can_summon(session, "plain", "C4"));
            walk(session, &walker, "C3")?;
            act(session, |d| d["kind"] == "decline-attack");
            pass(session, "atlas")?;
            // In front of the waste on the first row, seen from its own side.
            play_site(session, "land", "C2")?;
            assert!(!can_summon(session, "plain", "C2"));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_loner_keeps_its_own_side_out() {
    let cards = json!({"loner":guard("bar-allies")});
    scenario(
        &cards,
        &LAND,
        &["loner", "plain", "loner", "plain", "loner", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let friend = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            summon(session, "loner", "C3", Some("underground"))?;
            assert!(!can_summon(session, "plain", "C3"));
            assert!(walk(session, &friend, "C3").is_none());
            pass(session, "atlas")?;
            assert!(can_summon(session, "plain", "C3"));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn guarded_sites_stand() {
    for what in ["fix-own-site", "spare-near-sites"] {
        let cards = json!({"guard":guard(what),
            "raze":spell("magic", &json!({"destroyTargetSite":true}))});
        scenario(
            &cards,
            &LAND,
            &["guard", "raze", "guard", "raze", "plain", "raze"],
            |session| {
                play_site(session, "land", "C4")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                summon(session, "guard", "C1", None)?;
                pass(session, "atlas")?;
                let target = state(session)["realm"]["sites"]["C1"]["instanceId"].clone();
                let events = cast(session, "raze", "targetSiteInstanceId", &target)?;
                event(&events, "site-destruction-prevented").unwrap();
                pass(session, "atlas")?;
                // Its own side can still destroy a site that is only spared by the enemy.
                let events = cast(session, "raze", "targetSiteInstanceId", &target)?;
                assert_eq!(
                    event(&events, "site-destroyed").is_some(),
                    what == "spare-near-sites"
                );
                checkpoint(session);
                Some(())
            },
        );
    }
}

fn paths(session: &Session) -> Vec<Value> {
    let actions = session.legal_actions().unwrap();
    actions
        .iter()
        .filter(|action| action.descriptor["kind"] == "shoot-projectile")
        .filter(|action| action.descriptor["direction"] == "south")
        .map(|action| {
            json!([
                action.descriptor["path"].as_array().unwrap().len(),
                action.descriptor["hit"].is_null()
            ])
        })
        .collect()
}

#[test]
fn shots_stop_before_a_thicket_and_before_an_enemy_knight() {
    let cards = json!({"copse":ground("stop-projectiles"),
        "knight":guard("stop-enemy-projectiles"),
        "archer":minion(&json!({"ranged":true,"charge":true}))});
    let run = |copse: bool, at: &'static str, expected: Value| {
        scenario(
            &cards,
            &["copse", "land", "copse", "land", "copse", "land"],
            &["knight", "archer", "knight", "archer", "plain", "archer"],
            |session| {
                play_site(session, "land", "C4")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                pass(session, "atlas")?;
                play_site(session, if copse { "copse" } else { "land" }, "C3")?;
                pass(session, "atlas")?;
                summon(session, if copse { "plain" } else { "knight" }, at, None)?;
                pass(session, "spellbook")?;
                summon(session, "archer", "C4", None)?;
                assert_eq!(paths(session), [expected.clone()]);
                checkpoint(session);
                Some(())
            },
        );
    };
    run(true, "C3", json!([1, true]));
    run(false, "C3", json!([1, true]));
    run(false, "C4", json!([1, true]));
}

#[test]
fn the_first_attack_from_a_thicket_cannot_be_defended() {
    let cards = json!({"thicket":ground("undefended-first-attack"),
        "runner":minion(&json!({"charge":true}))});
    scenario(
        &cards,
        &["thicket", "land", "thicket", "land", "land", "land"],
        &["runner", "runner", "plain", "plain", "runner", "plain"],
        |session| {
            play_site(session, "thicket", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            pass(session, "spellbook")?;
            let prey = summon(session, "plain", "C3", None)?;
            summon(session, "plain", "C3", None)?;
            pass(session, "spellbook")?;
            for first in [true, false] {
                let runner = summon(session, "runner", "C4", None)?;
                walk(session, &runner, "C3")?;
                checkpoint(session);
                act(session, |d| {
                    d["kind"] == "declare-attack" && d["target"]["instanceId"] == prey
                })?;
                assert_eq!(state(session)["phase"] == "defend", !first);
            }
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_fence_keeps_the_void_out_of_its_land() {
    let cards = json!({"fence":ground("bar-void-exit"),
        "ghost":minion(&json!({"voidwalk":true}))});
    scenario(
        &cards,
        &["fence", "land", "land", "land", "land", "fence"],
        &["ghost", "plain", "ghost", "plain", "ghost", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let ghost = summon(session, "ghost", "B4", Some("void"))?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            let enters = |session: &Session| {
                can(session, |d| {
                    d["kind"] == "move-and-attack"
                        && d["unitInstanceId"] == ghost
                        && d["to"]["region"] == "surface"
                })
            };
            assert!(enters(session));
            play_site(session, "fence", "C3")?;
            assert!(!enters(session));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn allies_near_the_driftwood_stay_dry() {
    let cards = json!({"land":{"cardType":"site","elements":["water"]},
        "drift":guard("keep-near-allies-dry"),
        "sink":spell("magic", &json!({"submergeTargetMinion":true}))});
    scenario(
        &cards,
        &LAND,
        &["drift", "plain", "sink", "drift", "plain", "sink"],
        |session| {
            play_site(session, "land", "C4")?;
            let plain = summon(session, "plain", "C4", None)?;
            summon(session, "drift", "C4", None)?;
            act(session, |d| {
                d["kind"] == "cast-magic" && d["target"]["instanceId"] == plain
            })?;
            assert_eq!(unit(session, &plain)?["region"], "surface");
            checkpoint(session);
            Some(())
        },
    );
}

fn zap(rarity: &str, amount: u8, extra: &Value) -> Value {
    let card = spell(
        "magic",
        &json!({"rarity":rarity,"ordinary":rarity == "ordinary","effectProgram":{
            "selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
            "effects":[{"op":"damage","recipients":"target","amount":amount}]}}),
    );
    if rarity == "ordinary" {
        common::with(card, extra)
    } else {
        let mut card = common::with(card, extra);
        card.as_object_mut().unwrap().remove("ordinary");
        card
    }
}

#[test]
fn a_puppet_casts_no_fire_and_an_earl_nothing_common() {
    let fire = json!({"cardType":"site","elements":["fire"],"rarity":"elite"});
    let caster = |what: &str| {
        minion(&json!({"rarity":"unique","spellcaster":true,"staticProgram":bans(what)}))
    };
    let hot = json!({"thresholds":{"air":0,"earth":0,"fire":1,"water":0}});
    let cards = json!({"land":fire,"plain":minion(&json!({"rarity":"elite"})),
        "puppet":caster("cast-all-but-fire"),"earl":caster("cast-all-but-ordinary"),
        "hot":zap("elite", 1, &hot),"cold":zap("ordinary", 1, &json!({}))});
    scenario(
        &cards,
        &LAND,
        &["puppet", "earl", "hot", "cold", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let puppet = summon(session, "puppet", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "spellbook")?;
            let earl = summon(session, "earl", "C4", None)?;
            let casts = |session: &Session, who: &Value, card: &str| {
                can(session, |d| {
                    d["kind"] == "cast-magic"
                        && d["cardId"] == card
                        && d["casterInstanceId"] == *who
                })
            };
            // The Avatar could, so both cards are there and paid for.
            let avatar = state(session)["players"]["north"]["avatar"]["card"]["instanceId"].clone();
            for card in ["hot", "cold"] {
                casts(session, &avatar, card).then_some(())?;
            }
            assert!(!casts(session, &puppet, "hot") && casts(session, &puppet, "cold"));
            assert!(casts(session, &earl, "hot") && !casts(session, &earl, "cold"));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn common_cards_cannot_touch_an_earl() {
    let cards = json!({"land":{"cardType":"site","elements":["earth"],"rarity":"elite"},
        "plain":minion(&json!({"rarity":"elite"})),
        "earl":minion(&json!({"rarity":"unique","staticProgram":bans("shun-ordinary")})),
        "cheap":zap("ordinary", 1, &json!({})),
        "storm":spell("magic", &json!({"rarity":"ordinary","ordinary":true,"effectProgram":{"effects":[
            {"op":"damage","amount":1,"recipients":{"query":{"area":{"realm":{"region":"surface"}},"kind":"minion"}}}]}}))});
    scenario(
        &cards,
        &LAND,
        &["earl", "plain", "cheap", "storm", "plain", "storm"],
        |session| {
            play_site(session, "land", "C4")?;
            let earl = summon(session, "earl", "C4", None)?;
            let plain = summon(session, "plain", "C4", None)?;
            let aims = |session: &Session, card: &str, at: &Value| {
                can(session, |d| {
                    d["cardId"] == card && d["target"]["instanceId"] == *at
                })
            };
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "spellbook")?;
            aims(session, "cheap", &plain).then_some(())?;
            assert!(!aims(session, "cheap", &earl));
            act(session, |d| d["cardId"] == "storm")?;
            assert_eq!(unit(session, &earl)?["damage"], 0);
            assert_eq!(unit(session, &plain)?["damage"], 1);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn nothing_strengthens_a_monk() {
    for special in [true, false] {
        let mut monk = json!({"burrowing":true});
        if special {
            monk["staticProgram"] = bans("unchangeable");
        }
        let cards = json!({"monk":minion(&monk),"bolt":zap("elite", 3, &json!({})),
            "relic":spell("artifact", &json!({"staticProgram":{"effects":[
                {"op":"mod-power","amount":1,"recipients":"bearer"}]}}))});
        scenario(
            &cards,
            &LAND,
            &["monk", "relic", "bolt", "plain", "plain", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                let monk = summon(session, "monk", "C4", None)?;
                act(session, |d| {
                    d["kind"] == "cast-artifact" && d["bearer"]["instanceId"] == monk
                })?;
                act(session, |d| {
                    d["kind"] == "cast-magic" && d["target"]["instanceId"] == monk
                })?;
                assert_eq!(unit(session, &monk).is_none(), special);
                checkpoint(session);
                Some(())
            },
        );
    }
}

fn gale() -> Value {
    spell(
        "magic",
        &json!({"effectProgram":{"effects":[
            {"op":"choose-direction"},{"op":"special","what":"push-all"}]}}),
    )
}

fn blow(session: &mut Session, direction: &str) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == "gale"
    })?;
    act(session, |d| d["shotDirection"] == direction).map(|(_, events)| events)
}

#[test]
fn an_anchorman_steadies_his_allies_against_the_enemy_only() {
    let cards = json!({"anchor":minion(&json!({"staticProgram":bans("hold-near-allies")})),
        "gale":gale()});
    scenario(
        &cards,
        &LAND,
        &["anchor", "gale", "plain", "anchor", "gale", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            let plain = summon(session, "plain", "C4", None)?;
            summon(session, "anchor", "C4", None)?;
            pass(session, "atlas")?;
            let enemy = summon(session, "plain", "C4", None)?;
            blow(session, "south")?;
            assert_eq!(unit(session, &plain)?["location"], "C4");
            assert_eq!(unit(session, &enemy)?["location"], "C3");
            pass(session, "atlas")?;
            blow(session, "south")?;
            assert_eq!(unit(session, &plain)?["location"], "C3");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_sphere_holds_avatars_and_leaves_them_alone() {
    let cards = json!({"sphere":spell("aura", &json!({"staticProgram":bans("trap-avatars")})),
        "runner":minion(&json!({"charge":true})),
        "cure":spell("magic", &json!({"effectProgram":{"effects":[{"op":"heal","amount":1,"who":"opponent"}]}}))});
    scenario(
        &cards,
        &LAND,
        &["sphere", "sphere", "runner", "runner", "cure", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C2")?;
            pass(session, "spellbook")?;
            // The southern Avatar stands in the area and its neighbour to the north does not.
            act(session, |d| {
                d["kind"] == "cast-aura"
                    && d.to_string().contains("\"C1\"")
                    && d.to_string().contains("\"C2\"")
            })?;
            let south = state(session)["players"]["south"]["avatar"]["card"]["instanceId"].clone();
            let runner = summon(session, "runner", "C1", None)?;
            act(session, |d| {
                d["kind"] == "move-and-attack"
                    && d["unitInstanceId"] == runner
                    && d["to"]["cell"] == "C1"
            })?;
            act(session, |d| {
                d["kind"] == "declare-attack" && d["target"]["instanceId"] == south
            })?;
            let life =
                |session: &Session| state(session)["players"]["south"]["avatar"]["life"].clone();
            assert_ne!(state(session)["phase"], "defend");
            assert_eq!(life(session), 19);
            act(session, |d| d["cardId"] == "cure")?;
            assert_eq!(life(session), 19);
            pass(session, "spellbook")?;
            let steps: Vec<_> = session
                .legal_actions()
                .unwrap()
                .iter()
                .filter(|action| action.descriptor["unitInstanceId"] == south)
                .filter_map(|action| action.descriptor["to"]["cell"].as_str().map(str::to_owned))
                .collect();
            assert!(steps.iter().any(|cell| cell == "C2"), "{steps:?}");
            assert!(steps.iter().all(|cell| cell != "C3"), "{steps:?}");
            checkpoint(session);
            Some(())
        },
    );
}
