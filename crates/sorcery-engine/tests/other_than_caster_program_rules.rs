//! Synthetic proofs for excluding a Magic's recorded casting unit from shared queries.

#[path = "common/turn_programs.rs"]
mod common;

use common::{act, checkpoint, minion, opened, state, summon, unit};
use serde_json::{Value, json};
use sorcery_engine::ability::{AbilityProgram, EntryContext};
use sorcery_engine::canonical::{canonical_json, identity_hash};
use sorcery_engine::checkpoint::{create_game_checkpoint, resume_game_checkpoint};
use sorcery_engine::facts::parse_card_definition;
use sorcery_engine::session::Session;

fn magic(program: Value) -> Value {
    let mut card = json!({"cardType":"magic","manaCost":0,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}});
    card["effectProgram"] = program;
    card
}

fn query(area: Value) -> Value {
    let mut query = json!({"excludeCaster":true});
    query["area"] = area;
    query
}

fn damage(recipients: Value, amount: Value) -> Value {
    let mut effect = json!({"op":"damage"});
    effect["recipients"] = recipients;
    effect["amount"] = amount;
    effect
}

fn area_program(exclude: bool) -> Value {
    let mut cohort = query(json!("location"));
    if !exclude {
        cohort.as_object_mut().unwrap().remove("excludeCaster");
    }
    json!({"selection":{"kind":"location","relation":"anywhere"},
        "effects":[damage(json!({"query":cohort}), json!(1))]})
}

fn avatar(session: &Session) -> Value {
    state(session)["players"]["north"]["avatar"]["card"]["instanceId"].clone()
}

fn cast(session: &mut Session, caster: &Value, cell: Option<&str>) {
    act(session, |d| {
        d["kind"] == "cast-magic"
            && d["cardId"] == "spell"
            && d["casterInstanceId"] == *caster
            && cell.is_none_or(|cell| d["targetLocation"]["cell"] == cell)
    });
}

#[test]
fn avatar_is_spared_by_identity_and_the_default_still_hits_it() {
    for exclude in [false, true] {
        let mut session = opened(
            &["spell", "body", "body"],
            &json!({"spell":magic(area_program(exclude)),"body":minion(&json!({}))}),
        );
        let first = summon(&mut session, "body");
        let second = summon(&mut session, "body");
        let caster = avatar(&session);
        cast(&mut session, &caster, Some("C4"));
        assert_eq!(
            state(&session)["players"]["north"]["avatar"]["life"],
            if exclude { 20 } else { 19 }
        );
        for id in [first, second] {
            assert_eq!(unit(&session, &id).unwrap()["damage"], 1);
        }
        checkpoint(&mut session);
    }
}

#[test]
fn minion_caster_is_spared_but_another_copy_on_its_square_is_hit() {
    for ward in [false, true] {
        let mut session = opened(
            &["spell", "caster", "caster"],
            &json!({"spell":magic(area_program(true)),
                "caster":minion(&json!({"spellcaster":true,"stealth":true,"ward":ward,"lanceCount":2}))}),
        );
        let caster = summon(&mut session, "caster");
        let other = summon(&mut session, "caster");
        cast(&mut session, &caster, Some("C4"));
        let caster = unit(&session, &caster).unwrap();
        let other = unit(&session, &other).unwrap();
        assert_eq!(caster["damage"], 0);
        assert_eq!(caster["stealthed"], false);
        assert_eq!(caster["warded"], ward);
        assert_eq!(caster["carriedLanceCount"], 2);
        assert_eq!(other["damage"], u8::from(!ward));
        assert_eq!(other["stealthed"], true);
        assert_eq!(other["warded"], false);
        assert_eq!(other["carriedLanceCount"], 2);
        assert_eq!(state(&session)["players"]["north"]["avatar"]["life"], 19);
        checkpoint(&mut session);
    }
}

#[test]
fn caster_outside_the_area_changes_nothing() {
    let mut results = Vec::new();
    for exclude in [false, true] {
        let mut session = opened(
            &["spell", "body", "body"],
            &json!({"spell":magic(area_program(exclude)),"body":minion(&json!({}))}),
        );
        common::end_turn(&mut session);
        act(&mut session, |d| {
            d["kind"] == "draw" && d["zone"] == "atlas"
        });
        act(&mut session, |d| {
            d["kind"] == "play-site" && d["cell"] == "C1"
        });
        common::end_turn(&mut session);
        act(&mut session, |d| {
            d["kind"] == "draw" && d["zone"] == "atlas"
        });
        let body = act(&mut session, |d| {
            d["kind"] == "summon-minion" && d["cardId"] == "body" && d["cell"] == "C1"
        })
        .0["cardInstanceId"]
            .clone();
        let caster = avatar(&session);
        cast(&mut session, &caster, Some("C1"));
        results.push((
            unit(&session, &body).unwrap()["damage"].clone(),
            state(&session)["players"]["north"]["avatar"]["life"].clone(),
        ));
        checkpoint(&mut session);
    }
    assert_eq!(results, vec![(json!(1), json!(20)); 2]);
}

