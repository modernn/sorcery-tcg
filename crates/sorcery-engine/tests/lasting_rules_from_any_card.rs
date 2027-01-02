//! Continuous effects written on sites, artifacts, avatars and Auras. Every definition is
//! synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, avatar, checkpoint, minion, pass, play_site, scenario, spell, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::contract::Seat;
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn view(session: &Session) -> Value {
    session.public_view(Seat::North).unwrap()
}

fn power(session: &Session, id: &Value) -> [u64; 2] {
    let view = view(session);
    let unit = view["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["instanceId"] == *id)
        .unwrap();
    [&unit["attack"], &unit["defense"]].map(|value| value.as_u64().unwrap())
}

fn actions(session: &Session) -> Vec<Value> {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .map(|action| action.descriptor.clone())
        .collect()
}

fn lasting(effect: &Value) -> Value {
    json!({"effects":[effect]})
}

fn site(effect: &Value) -> Value {
    json!({"cardType":"site","elements":["earth"],"staticProgram":lasting(effect)})
}

fn types() -> Value {
    json!({
        "ghoul":minion(&json!({"attack":2,"subtypes":["Undead"]})),
        "knight":minion(&json!({"attack":2,"subtypes":["Mortal"]})),
        "plain":minion(&json!({"subtypes":["Beast"]})),
    })
}

/// North's `place` at C4 with a ghoul and a knight on it, and a second ghoul at C3.
fn ground(effect: &Value, powers: [[u64; 2]; 3]) {
    let cards = common::with(types(), &json!({"place":site(effect)}));
    scenario(
        &cards,
        &["place", "land", "place", "land", "place", "land"],
        &["ghoul", "knight", "ghoul", "ghoul", "knight", "plain"],
        |session| {
            play_site(session, "place", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            let here = summon(session, "ghoul", "C4", None)?;
            let knight = summon(session, "knight", "C4", None)?;
            let away = summon(session, "ghoul", "C3", None)?;
            assert_eq!([&here, &knight, &away].map(|id| power(session, id)), powers);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_site_strengthens_or_empties_one_type_on_it() {
    let here = json!({"area":"source","relation":"source-site","kind":"minion","subtype":"Evil"});
    ground(
        &json!({"op":"mod-power","amount":1,"recipients":here}),
        [[3, 4], [2, 3], [2, 3]],
    );
    ground(
        &json!({"op":"no-power","recipients":here}),
        [[0, 0], [2, 3], [2, 3]],
    );
}

#[test]
fn a_site_lets_minions_near_it_dig_from_the_moment_they_are_summoned() {
    for while_summoned in [true, false] {
        let mut effect = json!({"op":"grant-keyword","keyword":"burrowing",
            "recipients":{"area":"sites-near-source","kind":"minion","subtype":"Evil"}});
        if while_summoned {
            effect["whileSummoned"] = json!(true);
        }
        let cards = common::with(types(), &json!({"mouth":site(&effect)}));
        scenario(
            &cards,
            &["mouth", "land", "mouth", "land", "mouth", "land"],
            &["ghoul", "knight", "ghoul", "ghoul", "knight", "plain"],
            |session| {
                play_site(session, "mouth", "C4")?;
                let offered = |card: &str| {
                    actions(session).iter().any(|d| {
                        d["cardId"] == card && d["region"] == "underground" && d["cell"] == "C4"
                    })
                };
                let holds = |card: &str| actions(session).iter().any(|d| d["cardId"] == card);
                if !holds("ghoul") || !holds("knight") {
                    return None;
                }
                assert_eq!(offered("ghoul"), while_summoned);
                assert!(!offered("knight"));
                let id = if while_summoned {
                    summon(session, "ghoul", "C4", Some("underground"))?
                } else {
                    summon(session, "ghoul", "C4", None)?
                };
                assert!(unit(session, &id).is_some());
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                pass(session, "atlas")?;
                assert!(unit(session, &id).is_some());
                checkpoint(session);
                // It may now use the keyword.
                assert!(actions(session).iter().any(|d| {
                    d["unitInstanceId"] == id
                        || d["sourceInstanceId"] == id
                        || d.to_string().contains(id.as_str().unwrap())
                            && d.to_string().contains("nderground")
                }));
                Some(())
            },
        );
    }
}

#[test]
fn an_avatar_counts_sites_around_it_for_its_power() {
    let cards = json!({"avatar":avatar(&json!({"staticProgram":lasting(&json!({
        "op":"mod-power","amount":1,"recipients":"self",
        "per":{"sourceSites":{"relation":"nearby","element":"earth"}}}))})),
        "sea":{"cardType":"site","elements":["water"]}});
    scenario(
        &cards,
        &["land", "sea", "land", "sea", "land", "sea"],
        &["plain"; 6],
        |session| {
            let attack =
                |session: &Session| view(session)["players"]["north"]["avatar"]["attack"].as_u64();
            assert_eq!(
                attack(session),
                Some(1),
                "{}",
                view(session)["players"]["north"]["avatar"]
            );
            play_site(session, "land", "C4")?;
            assert_eq!(attack(session), Some(2));
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "sea", "C3")?;
            assert_eq!(attack(session), Some(2));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_bearer_shoots_and_runs_farther() {
    let cards = json!({
        "boots":spell("artifact", &json!({"staticProgram":{"effects":[
            {"op":"mod-movement","amount":7,"recipients":"bearer"},
            {"op":"grant-ranged","steps":3,"recipients":"bearer"}]}})),
        "scout":minion(&json!({})),
    });
    scenario(
        &cards,
        &LAND,
        &["boots", "scout", "boots", "scout", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let scout = summon(session, "scout", "C4", None)?;
            act(session, |d| {
                d["kind"] == "cast-artifact"
                    && d["cardId"] == "boots"
                    && d.to_string().contains(scout.as_str().unwrap())
            })?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C3")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C2")?;
            pass(session, "atlas")?;
            let mine: Vec<_> = actions(session)
                .into_iter()
                .filter(|d| d.to_string().contains(scout.as_str().unwrap()))
                .collect();
            assert!(
                mine.iter().any(|d| d["kind"] == "move-and-attack"
                    && d["path"].to_string().contains("C1")),
                "{mine:?}"
            );
            assert!(mine.iter().any(|d| d["kind"].to_string().contains("shoot")
                || d["kind"].to_string().contains("ranged")));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_minion_counts_wards_or_empty_squares() {
    let counting = |per: &Value| {
        minion(&json!({"attack":0,"defense":1,"staticProgram":lasting(
            &json!({"op":"mod-power","amount":2,"recipients":"self","per":per}))}))
    };
    let cards = json!({
        "faith":counting(&json!({"wards":"realm"})),
        "crab":counting(&json!({"voids":"source-row"})),
        "well":{"cardType":"site","elements":["water"],"ward":true},
    });
    scenario(
        &cards,
        &["well", "well", "well", "well", "well", "land"],
        &["faith", "crab", "faith", "crab", "plain", "plain"],
        |session| {
            play_site(session, "well", "C4")?;
            let faith = summon(session, "faith", "C4", None)?;
            let crab = summon(session, "crab", "C4", None)?;
            assert_eq!(power(session, &faith), [2, 3]);
            assert_eq!(power(session, &crab), [8, 9]);
            pass(session, "atlas")?;
            play_site(session, "well", "C1")?;
            assert_eq!(power(session, &faith), [4, 5]);
            assert_eq!(power(session, &crab), [8, 9]);
            pass(session, "atlas")?;
            play_site(session, "well", "D4")?;
            assert_eq!(power(session, &crab), [6, 7]);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn an_aura_makes_minions_spellcasters() {
    let cards = json!({
        "ring":spell("aura", &json!({"staticProgram":lasting(&json!({
            "op":"grant-keyword","keyword":"spellcaster",
            "recipients":{"area":"source","relation":"here","kind":"minion"}}))})),
        "zap":spell("magic", &json!({"effectProgram":{"effects":[
            {"op":"draw-card","count":1}]}})),
    });
    scenario(
        &cards,
        &LAND,
        &["ring", "zap", "plain", "ring", "zap", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let caster = summon(session, "plain", "C4", None)?;
            let casts = |session: &Session| {
                actions(session)
                    .iter()
                    .filter(|d| d["cardId"] == "zap")
                    .any(|d| d.to_string().contains(caster.as_str().unwrap()))
            };
            if !actions(session).iter().any(|d| d["cardId"] == "zap") {
                return None;
            }
            assert!(!casts(session));
            act(session, |d| {
                d["kind"] == "cast-aura" && d.to_string().contains("C4")
            })?;
            assert!(casts(session));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn what_a_card_cannot_be_the_source_of_is_refused() {
    let any = json!({"area":"source","relation":"nearby","kind":"minion"});
    for (kind, effect) in [
        (
            "site",
            json!({"op":"mod-power","amount":1,"recipients":"self"}),
        ),
        (
            "site",
            json!({"op":"mod-power","amount":1,"recipients":"bearer"}),
        ),
        (
            "site",
            json!({"op":"cannot","act":"strike-back","recipients":"self"}),
        ),
        (
            "minion",
            json!({"op":"grant-keyword","keyword":"spellcaster","recipients":any}),
        ),
        (
            "minion",
            json!({"op":"grant-keyword","keyword":"burrowing","whileSummoned":true,
            "recipients":any}),
        ),
        (
            "artifact",
            json!({"op":"mod-power","amount":1,
            "recipients":{"area":"source","relation":"nearby","controller":"allied"}}),
        ),
        (
            "artifact",
            json!({"op":"grant-ranged","steps":0,"recipients":"bearer"}),
        ),
    ] {
        let card = match kind {
            "site" => site(&effect),
            "minion" => minion(&json!({"staticProgram":lasting(&effect)})),
            _ => spell(kind, &json!({"staticProgram":lasting(&effect)})),
        };
        let cards = json!({"odd":card});
        let manifest = if kind == "site" {
            common::manifest(1, &cards, &["odd", "land"], &["plain"])
        } else {
            common::manifest(1, &cards, &LAND, &["odd", "plain"])
        };
        assert!(Session::new(&manifest).is_err(), "{kind} {effect}");
    }
}
