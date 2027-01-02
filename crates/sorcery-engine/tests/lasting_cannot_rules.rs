//! What units and sites can't do, or have done to them, while a card is in the realm. Every
//! definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, minion, pass, play_site, scenario, spell, state, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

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

fn cannot(act: &str, recipients: &Value) -> Value {
    lasting(&json!({"op":"cannot","act":act,"recipients":recipients}))
}

fn nearby(extra: &Value) -> Value {
    common::with(
        json!({"area":"source","relation":"nearby","kind":"minion"}),
        extra,
    )
}

/// Site at C4, South's at C1, then each player's `C3` and `C2`, with North to play.
fn column(session: &mut Session, north: &str) -> Option<()> {
    play_site(session, north, "C4")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C1")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C3")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C2")?;
    Some(())
}

fn moves(session: &Session, id: &Value, cell: &str) -> bool {
    actions(session).iter().any(|d| {
        d["kind"] == "move-and-attack"
            && d["unitInstanceId"] == *id
            && d["path"]
                .as_array()
                .unwrap()
                .last()
                .is_some_and(|end| end["cell"] == cell)
    })
}

fn walk(session: &mut Session, id: &Value, cell: &str) -> Option<()> {
    act(session, |d| {
        d["kind"] == "move-and-attack"
            && d["unitInstanceId"] == *id
            && d["path"]
                .as_array()
                .unwrap()
                .last()
                .is_some_and(|end| end["cell"] == cell)
    })
    .map(|_| ())
}

fn attacks(session: &Session) -> Vec<String> {
    let mut targets: Vec<_> = actions(session)
        .iter()
        .filter(|d| d["kind"] == "declare-attack")
        .map(|d| d["target"]["kind"].as_str().unwrap().to_owned())
        .collect();
    targets.sort_unstable();
    targets
}

/// South attacks C3, where `hart` stands beside a plain minion of North.
#[test]
fn others_near_it_and_sites_near_it_cannot_be_attacked() {
    let hart = minion(&json!({"staticProgram":{"effects":[
        {"op":"cannot","act":"be-attacked","recipients":nearby(&json!({"excludeSource":true}))},
        {"op":"sites-cannot","act":"be-attacked","sites":"near-source"}]}}));
    for (guard, expected) in [
        ("hart", vec!["minion"]),
        ("plain", vec!["minion", "minion", "site"]),
    ] {
        scenario(
            &json!({"hart":hart,"raider":minion(&json!({"charge":true}))}),
            &LAND,
            &["hart", "raider", "plain", "hart", "raider", "plain"],
            |session| {
                column(session, "land")?;
                pass(session, "atlas")?;
                summon(session, guard, "C3", None)?;
                summon(session, "plain", "C3", None)?;
                pass(session, "atlas")?;
                let raider = summon(session, "raider", "C2", None)?;
                walk(session, &raider, "C3")?;
                assert_eq!(attacks(session), expected);
                checkpoint(session);
                Some(())
            },
        );
    }
}

/// The phase after South's `raider` attacks a minion at C3 that a friend could defend.
fn defended(raider: &Value, target: &Value) -> bool {
    let answer = std::cell::Cell::new(false);
    scenario(
        &json!({"raider":raider,"target":target}),
        &LAND,
        &["target", "raider", "plain", "target", "raider", "plain"],
        |session| {
            column(session, "land")?;
            pass(session, "atlas")?;
            let target = summon(session, "target", "C3", None)?;
            summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            let raider = summon(session, "raider", "C2", None)?;
            walk(session, &raider, "C3")?;
            act(session, |d| {
                d["kind"] == "declare-attack" && d["target"]["instanceId"] == target
            })?;
            answer.set(state(session)["phase"] == "defend");
            checkpoint(session);
            Some(())
        },
    );
    answer.get()
}

#[test]
fn nobody_defends_what_it_attacks_or_what_is_near_it() {
    let charge = |extra: &Value| minion(&common::with(json!({"charge":true}), extra));
    assert!(defended(&charge(&json!({})), &minion(&json!({}))));
    assert!(!defended(
        &charge(&json!({"staticProgram":cannot("targets-be-defended", &json!("self"))})),
        &minion(&json!({})),
    ));
    assert!(!defended(
        &charge(&json!({})),
        &minion(&json!({"staticProgram":cannot("be-defended", &json!("self"))})),
    ));
}