#[test]
fn binding_count_and_condition_share_the_filter_across_a_checkpointed_choice() {
    let cohort = query(json!({"realm":{}}));
    let program = json!({"effects":[
        {"op":"bind-unit-set","id":1,"query":cohort},
        {"op":"draw-card"},
        {"op":"if","condition":{"exists":{"atLeast":3,"query":cohort}},"then":1},
        damage(json!({"bound":1}), json!(9)),
        damage(json!({"bound":1}), json!({"count":cohort}))
    ]});
    let mut session = opened(
        &["spell", "body", "body"],
        &json!({"spell":magic(program),"body":minion(&json!({"defense":9}))}),
    );
    let body = summon(&mut session, "body");
    let caster = avatar(&session);
    cast(&mut session, &caster, None);
    let mut resumed = resume_game_checkpoint(&create_game_checkpoint(&session).unwrap()).unwrap();
    for branch in [&mut session, &mut resumed] {
        act(branch, |d| {
            d["kind"] == "choose-ability-draw" && d["zone"] == "atlas"
        });
        assert_eq!(unit(branch, &body).unwrap()["damage"], 2);
        assert_eq!(state(branch)["players"]["north"]["avatar"]["life"], 20);
        assert_eq!(state(branch)["players"]["south"]["avatar"]["life"], 18);
        assert!(branch.verify_replay().unwrap());
    }
    assert_eq!(
        canonical_json(&session.replay_value().unwrap()).unwrap(),
        canonical_json(&resumed.replay_value().unwrap()).unwrap()
    );
}

#[test]
fn started_query_survives_caster_death_and_a_deathrite_pause() {
    let program = json!({"selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},"effects":[
        {"op":"destroy","recipients":"target"},
        damage(json!({"query":query(json!({"realm":{}}))}), json!(1))
    ]});
    let mut session = opened(
        &["spell", "caster", "body"],
        &json!({"spell":magic(program),"body":minion(&json!({})),
            "caster":minion(&json!({"spellcaster":true,"deathriteProgram":{"effects":[{"op":"draw-card"}]}}))}),
    );
    let caster = summon(&mut session, "caster");
    let body = summon(&mut session, "body");
    act(&mut session, |d| {
        d["kind"] == "cast-magic"
            && d["cardId"] == "spell"
            && d["casterInstanceId"] == caster
            && d["target"]["instanceId"] == caster
    });
    checkpoint(&mut session);
    act(&mut session, |d| {
        d["kind"] == "choose-ability-draw" && d["zone"] == "atlas"
    });
    assert!(unit(&session, &caster).is_none());
    assert_eq!(unit(&session, &body).unwrap()["damage"], 1);
    assert_eq!(state(&session)["players"]["north"]["avatar"]["life"], 19);
    checkpoint(&mut session);
}

fn placements(cohort: &Value) -> Vec<Value> {
    let mut programs = vec![
        json!({"effects":[damage(json!({"query":cohort}), json!(1))]}),
        json!({"effects":[{"op":"bind-unit-set","id":0,"query":cohort},damage(json!({"bound":0}), json!(1))]}),
        json!({"effects":[damage(json!({"query":{"area":{"realm":{}}}}), json!({"count":cohort}))]}),
        json!({"effects":[{"op":"if","condition":{"exists":{"atLeast":1,"query":cohort}},"then":1},{"op":"draw-card"}]}),
    ];
    for op in [
        "untap",
        "tap",
        "skip-next-untap",
        "banish",
        "destroy",
        "give-stealth",
        "disable",
        "grant",
    ] {
        let mut cohort = cohort.clone();
        cohort["kind"] = json!("minion");
        let mut effect = json!({"op":op,"recipients":{"query":cohort}});
        if op == "disable" || op == "grant" {
            effect["duration"] = json!("until-your-next-turn");
        }
        if op == "grant" {
            effect["modifier"] = json!("power");
            effect["amount"] = json!(1);
        }
        programs.push(json!({"effects":[effect]}));
    }
    let mut minions = cohort.clone();
    minions["kind"] = json!("minion");
    programs
        .push(json!({"effects":[{"op":"heal-units","amount":1,"recipients":{"query":minions}}]}));
    programs.push(
        json!({"effects":[{"op":"choose-unit","kind":"minion","relation":"anywhere"},
        {"op":"strike","striker":"chosen","recipients":{"query":minions}}]}),
    );
    programs
}

