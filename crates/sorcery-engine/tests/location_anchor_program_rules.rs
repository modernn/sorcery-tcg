//! Synthetic location-anchor admission, legal-play and replay proofs.
#[path = "common/turn_programs.rs"]
mod common;

use common::{act, checkpoint, end_turn, minion, opened, state};
use serde_json::{Value, json};
use sorcery_engine::ability::{AbilityProgram, EntryContext};
use sorcery_engine::canonical::{canonical_json, identity_hash};
use sorcery_engine::checkpoint::{create_game_checkpoint, resume_game_checkpoint};
use sorcery_engine::facts::parse_card_definition;
use sorcery_engine::session::Session;

fn program() -> Value {
    json!({"selection":{"kind":"location","relation":"nearby",
        "orNear":{"kind":"minion","controller":"allied","subtype":"Dragon"}},
        "effects":[{"op":"damage","amount":1,"recipients":{"query":{"area":"location"}}}]})
}

fn magic(program: Value) -> Value {
    let mut card = json!({"cardType":"magic","manaCost":0,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}});
    card["effectProgram"] = program;
    card
}

fn cards() -> Value {
    json!({"spell":magic(program()), "ally":minion(&json!({"subtypes":["Dragon"]})),
        "plain":minion(&json!({"subtypes":["Dragon"]}))})
}

fn avatar(session: &Session) -> Value {
    state(session)["players"]["north"]["avatar"]["card"]["instanceId"].clone()
}

fn pass(session: &mut Session) {
    end_turn(session);
    act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
}

fn board(cards: &Value) -> Session {
    board_with_hand(cards, &["spell", "ally", "ally"])
}

fn board_with_hand(cards: &Value, hand: &[&str; 3]) -> Session {
    let mut session = opened(hand, cards);
    for cell in ["C1", "C3", "C2"] {
        pass(&mut session);
        act(&mut session, |d| {
            d["kind"] == "play-site" && d["cell"] == cell
        });
    }
    session
}

fn summon_at(session: &mut Session, card: &str, cell: &str) -> Value {
    act(session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == card && d["cell"] == cell
    })
    .0["cardInstanceId"]
        .clone()
}