#[test]
fn a_lone_defender_leaves_the_fight_and_the_attack_stands() {
    let fear = cannot("defend-alone", &nearby(&json!({"controller":"enemy"})));
    scenario(
        &json!({"raider":minion(&json!({"charge":true,"staticProgram":fear})),
            "friend":minion(&json!({"charge":true}))}),
        &LAND,
        &["raider", "friend", "raider", "friend", "raider", "plain"],
        |session| {
            column(session, "land")?;
            pass(session, "atlas")?;
            let friend = summon(session, "friend", "C4", None)?;
            pass(session, "atlas")?;
            let raider = summon(session, "raider", "C2", None)?;
            walk(session, &raider, "C3")?;
            act(session, |d| {
                d["kind"] == "declare-attack" && d["target"]["kind"] == "site"
            })?;
            act(session, |d| {
                d["kind"] == "defend" && d["unitInstanceId"] == friend
            })?;
            checkpoint(session);
            let (_, events) = act(session, |d| d["kind"] == "close-defend")?;
            assert!(common::event(&events, "defender-removed").is_some());
            assert_eq!(unit(session, &friend)?["tapped"], true);
            assert_eq!(unit(session, &friend)?["damage"], 0);
            let life = &state(session)["players"]["north"]["avatar"]["life"];
            assert_eq!(*life, 19);
            Some(())
        },
    );
}