#[test]
fn every_non_magic_entry_refuses_caster_queries_in_every_position() {
    for program in placements(&query(json!({"realm":{}}))) {
        assert!(parse_card_definition("spell", &magic(program.clone())).is_ok());
        let avatar = json!({"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false,
            "activatedProgram":{"cost":[{"cost":"tap"}],"program":program}});
        let error = parse_card_definition("avatar", &avatar)
            .unwrap_err()
            .to_string();
        assert!(error.contains("excludeCaster"), "{error}");
        for field in [
            "genesisProgram",
            "deathriteProgram",
            "atStartOfControllerTurnProgram",
            "atEndOfControllerTurnProgram",
            "activatedProgram",
        ] {
            let value = if field == "activatedProgram" {
                json!({"cost":[{"cost":"tap"}],"program":program})
            } else {
                program.clone()
            };
            let error = parse_card_definition("body", &minion(&json!({field:value})))
                .unwrap_err()
                .to_string();
            assert!(error.contains("excludeCaster"), "{field}: {error}");
            let mut artifact = magic(program.clone());
            artifact["cardType"] = json!("artifact");
            artifact.as_object_mut().unwrap().remove("effectProgram");
            artifact[field] = value;
            assert!(
                parse_card_definition("object", &artifact).is_err(),
                "{field}"
            );
        }
    }
    for effect in [
        json!({"op":"mod-power","amount":1,"recipients":query(json!({"realm":{}}))}),
        json!({"op":"mod-power","amount":1,"recipients":"self","per":{"count":query(json!({"realm":{}}))}}),
        json!({"op":"grant-keyword","keyword":"airborne","recipients":{"area":{"realm":{}},"kind":"minion","excludeCaster":true}}),
    ] {
        let error = parse_card_definition(
            "body",
            &minion(&json!({"staticProgram":{"effects":[effect]}})),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("excludeCaster"), "{error}");
    }
}

#[test]
fn strict_fields_words_booleans_and_meaningless_combinations_are_refused() {
    for value in [
        json!(null),
        json!(0),
        json!(1),
        json!("true"),
        json!([]),
        json!({}),
    ] {
        let mut cohort = query(json!({"realm":{}}));
        cohort["excludeCaster"] = value;
        for program in placements(&cohort) {
            assert!(parse_card_definition("spell", &magic(program)).is_err());
        }
    }
    for extra in [
        json!({"excludeSource":true}),
        json!({"otherThanCaster":true}),
    ] {
        let mut cohort = query(json!({"realm":{}}));
        cohort
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        for program in placements(&cohort) {
            assert!(
                parse_card_definition("spell", &magic(program.clone())).is_err(),
                "{program}"
            );
        }
    }
    for value in [json!(true), json!(false)] {
        let program =
            json!({"effects":[{"op":"choose-unit","relation":"anywhere","excludeCaster":value}]});
        assert!(parse_card_definition("spell", &magic(program)).is_err());
    }
}

#[test]
fn false_and_absent_preserve_program_bytes_and_hashes() {
    fn set_false(value: &mut Value) {
        if let Some(object) = value.as_object_mut() {
            if object.contains_key("area") {
                object.insert("excludeCaster".to_owned(), json!(false));
            }
            for value in object.values_mut() {
                set_false(value);
            }
        } else if let Some(array) = value.as_array_mut() {
            for value in array {
                set_false(value);
            }
        }
    }

    for mut program in placements(
        &json!({"area":{"realm":{}},"kind":null,"controller":"any","excludeSource":false}),
    ) {
        // Compare canonical typed output before and after explicitly supplying the new default.
        let before: AbilityProgram = serde_json::from_value(program.clone()).unwrap();
        let before = serde_json::to_value(before).unwrap();
        set_false(&mut program);
        let after: AbilityProgram = serde_json::from_value(program).unwrap();
        let after = serde_json::to_value(after).unwrap();
        assert_eq!(
            canonical_json(&before).unwrap(),
            canonical_json(&after).unwrap()
        );
        assert_eq!(
            identity_hash(&before).unwrap(),
            identity_hash(&after).unwrap()
        );
        assert!(!canonical_json(&after).unwrap().contains("excludeCaster"));
    }
}

#[test]
fn unit_counted_life_loss_remains_refused_with_caster_exclusion() {
    let program = json!({"effects":[{"op":"lose-life","who":"controller",
        "amount":{"count":query(json!({"realm":{}}))}}]});
    let error = parse_card_definition("spell", &magic(program))
        .unwrap_err()
        .to_string();
    assert!(error.contains("cannot count units"), "{error}");
}