fn offered(session: &Session) -> Vec<String> {
    let caster = avatar(session);
    let first = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|a| {
            a.descriptor["kind"] == "cast-magic"
                && a.descriptor["cardId"] == "spell"
                && a.descriptor["casterInstanceId"] == caster
        })
        .unwrap()
        .descriptor["cardInstanceId"]
        .clone();
    session
        .legal_actions()
        .unwrap()
        .into_iter()
        .filter(|a| {
            a.descriptor["kind"] == "cast-magic"
                && a.descriptor["cardInstanceId"] == first
                && a.descriptor["casterInstanceId"] == caster
        })
        .map(|a| {
            assert_eq!(a.descriptor["targetLocation"]["region"], "surface");
            assert!(a.descriptor.get("anchor").is_none());
            a.descriptor["targetLocation"]["cell"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect()
}

fn cast(session: &mut Session, cell: &str) {
    let caster = avatar(session);
    act(session, |d| {
        d["kind"] == "cast-magic"
            && d["cardId"] == "spell"
            && d["casterInstanceId"] == caster
            && d["targetLocation"]["cell"] == cell
    });
}

#[test]
fn caster_only_wrong_subtype_and_enemy_with_right_subtype_add_nothing() {
    let mut fixture = cards();
    fixture["ally"]["subtypes"] = json!(["Beast"]);
    let mut session = board(&fixture);
    summon_at(&mut session, "plain", "C2"); // Enemy with exactly the requested subtype.
    pass(&mut session);
    assert_eq!(offered(&session), ["C3", "C4"]);
    summon_at(&mut session, "ally", "C2");
    assert_eq!(offered(&session), ["C3", "C4"]);
    // The opposing Avatar at C1 also contributes no reach.
    checkpoint(&mut session);
}

#[test]
fn ally_extends_reach_overlapping_caster_and_two_allies_emit_once_in_square_order() {
    let mut session = board(&cards());
    pass(&mut session);
    assert_eq!(offered(&session), ["C3", "C4"]);
    summon_at(&mut session, "ally", "C2");
    assert_eq!(offered(&session), ["C1", "C2", "C3", "C4"]);
    summon_at(&mut session, "ally", "C2");
    assert_eq!(offered(&session), ["C1", "C2", "C3", "C4"]);
    let mut branch = resume_game_checkpoint(&create_game_checkpoint(&session).unwrap()).unwrap();
    for game in [&mut session, &mut branch] {
        cast(game, "C1");
        assert_eq!(state(game)["players"]["south"]["avatar"]["life"], 19);
        assert!(game.verify_replay().unwrap());
    }
    assert_eq!(
        session.replay_value().unwrap(),
        branch.replay_value().unwrap()
    );
}

#[test]
fn token_anchor_and_exclude_caster_combine() {
    let mut fixture = cards();
    fixture["ally"]["subtypes"] = json!([]);
    fixture["ally"]["genesisProgram"] = json!({"effects":[
        {"op":"summon-token","token":"token","count":1,"destination":"source"}]});
    fixture["token"] = minion(&json!({"token":true,"manaCost":null,"subtypes":["Dragon"]}));
    fixture["spell"]["effectProgram"]["effects"][0]["recipients"]["query"]["excludeCaster"] =
        json!(true);
    let mut session = board(&fixture);
    pass(&mut session);
    summon_at(&mut session, "ally", "C2");
    assert_eq!(offered(&session), ["C1", "C2", "C3", "C4"]);
    let body = summon_at(&mut session, "ally", "C4");
    cast(&mut session, "C4");
    assert_eq!(common::unit(&session, &body).unwrap()["damage"], 1);
    assert_eq!(state(&session)["players"]["north"]["avatar"]["life"], 20);
    checkpoint(&mut session);
}

#[test]
fn warded_location_behaves_like_plain_location() {
    for anchored in [false, true] {
        let mut fixture = cards();
        fixture["plain"] = json!({"cardType":"magic","manaCost":0,
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0},"wardNearbyMinionOrSite":true});
        if !anchored {
            fixture["spell"]["effectProgram"]["selection"]
                .as_object_mut()
                .unwrap()
                .remove("orNear");
            fixture["spell"]["effectProgram"]["selection"]["relation"] = json!("anywhere");
        }
        let mut session = board(&fixture);
        act(&mut session, |d| {
            d["kind"] == "cast-magic"
                && d["cardId"] == "plain"
                && d["targetLocation"]["cell"] == "C1"
        });
        pass(&mut session);
        summon_at(&mut session, "ally", "C2");
        cast(&mut session, "C1");
        assert_eq!(state(&session)["players"]["south"]["avatar"]["life"], 20);
        assert!(
            session
                .transcript()
                .last()
                .unwrap()
                .events
                .iter()
                .any(|e| e.event_type == "ward-broken")
        );
        checkpoint(&mut session);
    }
}

#[test]
fn every_non_magic_entry_refuses_or_near() {
    let value = program();
    let typed: AbilityProgram = serde_json::from_value(value.clone()).unwrap();
    typed.admit(EntryContext::Magic).unwrap();
    for entry in [
        EntryContext::Genesis,
        EntryContext::SiteGenesis,
        EntryContext::TurnStart,
        EntryContext::TurnEnd,
        EntryContext::Activated,
        EntryContext::SiteActivated,
        EntryContext::Deathrite,
        EntryContext::SurvivedDamage,
    ] {
        assert!(typed.admit(entry).unwrap_err().contains("orNear"));
    }
    for field in [
        "genesisProgram",
        "atStartOfControllerTurnProgram",
        "atEndOfControllerTurnProgram",
        "deathriteProgram",
        "afterSurvivingDamageProgram",
        "activatedProgram",
        "staticProgram",
        "playProgram",
    ] {
        let entry = if field == "activatedProgram" {
            json!({"cost":[{"cost":"tap"}],"program":value})
        } else {
            value.clone()
        };
        assert!(
            parse_card_definition("body", &minion(&json!({field:entry}))).is_err(),
            "{field}"
        );
        assert!(
            parse_card_definition(
                "site",
                &json!({"cardType":"site","elements":["earth"],field:entry})
            )
            .is_err(),
            "site {field}"
        );
    }
    let avatar = json!({"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false,
        "activatedProgram":{"cost":[{"cost":"tap"}],"program":value}});
    assert!(parse_card_definition("avatar", &avatar).is_err());
}

#[test]
fn strict_filter_shape_and_selection_kinds() {
    let valid = program();
    assert!(parse_card_definition("spell", &magic(valid.clone())).is_ok());
    for filter in [
        json!(null),
        json!([]),
        json!(["minion", "allied", "Dragon"]),
        json!({}),
        json!({"kind":"minion","controller":"allied"}),
        json!({"controller":"allied","subtype":"Dragon"}),
        json!({"kind":"minion","subtype":"Dragon"}),
        json!({"kind":"avatar","controller":"allied","subtype":"Dragon"}),
        json!({"kind":"minion","controller":"enemy","subtype":"Dragon"}),
        json!({"kind":"minion","controller":"any","subtype":"Dragon"}),
        json!({"kind":"minion","controller":"allied","subtype":null}),
        json!({"kind":"minion","controller":"allied","subtype":""}),
        json!({"kind":"minion","controller":"allied","subtype":"Dragon","extra":true}),
    ] {
        let mut p = valid.clone();
        p["selection"]["orNear"] = filter;
        assert!(
            parse_card_definition("spell", &magic(p.clone())).is_err(),
            "{p}"
        );
    }
    for relation in [json!("adjacent"), json!("anywhere"), json!({"measured":2})] {
        let mut p = valid.clone();
        p["selection"]["relation"] = relation;
        assert!(parse_card_definition("spell", &magic(p)).is_err());
    }
    for kind in ["unit", "site"] {
        let mut p = valid.clone();
        p["selection"]["kind"] = json!(kind);
        assert!(parse_card_definition("spell", &magic(p)).is_err());
    }
}

fn manifest(fixture: &Value) -> String {
    common::manifest(1, &["spell", "ally", "ally"], fixture)
}

#[test]
fn missing_subtypes_on_own_opposing_and_token_cards_fail_by_id_legacy_flags_do_not_help() {
    for id in ["ally", "plain", "token"] {
        let mut fixture = cards();
        if id == "token" {
            fixture["ally"]["genesisProgram"] = json!({"effects":[
                {"op":"summon-token","token":"token","count":1,"destination":"source"}]});
            fixture["token"] = minion(&json!({"token":true,"manaCost":null,"subtypes":[]}));
        }
        assert!(Session::new(&manifest(&fixture)).is_ok());
        fixture[id].as_object_mut().unwrap().remove("subtypes");
        for legacy in [false, true] {
            if legacy {
                fixture[id]["undead"] = json!(true);
            }
            let error = Session::new(&manifest(&fixture))
                .expect_err("missing subtypes")
                .to_string();
            assert!(error.contains(id) && error.contains("subtype"), "{error}");
        }
        fixture[id].as_object_mut().unwrap().remove("undead");
        fixture[id]["subtypes"] = json!([]);
        assert!(Session::new(&manifest(&fixture)).is_ok());
    }
}

#[test]
fn absent_or_near_preserves_program_bytes_and_hash() {
    let bytes = r#"{"selection":{"kind":"location","relation":"nearby"},"optionalSelection":false,"effects":[{"op":"damage","recipients":{"query":{"area":"location","kind":null,"controller":"any","excludeSource":false}},"amount":1}]}"#;
    let typed: AbilityProgram = serde_json::from_str(bytes).unwrap();
    assert_eq!(serde_json::to_string(&typed).unwrap(), bytes);
    let before: Value = serde_json::from_str(bytes).unwrap();
    let after = serde_json::to_value(typed).unwrap();
    assert_eq!(
        canonical_json(&before).unwrap(),
        canonical_json(&after).unwrap()
    );
    assert_eq!(
        identity_hash(&before).unwrap(),
        identity_hash(&after).unwrap()
    );
}

#[test]
fn casting_with_a_stolen_caster_reports_control_change_only_for_or_near() {
    for anchored in [false, true] {
        let mut fixture = cards();
        fixture["plain"]["spellcaster"] = json!(true);
        fixture["take"] = json!({"cardType":"magic","manaCost":0,
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0},
            "gainControlOfTargetEnemyMinionUntilStealthLost":true});
        if !anchored {
            fixture["spell"]["effectProgram"]["selection"]
                .as_object_mut()
                .unwrap()
                .remove("orNear");
        }
        let mut session = opened(&["spell", "take", "ally"], &fixture);
        for cell in ["C1", "C3", "C2"] {
            pass(&mut session);
            act(&mut session, |d| {
                d["kind"] == "play-site" && d["cell"] == cell
            });
        }
        let caster = summon_at(&mut session, "plain", "C2");
        pass(&mut session);
        act(&mut session, |d| {
            d["kind"] == "cast-magic"
                && d["cardId"] == "take"
                && d["target"]["instanceId"] == caster
        });
        let predicate = |d: &Value| {
            d["kind"] == "cast-magic"
                && d["cardId"] == "spell"
                && d["casterInstanceId"] == caster
                && d["targetLocation"]["cell"] == "C1"
        };
        if anchored {
            common::unsupported(&mut session, predicate, "changed controller");
        } else {
            act(&mut session, predicate);
            assert_eq!(state(&session)["players"]["south"]["avatar"]["life"], 19);
            checkpoint(&mut session);
        }
    }
}

