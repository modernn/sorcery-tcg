//! Continuous effects written as card data: what a manifest must guarantee before a game
//! starts, because a continuous effect is read at any time. Every definition is synthetic.

use serde_json::{Value, json};
use sorcery_engine::canonical::{canonical_json, identity_hash};
use sorcery_engine::session::Session;

fn minion(extra: &Value) -> Value {
    let mut base = json!({"cardType":"minion","attack":1,"defense":1,"manaCost":0,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0},"summonToAnySite":true});
    base.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    base
}

fn load(source: &Value, other: &Value) -> Result<(), String> {
    let mut value = json!({
        "schemaVersion":1,"engineVersion":"sorcery-core-v1","firstSeat":"north","seed":1,
        "authority":{"mode":"synthetic","revisionId":"synthetic-static-program-v1",
            "contentHash":identity_hash(&json!({"fixture":"static-program"})).unwrap()},
        "cards":{"site":{"cardType":"site","elements":["earth"]},
            "avatar":{"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false},
            "source":source,"other":other},
        "decks":{
            "north":{"avatar":"avatar","atlas":vec!["site";10],"spellbook":["source","other","other"]},
            "south":{"avatar":"avatar","atlas":vec!["site";10],"spellbook":["source","other","other"]}}});
    value["manifestId"] = json!(identity_hash(&value).unwrap());
    Session::new(&canonical_json(&value).unwrap())
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn program(effects: Value) -> Value {
    minion(&json!({"subtypes":["Beast"],"staticProgram":{"effects":effects}}))
}

#[test]
fn a_continuous_effect_that_reads_subtypes_needs_them_on_every_minion_in_the_game() {
    let listed = minion(&json!({"subtypes":[]}));
    let unlisted = minion(&json!({}));
    let by_subtype = [
        json!([{"op":"grant-keyword","keyword":"charge","recipients":
            {"area":"source","relation":"nearby","kind":"minion","subtype":"Beast"}}]),
        json!([{"op":"mod-power","amount":1,"recipients":
            {"area":{"realm":{}},"kind":"minion","subtype":"Beast"}}]),
        json!([{"op":"mod-power","amount":1,"recipients":"self","per":{"count":
            {"area":{"realm":{}},"kind":"minion","subtype":"Beast"}}}]),
        json!([{"op":"mod-power","amount":1,"recipients":"self","per":{"cemetery":
            {"subtype":"Beast"}}}]),
    ];
    for effects in by_subtype {
        load(&program(effects.clone()), &listed).unwrap();
        let error = load(&program(effects), &unlisted).unwrap_err();
        assert!(
            error.contains("subtype metadata on every minion"),
            "{error}"
        );
    }
    // An effect that reads no subtype asks nothing of the other cards.
    let plain = json!([{"op":"grant-keyword","keyword":"charge","recipients":
        {"area":"source","relation":"nearby","kind":"minion"}}]);
    load(&program(plain), &unlisted).unwrap();
}

#[test]
fn a_cemetery_count_by_card_asks_only_that_card_for_subtypes() {
    let count = |card_id: &str, subtype: bool| {
        let mut cemetery = json!({"cardId": card_id});
        if subtype {
            cemetery["subtype"] = json!("Beast");
        }
        program(json!([{"op":"mod-power","amount":1,"recipients":"self",
            "per":{"cemetery":cemetery}}]))
    };
    let listed = minion(&json!({"subtypes":[]}));
    let unlisted = minion(&json!({}));
    // A card that is not in this game has no copies to count, so any id loads.
    load(&count("other", false), &unlisted).unwrap();
    load(&count("pruned-from-this-game", false), &unlisted).unwrap();
    load(&count("pruned-from-this-game", true), &unlisted).unwrap();
    // With a subtype, the named card must be able to answer; unrelated cards need not.
    load(&count("other", true), &listed).unwrap();
    load(&count("source", true), &unlisted).unwrap();
    let error = load(&count("other", true), &unlisted).unwrap_err();
    assert!(
        error.contains("subtype metadata on the counted card"),
        "{error}"
    );
}