#[test]
fn admission_and_structural_checks_share_all_typed_cohort_positions() {
    let cohort = query(json!({"realm":{}}));
    let mut programs = placements(&cohort);
    // These quantities are typed, but execution still refuses counted life loss/projectiles.
    programs
        .push(json!({"effects":[{"op":"lose-life","who":"controller","amount":{"count":cohort}}]}));
    programs.push(json!({"effects":[{"op":"choose-direction"},{"op":"projectile","amount":{"count":cohort}}]}));
    for value in programs {
        let program: AbilityProgram = serde_json::from_value(value.clone()).unwrap();
        assert!(program.admit(EntryContext::Magic).is_ok(), "{value}");
        for entry in [
            EntryContext::Genesis,
            EntryContext::TurnStart,
            EntryContext::TurnEnd,
            EntryContext::Activated,
            EntryContext::Deathrite,
        ] {
            assert!(
                program.admit(entry).unwrap_err().contains("excludeCaster"),
                "{value}"
            );
        }
        let combined = value.to_string().replace(
            "\"excludeCaster\":true",
            "\"excludeCaster\":true,\"excludeSource\":true",
        );
        let combined: AbilityProgram = serde_json::from_str(&combined).unwrap();
        assert!(combined.validate().unwrap_err().contains("cannot combine"));
        assert!(combined.excludes_source());
    }
}

#[test]
fn newer_amounts_refuse_caster_flags_in_non_cohort_positions() {
    for flag in [json!(false), json!(true), json!(null), json!("true")] {
        for amount in [
            json!({"banishedThreshold":"earth","excludeCaster":flag}),
            json!({"sites":{"area":"realm","controller":"any","excludeCaster":flag}}),
        ] {
            for op in ["damage", "lose-life", "projectile"] {
                let mut effect = json!({"op":op,"amount":amount});
                if op == "damage" {
                    effect["recipients"] = json!({"query":{"area":{"realm":{}}}});
                }
                if op == "lose-life" {
                    effect["who"] = json!("controller");
                }
                let program = json!({"effects":[{"op":"choose-direction"},effect]});
                assert!(parse_card_definition("spell", &magic(program.clone())).is_err());
                for card in [
                    minion(&json!({})),
                    json!({"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false}),
                ] {
                    let mut card = card;
                    card["activatedProgram"] = json!({"cost":[{"cost":"banish-dead","kind":"minion","element":"earth"}],"program":program});
                    assert!(parse_card_definition("unit", &card).is_err());
                }
            }
        }
    }
}

#[test]
fn paid_damage_still_checks_recipient_cohorts_for_minion_and_avatar_activations() {
    for exclude in [false, true] {
        let program = json!({"effects":[{"op":"damage","amount":{"banishedThreshold":"earth"},
            "recipients":{"query":{"area":{"realm":{}},"excludeCaster":exclude}}}]});
        for mut card in [
            minion(&json!({})),
            json!({"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false}),
        ] {
            card["activatedProgram"] = json!({"cost":[{"cost":"banish-dead","kind":"minion","element":"earth"}],"program":program});
            assert_eq!(parse_card_definition("unit", &card).is_ok(), !exclude);
        }
    }
}

#[test]
fn static_positions_enforce_strict_boolean_and_accept_the_false_default() {
    for flag in [
        json!(false),
        json!(true),
        json!(null),
        json!(0),
        json!("true"),
        json!([]),
        json!({}),
    ] {
        let cohort = json!({"area":{"realm":{}},"kind":"minion","excludeCaster":flag});
        for effect in [
            json!({"op":"mod-power","amount":1,"recipients":cohort}),
            json!({"op":"mod-power","amount":1,"recipients":"self","per":{"count":cohort}}),
            json!({"op":"grant-keyword","keyword":"airborne","recipients":cohort}),
        ] {
            assert_eq!(
                parse_card_definition(
                    "body",
                    &minion(&json!({"staticProgram":{"effects":[effect]}}))
                )
                .is_ok(),
                flag == json!(false)
            );
        }
    }
}

#[test]
fn counted_projectiles_remain_refused_in_every_entry() {
    for flag in [json!(false), json!(true), json!(null), json!("true")] {
        let program = json!({"effects":[{"op":"choose-direction"},{"op":"projectile",
            "amount":{"count":{"area":{"realm":{}},"excludeCaster":flag}}}]});
        assert!(parse_card_definition("spell", &magic(program.clone())).is_err());
        for field in [
            "genesisProgram",
            "deathriteProgram",
            "atStartOfControllerTurnProgram",
            "atEndOfControllerTurnProgram",
            "activatedProgram",
        ] {
            let value = if field == "activatedProgram" {
                json!({"cost":[{"cost":"tap"}],"program":program})
            } else {
                program.clone()
            };
            assert!(parse_card_definition("body", &minion(&json!({field:value}))).is_err());
        }
        let avatar = json!({"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false,
            "activatedProgram":{"cost":[{"cost":"tap"}],"program":program}});
        assert!(parse_card_definition("avatar", &avatar).is_err());
    }
}