#[test]
fn nothing_near_it_untaps() {
    for held in [true, false] {
        let recipients = nearby(&json!({"excludeSource":true}));
        let mut cards = json!({"runner":minion(&json!({"charge":true}))});
        cards["giant"] = if held {
            minion(&json!({"staticProgram":cannot("untap", &recipients)}))
        } else {
            minion(&json!({}))
        };
        scenario(
            &cards,
            &LAND,
            &["giant", "runner", "plain", "giant", "runner", "plain"],
            |session| {
                column(session, "land")?;
                pass(session, "atlas")?;
                summon(session, "giant", "C4", None)?;
                let runner = summon(session, "runner", "C4", None)?;
                walk(session, &runner, "C3")?;
                let _ = act(session, |d| d["kind"] == "decline-attack");
                pass(session, "atlas")?;
                pass(session, "atlas")?;
                assert_eq!(unit(session, &runner)?["tapped"] == true, held);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_projectile_passes_what_it_cannot_hit() {
    for hidden in [true, false] {
        let crawler = if hidden {
            minion(&json!({"staticProgram":cannot("be-hit-by-projectiles", &json!("self"))}))
        } else {
            minion(&json!({}))
        };
        scenario(
            &json!({"crawler":crawler,
                "archer":minion(&json!({"charge":true,"ranged":true,"rangedSteps":3}))}),
            &LAND,
            &["crawler", "archer", "plain", "crawler", "archer", "plain"],
            |session| {
                column(session, "land")?;
                pass(session, "atlas")?;
                let crawler = summon(session, "crawler", "C3", None)?;
                let behind = summon(session, "plain", "C4", None)?;
                pass(session, "atlas")?;
                let archer = summon(session, "archer", "C2", None)?;
                let hit = |id: &Value| {
                    actions(session).iter().any(|d| {
                        d["shooterInstanceId"] == archer && d["hit"]["instanceId"] == *id
                            || d["kind"].as_str().unwrap().contains("projectile")
                                && d.to_string().contains(id.as_str().unwrap())
                    })
                };
                assert_eq!(hit(&crawler), !hidden);
                assert_eq!(hit(&behind), hidden);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn enemies_near_it_cannot_walk_away_and_others_can() {
    for (kept, controller) in [(true, "enemy"), (false, "allied")] {
        let maze = cannot("leave", &nearby(&json!({"controller":controller})));
        scenario(
            &json!({"maze":minion(&json!({"staticProgram":maze})),
                "runner":minion(&json!({"charge":true,"movementBonus":2}))}),
            &LAND,
            &["maze", "runner", "maze", "runner", "maze", "plain"],
            |session| {
                column(session, "land")?;
                pass(session, "atlas")?;
                summon(session, "maze", "C4", None)?;
                pass(session, "atlas")?;
                let runner = summon(session, "runner", "C3", None)?;
                assert!(moves(session, &runner, "C4"));
                assert_eq!(moves(session, &runner, "C2"), !kept);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn a_wall_ahead_stops_enemies_on_the_ground_both_ways() {
    let wall = |border: &str| {
        json!({"cardType":"site","elements":["earth"],"staticProgram":lasting(&json!({
            "op":"no-crossing","border":border,"controller":"enemy"}))})
    };
    // North's site C4 faces C3.
    for (border, out) in [("ahead-of-source", false), ("into-source", true)] {
        scenario(
            &json!({"wall":wall(border),
                "runner":minion(&json!({"charge":true})),
                "bird":minion(&json!({"charge":true,"airborne":true}))}),
            &["wall", "land", "wall", "land", "wall", "land"],
            &["runner", "bird", "runner", "bird", "runner", "plain"],
            |session| {
                column(session, "wall")?;
                let runner = summon(session, "runner", "C3", None)?;
                let bird = summon(session, "bird", "C3", None)?;
                let inside = summon(session, "runner", "C4", None)?;
                assert!(!moves(session, &runner, "C4"));
                assert!(moves(session, &runner, "C2"));
                assert!(moves(session, &bird, "C4"));
                assert_eq!(moves(session, &inside, "C3"), out);
                pass(session, "atlas")?;
                let own = summon(session, "runner", "C3", None)?;
                assert!(moves(session, &own, "C4"));
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn minions_near_it_neither_dive_nor_come_up() {
    for held in [true, false] {
        let iceberg = cannot(
            "submerge-or-surface",
            &json!({"area":"sites-near-source","kind":"minion"}),
        );
        let mut berg = json!({"cardType":"site","elements":["water"]});
        if held {
            berg["staticProgram"] = iceberg;
        }
        scenario(
            &json!({"berg":berg,"seal":minion(&json!({"charge":true,"submerge":true}))}),
            &["berg", "berg", "berg", "berg", "berg", "land"],
            &["seal", "seal", "plain", "seal", "seal", "plain"],
            |session| {
                play_site(session, "berg", "C4")?;
                let top = summon(session, "seal", "C4", None)?;
                let below = summon(session, "seal", "C4", Some("underwater"))?;
                let changes = |id: &Value, region: &str| {
                    actions(session).iter().any(|d| {
                        d["kind"] == "move-and-attack"
                            && d["unitInstanceId"] == *id
                            && d["path"][1]["region"] == region
                    })
                };
                assert_eq!(changes(&top, "underwater"), !held);
                assert_eq!(changes(&below, "surface"), !held);
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn magic_neither_targets_nor_harms_the_bearer() {
    let amulet = spell(
        "artifact",
        &json!({"staticProgram":{"effects":[
            {"op":"cannot","act":"be-targeted-by-magic","recipients":"bearer"},
            {"op":"cannot","act":"be-damaged-by-magic","recipients":"bearer"}]}}),
    );
    let bolt = spell(
        "magic",
        &json!({"effectProgram":{"selection":{"kind":"unit","relation":"nearby"},
            "effects":[{"op":"damage","amount":1,"recipients":"target"}]}}),
    );
    let quake = spell(
        "magic",
        &json!({"effectProgram":{"effects":[{"op":"damage","amount":1,"recipients":{"query":
            {"area":{"realm":{"region":"surface"}},"kind":"minion"}}}]}}),
    );
    scenario(
        &json!({"amulet":amulet,"bolt":bolt,"quake":quake}),
        &LAND,
        &["amulet", "bolt", "quake", "plain", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "spellbook")?;
            let bearer = summon(session, "plain", "C4", None)?;
            act(session, |d| {
                d["cardId"] == "amulet" && d.to_string().contains(bearer.as_str().unwrap())
            })?;
            let aimed = |session: &Session| {
                actions(session)
                    .iter()
                    .any(|d| d["cardId"] == "bolt" && d["target"]["instanceId"] == bearer)
            };
            if actions(session).iter().any(|d| d["cardId"] == "bolt") {
                assert!(!aimed(session));
            } else {
                return None;
            }
            act(session, |d| d["cardId"] == "quake")?;
            assert_eq!(unit(session, &bearer)?["damage"], 0);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn acts_that_do_not_fit_their_units_are_refused() {
    for program in [
        cannot("leave", &json!("self")),
        cannot("strike-back", &nearby(&json!({}))),
        cannot("untap", &json!({"area":"source","relation":"nearby"})),
        cannot("dance", &json!("self")),
        lasting(&json!({"op":"no-crossing","border":"into-source"})),
    ] {
        let cards = json!({"odd":minion(&json!({"staticProgram":program}))});
        assert!(
            Session::new(&common::manifest(1, &cards, &LAND, &["odd", "plain"])).is_err(),
            "{program}"
        );
    }
}