#[test]
fn silenced_disabled_and_cross_region_allies_through_legal_play() {
    for condition in ["silenced", "disabled", "underground"] {
        let mut fixture = cards();
        match condition {
            "silenced" => {
                fixture["ally"]["spellcaster"] = json!(true);
                fixture["mute"] = json!({"cardType":"magic","manaCost":0,
                    "thresholds":{"air":0,"earth":0,"fire":0,"water":0},
                    "silenceAndTapNearbyMinionThenMayDrawSpell":true});
            }
            "disabled" => fixture["ally"]["disabledUnlessAdjacentAlliedSpellcaster"] = json!(true),
            "underground" => fixture["ally"]["burrowing"] = json!(true),
            _ => unreachable!(),
        }
        let mut session = if condition == "silenced" {
            board_with_hand(&fixture, &["spell", "ally", "mute"])
        } else {
            board(&fixture)
        };
        pass(&mut session);
        let id = act(&mut session, |d| {
            d["kind"] == "summon-minion"
                && d["cardId"] == "ally"
                && d["cell"] == "C2"
                && (if condition == "underground" {
                    d["region"] == "underground"
                } else {
                    d.get("region").is_none()
                })
        })
        .0["cardInstanceId"]
            .clone();
        if condition == "silenced" {
            act(&mut session, |d| {
                d["kind"] == "cast-magic"
                    && d["cardId"] == "mute"
                    && d["casterInstanceId"] == id
                    && d["target"]["instanceId"] == id
            });
        }
        let ally = common::unit(&session, &id).unwrap();
        if condition == "underground" {
            assert_eq!(ally["region"], "underground");
            assert_eq!(offered(&session), ["C3", "C4"]);
        } else {
            let view = session
                .public_view(sorcery_engine::contract::Seat::North)
                .unwrap();
            let visible = view["realm"]["units"]
                .as_array()
                .unwrap()
                .iter()
                .find(|unit| unit["instanceId"] == id)
                .unwrap();
            assert_eq!(visible[condition], true, "{condition}: {visible}");
            assert!(offered(&session).contains(&"C1".to_owned()));
            cast(&mut session, "C1");
            assert_eq!(state(&session)["players"]["south"]["avatar"]["life"], 19);
        }
        checkpoint(&mut session);
    }
}

