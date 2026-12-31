//! Synthetic admission and identity checks for a reserved site filter.
use serde_json::{Value, json};
use sorcery_engine::ability::{AbilityProgram, SiteDestinationQuery, StaticProgram};
use sorcery_engine::canonical::{canonical_json, identity_hash};
use sorcery_engine::facts::parse_card_definition;
use sorcery_engine::game::Game;
use sorcery_engine::synthetic::selfplay_manifest_with;

fn effects(query: &Value) -> Vec<Value> {
    let mut effects = Vec::new();
    for op in ["summon-token", "conjure-token"] {
        for destination in ["choose-site", "each-site"] {
            effects.push(json!({"op":op,"token":"synthetic-token","count":1,
                "destination":{destination:query}}));
        }
    }
    effects.extend([
        json!({"op":"damage","amount":{"sites":query},"recipients":{"query":{"area":"source"}}}),
        json!({"op":"lose-life","amount":{"sites":query},"who":"controller"}),
        json!({"op":"projectile","amount":{"sites":query}}),
    ]);
    effects
}

fn minion() -> Value {
    json!({"cardType":"minion","attack":1,"defense":2,"manaCost":0,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}})
}

fn cards(program: &Value) -> Vec<Value> {
    let mut result = Vec::new();
    let mut magic = minion();
    magic.as_object_mut().unwrap().remove("attack");
    magic.as_object_mut().unwrap().remove("defense");
    magic["cardType"] = json!("magic");
    magic["effectProgram"] = program.clone();
    result.push(magic);
    for field in [
        "genesisProgram",
        "atStartOfControllerTurnProgram",
        "atEndOfControllerTurnProgram",
        "deathriteProgram",
        "afterSurvivingDamageProgram",
        "activatedProgram",
    ] {
        let mut card = minion();
        card[field] = if field == "activatedProgram" {
            json!({"cost":[{"cost":"tap"}],"program":program})
        } else {
            program.clone()
        };
        result.push(card);
    }
    result.extend([
        json!({"cardType":"site","elements":["earth"],"genesisProgram":program}),
        json!({"cardType":"site","elements":["earth"],"activatedProgram":{
            "cost":[],"limit":"once-per-turn","program":program}}),
        json!({"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false,
            "activatedProgram":{"cost":[{"cost":"tap"}],"program":program}}),
    ]);
    result
}

#[test]
fn every_query_consumer_refuses_water_in_every_entry() {
    for area in ["realm", "near-controller-avatar", "near-source"] {
        let query = json!({"area":area,"controller":"any","adjacentTo":"water"});
        for effect in effects(&query) {
            let program = json!({"effects":[effect]});
            let typed: AbilityProgram = serde_json::from_value(program.clone()).unwrap();
            assert!(
                typed.validate().unwrap_err().contains("adjacentTo"),
                "{program}"
            );
            for card in cards(&program) {
                assert!(parse_card_definition("synthetic", &card).is_err(), "{card}");
            }
        }
        let program = json!({"effects":[{"op":"mod-power","recipients":"self","amount":1,
            "per":{"sites":query}}]});
        let typed: StaticProgram = serde_json::from_value(program.clone()).unwrap();
        assert!(typed.validate().unwrap_err().contains("adjacentTo"));
        let mut card = minion();
        card["staticProgram"] = program;
        assert!(parse_card_definition("synthetic", &card).is_err());
    }
}

#[test]
fn wrong_words_types_and_unknown_fields_refuse_at_load() {
    let mut queries = vec![json!({"area":"realm","controller":"any","unknown":true})];
    for value in [
        json!("land"),
        json!("Water"),
        json!(""),
        Value::Null,
        json!([]),
        json!(["water"]),
        json!({}),
        json!({"water":null}),
        json!(true),
        json!(1),
    ] {
        queries.push(json!({"area":"realm","controller":"any","adjacentTo":value}));
    }
    for query in queries {
        assert!(
            serde_json::from_value::<SiteDestinationQuery>(query.clone()).is_err(),
            "{query}"
        );
        for effect in effects(&query) {
            for card in cards(&json!({"effects":[effect]})) {
                assert!(parse_card_definition("synthetic", &card).is_err(), "{card}");
            }
        }
        let mut card = minion();
        card["staticProgram"] = json!({"effects":[{"op":"mod-power","recipients":"self",
            "amount":1,"per":{"sites":query}}]});
        assert!(parse_card_definition("synthetic", &card).is_err());
    }
}

#[test]
fn omitted_filter_preserves_query_program_and_manifest_bytes_and_hashes() {
    for area in ["realm", "near-controller-avatar", "near-source"] {
        for controller in ["any", "allied", "enemy"] {
            let bytes = format!(r#"{{"area":"{area}","controller":"{controller}"}}"#);
            let typed: SiteDestinationQuery = serde_json::from_str(&bytes).unwrap();
            assert!(typed.adjacent_to.is_none());
            assert_eq!(serde_json::to_string(&typed).unwrap(), bytes);
            let before: Value = serde_json::from_str(&bytes).unwrap();
            let after = serde_json::to_value(typed).unwrap();
            assert_eq!(
                identity_hash(&before).unwrap(),
                identity_hash(&after).unwrap()
            );
        }
    }
    let program = json!({"selection":null,"optionalSelection":false,"effects":[{
        "op":"lose-life","who":"controller","amount":{"sites":{"area":"realm","controller":"any"}}}]});
    let typed: AbilityProgram = serde_json::from_value(program.clone()).unwrap();
    typed.validate().unwrap();
    let round_trip = serde_json::to_value(typed).unwrap();
    assert_eq!(
        canonical_json(&program).unwrap(),
        canonical_json(&round_trip).unwrap()
    );
    assert_eq!(
        identity_hash(&program).unwrap(),
        identity_hash(&round_trip).unwrap()
    );
    let before: Value = serde_json::from_str(&selfplay_manifest_with(941, |m| {
        m["cards"]["north-spell-1"] = cards(&program).remove(0);
    }))
    .unwrap();
    Game::from_manifest_json(&before.to_string()).unwrap();
    let mut after = before.clone();
    after["cards"]["north-spell-1"]["effectProgram"] = round_trip;
    assert_eq!(
        canonical_json(&before).unwrap(),
        canonical_json(&after).unwrap()
    );
    assert_eq!(
        identity_hash(&before).unwrap(),
        identity_hash(&after).unwrap()
    );
}
