//! Continuous effects written as card data: what a manifest must guarantee before a game
//! starts, because a continuous effect is read at any time. Every definition is synthetic.

use serde_json::{Value, json};
use sorcery_engine::canonical::{canonical_json, identity_hash};
use sorcery_engine::contract::ActionRequest;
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
    session(
        source,
        other,
        &json!({"cardType":"site","elements":["earth"]}),
    )
    .map(|_| ())
}

fn session(source: &Value, other: &Value, site: &Value) -> Result<Session, String> {
    let mut value = json!({
        "schemaVersion":1,"engineVersion":"sorcery-core-v1","firstSeat":"north","seed":1,
        "authority":{"mode":"synthetic","revisionId":"synthetic-static-program-v1",
            "contentHash":identity_hash(&json!({"fixture":"static-program"})).unwrap()},
        "cards":{"site":site,
            "avatar":{"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false},
            "source":source,"other":other},
        "decks":{
            "north":{"avatar":"avatar","atlas":vec!["site";10],"spellbook":["source","other","other"]},
            "south":{"avatar":"avatar","atlas":vec!["site";10],"spellbook":["source","other","other"]}}});
    value["manifestId"] = json!(identity_hash(&value).unwrap());
    Session::new(&canonical_json(&value).unwrap()).map_err(|error| error.to_string())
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

#[test]
fn a_word_is_never_written_as_an_object() {
    let other = minion(&json!({"subtypes":[]}));
    let grant = |keyword: Value| {
        program(json!([{"op":"grant-keyword","recipients":"self","keyword":keyword}]))
    };
    load(&grant(json!("charge")), &other).unwrap();
    let error = load(&grant(json!({"charge":{}})), &other).unwrap_err();
    assert!(error.contains("must be a word"), "{error}");
}

#[test]
fn a_minion_that_needs_a_spellcaster_must_have_one_way_to_enter() {
    let needy = |extra: &Value| {
        let mut card = minion(&json!({"disabledUnlessAdjacentAlliedSpellcaster":true,
            "staticProgram":{"effects":[{"op":"mod-power","amount":1,"recipients":"self"}]}}));
        card.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        load(&card, &minion(&json!({})))
    };
    needy(&json!({})).unwrap();
    for extra in [
        json!({"burrowing":true}),
        json!({"submerge":true}),
        json!({"gainsPowerRangedAndSpellcasterAtopTower":2}),
        json!({"entersCarrying":["other"]}),
    ] {
        let error = needy(&extra).unwrap_err();
        assert!(error.contains("one way to enter"), "{error}");
    }
    // Its own Spellcaster answers the question wherever it lands.
    needy(&json!({"submerge":true,"spellcaster":true})).unwrap();
    // A keyword does not change the power it enters with.
    let keyword =
        json!({"effects":[{"op":"grant-keyword","keyword":"charge","recipients":"self"}]});
    needy(&json!({"submerge":true,"staticProgram":keyword})).unwrap();
}

/// Whether north may summon a one-power minion with +1 power of its own at C2 and at C4, when
/// every site keeps out power 2 and that minion is disabled away from an allied Spellcaster.
#[test]
fn a_minion_arriving_without_the_spellcaster_it_needs_brings_no_bonus() {
    let act = |session: &mut Session, wanted: &dyn Fn(&Value) -> bool| {
        let action = session
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|action| wanted(&action.descriptor))
            .unwrap();
        session
            .step(ActionRequest {
                action_id: action.action_id.to_string(),
                seat: action.seat,
                state_version: action.state_version,
            })
            .unwrap();
    };
    let source = minion(
        &json!({"subtypes":[],"disabledUnlessAdjacentAlliedSpellcaster":true,
        "staticProgram":{"effects":[{"op":"mod-power","amount":1,"recipients":"self"}]}}),
    );
    let mut session = session(
        &source,
        &source,
        &json!({"cardType":"site","elements":["earth"],
            "preventsUnitsWithPowerAtLeastFromEntering":2}),
    )
    .unwrap();
    for _ in 0..2 {
        act(&mut session, &|d| {
            d["kind"] == "mulligan"
                && d["atlasOrder"] == json!([])
                && d["spellbookOrder"] == json!([])
        });
    }
    act(&mut session, &|d| {
        d["kind"] == "play-site" && d["cell"] == "C4"
    });
    act(&mut session, &|d| d["kind"] == "end-turn");
    act(&mut session, &|d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    act(&mut session, &|d| {
        d["kind"] == "play-site" && d["cell"] == "C1"
    });
    act(&mut session, &|d| d["kind"] == "end-turn");
    act(&mut session, &|d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    let at = |cell: &str| {
        session.legal_actions().unwrap().iter().any(|action| {
            action.descriptor["kind"] == "summon-minion" && action.descriptor["cell"] == cell
        })
    };
    assert!(!at("C4"), "beside its Avatar it is enabled and has power 2");
    assert!(
        at("C1"),
        "away from any Spellcaster it is disabled and has power 1"
    );
}