#[test]
fn large_ally_far_square_reaches_through_legal_play() {
    let mut fixture = cards();
    fixture["ally"]["occupiesSquareArea"] = json!(2);
    let mut session = board(&fixture);
    for cell in ["B3", "B1", "B2", "A1", "A2"] {
        pass(&mut session);
        act(&mut session, |d| {
            d["kind"] == "play-site" && d["cell"] == cell
        });
    }
    pass(&mut session);
    pass(&mut session);
    act(&mut session, |d| {
        d["kind"] == "play-site" && d["cell"] == "A3"
    });
    assert!(!offered(&session).contains(&"C1".to_owned()));
    let id = summon_at(&mut session, "ally", "A2");
    assert_eq!(
        common::unit(&session, &id).unwrap()["occupiedCells"],
        json!(["A2", "A3", "B2", "B3"])
    );
    assert!(offered(&session).contains(&"C1".to_owned()));
    cast(&mut session, "C1");
    assert_eq!(state(&session)["players"]["south"]["avatar"]["life"], 19);
    checkpoint(&mut session);
}

#[test]
fn allied_avatar_is_not_an_extra_anchor_for_a_minion_caster() {
    let mut fixture = cards();
    fixture["ally"]["spellcaster"] = json!(true);
    fixture["ally"]["subtypes"] = json!([]);
    let mut session = board(&fixture);
    pass(&mut session);
    let caster = summon_at(&mut session, "ally", "C1");
    let choices: Vec<_> = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .filter(|a| {
            a.descriptor["kind"] == "cast-magic"
                && a.descriptor["cardId"] == "spell"
                && a.descriptor["casterInstanceId"] == caster
        })
        .collect();
    assert!(!choices.is_empty());
    assert!(
        choices
            .iter()
            .all(|a| a.descriptor["targetLocation"]["cell"] == "C1"
                || a.descriptor["targetLocation"]["cell"] == "C2")
    );
    checkpoint(&mut session);
}
