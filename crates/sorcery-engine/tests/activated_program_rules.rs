//! Activated abilities printed on minions as programs: what they cost, when they may be used, and
//! when the source's Stealth ends. Every fixture definition is synthetic.

#[path = "common/turn_programs.rs"]
mod common;

use common::{
    act, checkpoint, damage_others_here, draw_spell, end_turn, find, make_token, manifest, minion,
    opened, others_here, position, state, summon, types, unit,
};
use serde_json::{Value, json};
use sorcery_engine::canonical::{canonical_json, identity_hash};
use sorcery_engine::contract::Receipt;
use sorcery_engine::session::Session;

fn ability(cost: &Value, limited: bool, program: &Value) -> Value {
    let mut ability = json!({"cost":cost, "program":program});
    if limited {
        ability["limit"] = json!("once-per-turn");
    }
    json!({"activatedProgram":ability})
}

fn with(mut base: Value, extra: &Value) -> Value {
    base.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    base
}

fn effects(effects: &Value) -> Value {
    json!({"effects":effects})
}

fn uses(session: &Session, id: &Value) -> usize {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .filter(|action| {
            action.descriptor["kind"] == "activate-program"
                && action.descriptor["sourceInstanceId"] == *id
        })
        .count()
}

fn activate(session: &mut Session, id: &Value) -> Receipt {
    act(session, |d| {
        d["kind"] == "activate-program" && d["sourceInstanceId"] == *id
    })
    .1
}

fn draw(session: &mut Session, zone: &str) {
    act(session, |d| d["kind"] == "draw" && d["zone"] == zone);
}

/// Passes both turns, so that the first player is in their next main phase.
fn next_turn(session: &mut Session) {
    end_turn(session);
    draw(session, "spellbook");
    if state(session)["turnNumber"] == 2 {
        act(session, |d| d["kind"] == "play-site");
    }
    end_turn(session);
    draw(session, "atlas");
}

fn mana(session: &Session) -> u64 {
    state(session)["players"]["north"]["mana"].as_u64().unwrap()
}

#[test]
fn a_tap_cost_waits_for_summoning_sickness_and_an_untapped_source() {
    let cards = json!({"source":minion(&ability(&json!([{"cost":"tap"}]), false,
        &effects(&json!([draw_spell()]))))});
    let mut session = opened(&["source", "plain", "plain"], &cards);
    let id = summon(&mut session, "source");
    assert_eq!(uses(&session, &id), 0, "summoning sickness");
    next_turn(&mut session);
    assert_eq!(uses(&session, &id), 1);
    let receipt = activate(&mut session, &id);
    assert!(position(&receipt, "ability-activated") < position(&receipt, "spell-drawn"));
    assert_eq!(unit(&session, &id).unwrap()["tapped"], true);
    assert_eq!(uses(&session, &id), 0, "tapped");
    checkpoint(&mut session);
    end_turn(&mut session);
    draw(&mut session, "spellbook");
    assert_eq!(uses(&session, &id), 0, "only on its controller's turn");
    end_turn(&mut session);
    draw(&mut session, "atlas");
    assert_eq!(uses(&session, &id), 1);
}

#[test]
fn a_mana_cost_works_at_once_and_repeats_until_the_mana_is_spent() {
    let cards = json!({"source":minion(&ability(&json!([{"cost":"mana","amount":1}]), false,
        &effects(&json!([draw_spell()]))))});
    let mut session = opened(&["source", "plain", "plain"], &cards);
    let id = summon(&mut session, "source");
    assert_eq!((mana(&session), uses(&session, &id)), (1, 1));
    activate(&mut session, &id);
    assert_eq!((mana(&session), uses(&session, &id)), (0, 0));
    assert_eq!(unit(&session, &id).unwrap()["tapped"], false);
    next_turn(&mut session);
    act(&mut session, |d| d["kind"] == "play-site");
    let available = mana(&session);
    assert!(available >= 2);
    for left in (0..available).rev() {
        activate(&mut session, &id);
        assert_eq!(mana(&session), left);
    }
    assert_eq!(uses(&session, &id), 0);
}

#[test]
fn once_per_turn_is_spent_by_use_and_returns_next_turn() {
    let cards = json!({"source":minion(&ability(&json!([]), true,
        &effects(&json!([draw_spell()]))))});
    let mut session = opened(&["source", "source", "plain"], &cards);
    let first = summon(&mut session, "source");
    let second = summon(&mut session, "source");
    activate(&mut session, &first);
    checkpoint(&mut session);
    assert_eq!(uses(&session, &first), 0);
    assert_eq!(uses(&session, &second), 1, "each object has its own use");
    next_turn(&mut session);
    assert_eq!(uses(&session, &first), 1);
}

#[test]
fn a_targeted_ability_needs_a_target_and_binds_the_chosen_one() {
    let program = json!({"selection":{"kind":"unit","unitKind":"minion","relation":"nearby"},
        "effects":[{"op":"damage","amount":1,"recipients":"target"}]});
    let cards = json!({"source":minion(&ability(&json!([]), true, &program))});
    let mut session = opened(&["source", "plain", "plain"], &cards);
    let id = summon(&mut session, "source");
    assert_eq!(uses(&session, &id), 1, "only itself");
    let first = summon(&mut session, "plain");
    let second = summon(&mut session, "plain");
    assert_eq!(uses(&session, &id), 3);
    act(&mut session, |d| {
        d["kind"] == "activate-program" && d["target"]["instanceId"] == second
    });
    assert_eq!(unit(&session, &first).unwrap()["damage"], 0);
    assert_eq!(unit(&session, &second).unwrap()["damage"], 1);
}

#[test]
fn an_ability_without_a_legal_target_cannot_be_used() {
    let program = json!({"selection":{"kind":"unit","unitKind":"avatar","relation":"adjacent"},
        "effects":[{"op":"damage","amount":1,"recipients":"target"}]});
    let cards = json!({"source":minion(&ability(&json!([]), true, &program))});
    let mut session = opened(&["source", "source", "plain"], &cards);
    let beside = summon(&mut session, "source");
    assert_eq!(uses(&session, &beside), 1);
    for cell in ["C3", "D3"] {
        next_turn(&mut session);
        act(&mut session, |d| {
            d["kind"] == "play-site" && d["cell"] == cell
        });
    }
    let away = act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == "source" && d["cell"] == "D3"
    })
    .0["cardInstanceId"]
        .clone();
    assert_eq!((uses(&session, &beside), uses(&session, &away)), (1, 0));
}

#[test]
fn a_disabled_or_silenced_minion_cannot_activate() {
    let stoppers = [
        minion(&json!({"genesisProgram":{"effects":[{"op":"disable",
            "duration":"until-your-next-turn","recipients":{"query":{
                "area":"source","excludeSource":true,"kind":"minion"}}}]}})),
        json!({"cardType":"magic","manaCost":0,"silenceAndTapNearbyMinionThenMayDrawSpell":true,
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0}}),
    ];
    for stopper in stoppers {
        let cards = json!({
            "source":minion(&ability(&json!([]), true, &effects(&json!([draw_spell()])))),
            "stopper":stopper,
        });
        let mut session = opened(&["source", "stopper", "plain"], &cards);
        let id = summon(&mut session, "source");
        assert_eq!(uses(&session, &id), 1);
        act(&mut session, |d| {
            d["cardId"] == "stopper" && (d["cell"] == "C4" || d["target"]["instanceId"] == id)
        });
        assert_eq!(uses(&session, &id), 0);
    }
}

#[test]
fn stealth_ends_after_the_whole_ability_when_it_deals_no_damage() {
    let cards = json!({
        "source":with(minion(&ability(&json!([]), true,
            &effects(&json!([others_here("destroy"), draw_spell()])))), &json!({"stealth":true})),
        "victim":minion(&json!({"deathriteProgram":{"effects":[{"op":"heal","who":"controller","amount":1}]}})),
    });
    let mut cards = cards;
    cards["source"]["activatedProgram"]["program"]["effects"][0]["recipients"]["query"]["kind"] =
        json!("minion");
    let mut session = opened(&["source", "victim", "plain"], &cards);
    let id = summon(&mut session, "source");
    let victim = summon(&mut session, "victim");
    assert_eq!(unit(&session, &id).unwrap()["stealthed"], true);
    let receipt = activate(&mut session, &id);
    assert!(unit(&session, &victim).is_none());
    assert!(position(&receipt, "minion-died") < position(&receipt, "stealth-lost"));
    assert!(position(&receipt, "spell-drawn") < position(&receipt, "stealth-lost"));
    assert_eq!(unit(&session, &id).unwrap()["stealthed"], false);
    checkpoint(&mut session);
}

#[test]
fn stealth_ends_at_the_damage_before_deathrites() {
    let mut cards = json!({
        "source":with(minion(&ability(&json!([]), true,
            &effects(&json!([damage_others_here(3), draw_spell()])))), &json!({"stealth":true})),
        "victim":minion(&json!({"deathriteProgram":{"effects":[draw_spell()]}})),
    });
    cards["source"]["activatedProgram"]["program"]["effects"][0]["recipients"]["query"]["kind"] =
        json!("minion");
    let mut session = opened(&["source", "victim", "plain"], &cards);
    let id = summon(&mut session, "source");
    summon(&mut session, "victim");
    let receipt = activate(&mut session, &id);
    assert!(position(&receipt, "area-damage-allocated") < position(&receipt, "stealth-lost"));
    assert!(position(&receipt, "stealth-lost") < position(&receipt, "spell-drawn"));
    assert_eq!(
        types(&receipt)
            .iter()
            .filter(|kind| **kind == "stealth-lost")
            .count(),
        1
    );
}

#[test]
fn prevented_damage_still_ends_stealth_at_the_damage() {
    for protection in [json!({"ward":true}), json!({"takesLessDamage":1})] {
        let mut cards = json!({
            "source":with(minion(&ability(&json!([]), true,
                &effects(&json!([damage_others_here(1), draw_spell()])))), &json!({"stealth":true})),
            "victim":minion(&protection),
        });
        cards["source"]["activatedProgram"]["program"]["effects"][0]["recipients"]["query"]["kind"] =
            json!("minion");
        let mut session = opened(&["source", "victim", "plain"], &cards);
        let id = summon(&mut session, "source");
        let victim = summon(&mut session, "victim");
        let receipt = activate(&mut session, &id);
        assert_eq!(unit(&session, &victim).unwrap()["damage"], 0);
        assert!(position(&receipt, "damage-dealt") < position(&receipt, "stealth-lost"));
        assert!(position(&receipt, "stealth-lost") < position(&receipt, "spell-drawn"));
    }
}

#[test]
fn damage_with_nobody_to_hit_leaves_stealth_until_the_ability_ends() {
    let mut cards = json!({"source":with(minion(&ability(&json!([]), true,
        &effects(&json!([damage_others_here(1), draw_spell()])))), &json!({"stealth":true}))});
    cards["source"]["activatedProgram"]["program"]["effects"][0]["recipients"]["query"]["kind"] =
        json!("minion");
    let mut session = opened(&["source", "plain", "plain"], &cards);
    let id = summon(&mut session, "source");
    let receipt = activate(&mut session, &id);
    assert!(position(&receipt, "spell-drawn") < position(&receipt, "stealth-lost"));
}

#[test]
fn charge_lets_a_new_minion_pay_a_tap_cost() {
    let cards = json!({"source":with(minion(&ability(&json!([{"cost":"tap"}]), false,
        &effects(&json!([draw_spell()])))), &json!({"charge":true}))});
    let mut session = opened(&["source", "plain", "plain"], &cards);
    let id = summon(&mut session, "source");
    activate(&mut session, &id);
    assert_eq!(uses(&session, &id), 0, "tapped");
}

#[test]
fn the_public_view_shows_a_spent_use() {
    let cards = json!({"source":minion(&ability(&json!([]), true,
        &effects(&json!([draw_spell()]))))});
    let mut session = opened(&["source", "plain", "plain"], &cards);
    let id = summon(&mut session, "source");
    activate(&mut session, &id);
    let turn = state(&session)["turnNumber"].clone();
    for seat in ["north", "south"] {
        let view = session
            .public_view(serde_json::from_value(json!(seat)).unwrap())
            .unwrap();
        let shown = view["realm"]["units"].as_array().unwrap();
        assert_eq!(shown[0]["lastActivatedTurn"], turn);
    }
}

/// North steals South's `seer` and `plain`, each only while it has Stealth. The seer's ability
/// has `hits`, and its return strips the plain one's Stealth.
fn two_stolen(north: &[&str; 3], hits: &Value, extra: &Value) -> (Session, Value, Value) {
    let seer = with(
        minion(&ability(&json!([]), true, &effects(hits))),
        &json!({"defense":5,"nearbyEnemiesPermanentlyLoseStealth":true}),
    );
    let steal = json!({"cardType":"magic","manaCost":0,
        "gainControlOfTargetEnemyMinionUntilStealthLost":true,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}});
    let cards = with(
        json!({"seer":seer,"steal":steal,"plain":minion(&json!({"defense":5}))}),
        extra,
    );
    let (mut session, seer, other) = (1..=2_000)
        .find_map(|seed| {
            let mut value: Value = serde_json::from_str(&manifest(seed, north, &cards)).unwrap();
            value["decks"]["south"]["spellbook"] =
                json!(["seer", "seer", "plain", "plain", "seer", "plain"]);
            value.as_object_mut().unwrap().remove("manifestId");
            value["manifestId"] = json!(identity_hash(&value).unwrap());
            let mut session = Session::new(&canonical_json(&value).unwrap()).unwrap();
            let holds = |session: &Session, seat: &str, card: &str| {
                state(session)["players"][seat]["hand"]["spellbook"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|held| held["cardId"] == card)
                    .count()
            };
            let wanted = |card: &str| north.iter().filter(|name| **name == card).count();
            if north
                .iter()
                .any(|card| holds(&session, "north", card) < wanted(card))
            {
                return None;
            }
            for _ in 0..2 {
                act(&mut session, |d| {
                    d["kind"] == "mulligan"
                        && d["atlasOrder"] == json!([])
                        && d["spellbookOrder"] == json!([])
                });
            }
            act(&mut session, |d| {
                d["kind"] == "play-site" && d["cell"] == "C4"
            });
            end_turn(&mut session);
            draw(&mut session, "spellbook");
            act(&mut session, |d| d["kind"] == "play-site");
            let mut field = |card: &str| {
                (holds(&session, "south", card) > 0).then(|| summon(&mut session, card))
            };
            let (seer, other) = (field("seer")?, field("plain")?);
            end_turn(&mut session);
            draw(&mut session, "atlas");
            Some((session, seer, other))
        })
        .expect("a seed that deals both seats their cards");
    for id in [&seer, &other] {
        act(&mut session, |d| {
            d["cardId"] == "steal" && d["target"]["instanceId"] == *id
        });
    }
    (session, seer, other)
}

/// The first one's damage ends its own Stealth, so it goes home and strips the second, which must
/// be gone before the next hit.
#[test]
fn a_returning_source_strips_its_neighbour_before_the_next_step() {
    let hit = json!({"op":"damage","amount":1,"recipients":{"query":{
        "area":"source","kind":"minion","controller":"allied","excludeSource":true}}});
    let (mut session, seer, other) =
        two_stolen(&["steal", "steal", "steal"], &json!([hit, hit]), &json!({}));
    let receipt = activate(&mut session, &seer);
    for id in [&seer, &other] {
        assert_eq!(unit(&session, id).unwrap()["controller"], "south");
    }
    assert_eq!(unit(&session, &other).unwrap()["damage"], 1);
    assert_eq!(
        types(&receipt)
            .iter()
            .filter(|kind| **kind == "damage-dealt")
            .count(),
        1
    );
    checkpoint(&mut session);
}

/// The same damage kills a third minion, whose Deathrite must find both already home.
#[test]
fn stolen_minions_go_home_before_the_deathrites() {
    let victim = minion(&json!({"defense":1,"deathriteProgram":{"effects":[
        {"op":"damage","amount":1,"recipients":{"query":{
            "area":"source","kind":"minion","controller":"allied","excludeSource":true}}}]}}));
    let (mut session, seer, other) = two_stolen(
        &["steal", "steal", "victim"],
        &json!([damage_others_here(1)]),
        &json!({"victim":victim}),
    );
    summon(&mut session, "victim");
    let receipt = activate(&mut session, &seer);
    assert!(types(&receipt).contains(&"minion-died"));
    for id in [&seer, &other] {
        assert_eq!(unit(&session, id).unwrap()["controller"], "south");
    }
    assert_eq!(unit(&session, &other).unwrap()["damage"], 1);
    assert_eq!(unit(&session, &seer).unwrap()["damage"], 0);
    checkpoint(&mut session);
}

/// Every token summons the next one twice, so a walk that forgot its answers would never end.
#[test]
fn a_long_doubling_token_chain_loads_quickly() {
    let summon_twice = |next: String| {
        let step = json!({"op":"summon-token","token":next,"count":1,"destination":"source"});
        json!([step, step])
    };
    let mut cards = json!({"source":minion(&ability(&json!([]), true,
        &effects(&summon_twice("token-0".to_owned()))))});
    for depth in 0..60 {
        let genesis = if depth == 59 {
            json!([draw_spell()])
        } else {
            summon_twice(format!("token-{}", depth + 1))
        };
        cards[format!("token-{depth}")] = with(
            minion(&json!({"genesisProgram":{"effects":genesis}})),
            &json!({"token":true,"manaCost":null}),
        );
    }
    Session::new(&manifest(1, &["source", "plain", "plain"], &cards)).unwrap();
}

#[test]
fn only_groups_that_can_hold_the_source_may_not_gain_stealth() {
    let give = |recipients: Value| json!({"op":"give-stealth","recipients":recipients});
    let group = |exclude: bool| json!({"area":"source","kind":"minion","excludeSource":exclude});
    let choose = |exclude: bool| json!({"op":"choose-unit","relation":"nearby","kind":"minion","excludeSource":exclude});
    let tokens = json!({"op":"summon-token","token":"token","count":1,"destination":"source"});
    let undead = |own: &Value| {
        let genesis = json!([give(json!({"query":{
            "area":"source","kind":"minion","subtype":"Undead"}}))]);
        json!({
            "source":with(
                minion(&ability(&json!([]), true, &effects(&json!([tokens])))), own),
            "token":with(minion(&json!({"genesisProgram":{"effects":genesis}})),
                &json!({"token":true,"manaCost":null,"subtypes":["Undead"]})),
        })
    };
    let one =
        |program: Value| json!({"source":minion(&ability(&json!([]), true, &effects(&program)))});
    let bound = |exclude| json!([{"op":"bind-unit-set","id":0,"query":group(exclude)}, give(json!({"bound":0}))]);
    let enemies = give(json!({"query":{
        "area":{"realm":{"region":null}},"kind":"minion","controller":"enemy"}}));
    // Targeting can break a Ward, and that can send a stolen source home before the first step.
    let mut aimed = one(json!([enemies]));
    aimed["source"]["activatedProgram"]["program"]["selection"] =
        json!({"kind":"unit","unitKind":"minion","relation":"nearby"});
    let cases = [
        (one(bound(true)), true),
        (one(bound(false)), false),
        (one(json!([choose(true), give(json!("chosen"))])), true),
        (one(json!([choose(false), give(json!("chosen"))])), false),
        // The latest choice before the step is the one that counts.
        (
            one(json!([choose(false), choose(true), give(json!("chosen"))])),
            true,
        ),
        (
            one(json!([choose(true), give(json!("chosen")), choose(false)])),
            true,
        ),
        (
            one(json!([choose(true), choose(false), give(json!("chosen"))])),
            false,
        ),
        (one(json!([enemies])), true),
        // The first step may have changed who controls the source.
        (one(json!([draw_spell(), enemies])), false),
        (aimed, false),
        (undead(&json!({"subtypes":["Beast"]})), true),
        (undead(&json!({"subtypes":["Undead"]})), false),
        (undead(&json!({})), false),
    ];
    for (index, (cards, admitted)) in cases.into_iter().enumerate() {
        let result = Session::new(&manifest(1, &["source", "plain", "plain"], &cards));
        match result {
            Ok(_) => assert!(admitted, "case {index}"),
            Err(error) => {
                assert!(!admitted, "case {index}: {error}");
                assert!(
                    error.to_string().contains("its own minion Stealth"),
                    "{error}"
                );
            }
        }
    }
}

#[test]
fn a_source_that_dies_midway_still_finishes_its_ability() {
    let program = effects(&json!([
        {"op":"damage","amount":3,"recipients":{"query":{"area":"source","kind":"minion"}}},
        draw_spell()
    ]));
    let cards = json!({"source":minion(&ability(&json!([]), true, &program))});
    let mut session = opened(&["source", "plain", "plain"], &cards);
    let id = summon(&mut session, "source");
    let receipt = activate(&mut session, &id);
    assert!(unit(&session, &id).is_none());
    assert!(position(&receipt, "minion-died") < position(&receipt, "spell-drawn"));
    checkpoint(&mut session);
}

#[test]
fn tokens_from_every_entry_of_one_source_have_their_own_identity() {
    let cards = json!({
        "token":with(minion(&json!({})), &json!({"token":true})),
        "source":with(minion(&ability(&json!([]), true, &effects(&json!([make_token()])))),
            &json!({"genesisProgram":{"effects":[make_token()]}})),
    });
    let mut session = opened(&["source", "plain", "plain"], &cards);
    let id = summon(&mut session, "source");
    activate(&mut session, &id);
    let current = state(&session);
    let units = current["realm"]["units"].as_array().unwrap();
    let ids: std::collections::BTreeSet<_> = units
        .iter()
        .map(|unit| unit["instanceId"].as_str().unwrap())
        .collect();
    assert_eq!((units.len(), ids.len()), (3, 3));
    checkpoint(&mut session);
}

#[test]
fn an_ability_may_pause_for_a_choice() {
    let program = effects(&json!([
        {"op":"choose-unit","relation":"nearby","kind":"minion","excludeSource":true},
        {"op":"damage","amount":1,"recipients":"chosen"}
    ]));
    let cards = json!({"source":with(minion(&ability(&json!([]), true, &program)),
        &json!({"stealth":true}))});
    let mut session = opened(&["source", "plain", "plain"], &cards);
    let id = summon(&mut session, "source");
    summon(&mut session, "plain");
    let second = summon(&mut session, "plain");
    activate(&mut session, &id);
    checkpoint(&mut session);
    assert_eq!(unit(&session, &id).unwrap()["stealthed"], true);
    assert_eq!(uses(&session, &id), 0, "nothing else while it resolves");
    act(&mut session, |d| {
        d["kind"] == "choose-ability" && d["target"]["instanceId"] == second
    });
    assert_eq!(unit(&session, &second).unwrap()["damage"], 1);
    assert_eq!(unit(&session, &id).unwrap()["stealthed"], false);
}

#[test]
fn unsupported_shapes_are_refused_at_load() {
    let draws = effects(&json!([draw_spell()]));
    let tap = json!([{"cost":"tap"}]);
    let stealth = effects(&json!([{"op":"give-stealth",
        "recipients":{"query":{"area":"source","kind":"minion"}}}]));
    let mut extra = ability(&tap, false, &draws);
    extra["activatedProgram"]["condition"] = json!("full-moon");
    let refused = [
        (ability(&json!([]), false, &draws), "needs a cost"),
        (
            ability(&json!([{"cost":"tap"},{"cost":"tap"}]), false, &draws),
            "cost must list",
        ),
        (
            ability(&json!([{"cost":"mana","amount":0}]), false, &draws),
            "cost must list",
        ),
        (
            ability(&json!([{"cost":"sacrifice"}]), false, &draws),
            "unknown variant",
        ),
        (
            ability(&json!([{"cost":"tap","amount":1}]), false, &draws),
            "unknown field",
        ),
        (
            ability(&tap, false, &stealth),
            "give its own minion Stealth",
        ),
        (extra, "unknown field"),
        (
            with(
                ability(&tap, false, &draws),
                &json!({"tapToDamageEachUnitAtAdjacentLocation":1}),
            ),
            "cannot be mixed",
        ),
    ];
    let mut others = stealth.clone();
    others["effects"][0]["recipients"]["query"]["excludeSource"] = json!(true);
    let cards = json!({"source":minion(&ability(&tap, false, &others))});
    Session::new(&manifest(1, &["source", "plain", "plain"], &cards)).unwrap();
    for (facts, expected) in refused {
        let cards = json!({"source":minion(&facts)});
        let error = Session::new(&manifest(1, &["source", "plain", "plain"], &cards))
            .err()
            .expect("refused")
            .to_string();
        assert!(error.contains(expected), "{expected}: {error}");
    }
}

#[test]
fn a_token_that_gives_stealth_is_refused_inside_an_activated_ability() {
    let mut give = others_here("give-stealth");
    give["recipients"]["query"]["kind"] = json!("minion");
    let cards = json!({
        "token":with(minion(&json!({"genesisProgram":{"effects":[give]}})),
            &json!({"token":true,"manaCost":null})),
        "source":minion(&ability(&json!([]), true, &effects(&json!([make_token()])))),
    });
    let error = Session::new(&manifest(1, &["source", "plain", "plain"], &cards))
        .err()
        .expect("refused")
        .to_string();
    assert!(error.contains("give its own minion Stealth"), "{error}");
}

#[test]
fn issued_activation_identifies_its_source() {
    let cards = json!({"source":minion(&ability(&json!([]), true,
        &effects(&json!([draw_spell()]))))});
    let mut session = opened(&["source", "plain", "plain"], &cards);
    let id = summon(&mut session, "source");
    let (descriptor, _) = find(&session, |d| d["kind"] == "activate-program");
    assert_eq!(
        descriptor,
        json!({"kind":"activate-program","sourceInstanceId":id})
    );
}

fn avatar(extra: &Value) -> Value {
    with(
        json!({"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false}),
        extra,
    )
}

fn avatar_state(session: &Session) -> Value {
    state(session)["players"]["north"]["avatar"].clone()
}

#[test]
fn an_avatar_taps_for_its_ability_or_for_its_ordinary_one() {
    let cards = json!({"avatar":avatar(&ability(&json!([{"cost":"tap"}]), false,
        &effects(&json!([draw_spell()]))))});
    let mut session = opened(&["plain", "plain", "plain"], &cards);
    let id = avatar_state(&session)["card"]["instanceId"].clone();
    // It played its site this turn, which tapped it.
    assert_eq!(uses(&session, &id), 0);
    next_turn(&mut session);
    assert_eq!(uses(&session, &id), 1);
    let receipt = activate(&mut session, &id);
    assert!(position(&receipt, "ability-activated") < position(&receipt, "spell-drawn"));
    let after = avatar_state(&session);
    assert_eq!(after["tapped"], true);
    assert_eq!(after["lastActivatedTurn"], after["lastInteractedTurn"]);
    assert_eq!(uses(&session, &id), 0);
    assert!(
        session
            .legal_actions()
            .unwrap()
            .iter()
            .all(|action| action.descriptor["kind"] != "play-site"),
        "the same tap pays for a site"
    );
    checkpoint(&mut session);
}

#[test]
fn an_avatar_ability_can_be_limited_choose_and_make_tokens() {
    let program = effects(&json!([
        make_token(),
        {"op":"choose-unit","relation":"nearby","kind":"minion"},
        {"op":"damage","amount":1,"recipients":"chosen"},
        draw_spell()
    ]));
    let cards = json!({
        "token":with(minion(&json!({})), &json!({"token":true,"manaCost":null})),
        "avatar":avatar(&ability(&json!([{"cost":"mana","amount":1}]), true, &program)),
    });
    let mut session = opened(&["plain", "plain", "plain"], &cards);
    let id = avatar_state(&session)["card"]["instanceId"].clone();
    let plain = summon(&mut session, "plain");
    // Tapped for its site, but this ability needs no tap.
    activate(&mut session, &id);
    checkpoint(&mut session);
    let (_, receipt) = act(&mut session, |d| {
        d["kind"] == "choose-ability" && d["target"]["instanceId"] == plain
    });
    assert!(types(&receipt).contains(&"spell-drawn"));
    assert_eq!(unit(&session, &plain).unwrap()["damage"], 1);
    assert_eq!((mana(&session), uses(&session, &id)), (0, 0));
    next_turn(&mut session);
    assert_eq!(uses(&session, &id), 1);
}

#[test]
fn an_avatar_that_defeats_itself_ends_the_game_midway() {
    let hit = json!({"op":"damage","amount":20,"recipients":{"query":{"area":"source"}}});
    let program = effects(&json!([hit, hit, draw_spell()]));
    let cards = json!({"avatar":avatar(&ability(&json!([]), true, &program))});
    let mut session = opened(&["plain", "plain", "plain"], &cards);
    let id = avatar_state(&session)["card"]["instanceId"].clone();
    // The first hit reaches death's door, and nothing more hurts it this turn.
    activate(&mut session, &id);
    assert_eq!(avatar_state(&session)["life"], 0);
    checkpoint(&mut session);
    next_turn(&mut session);
    let receipt = activate(&mut session, &id);
    assert!(types(&receipt).contains(&"game-ended"));
    assert!(!types(&receipt).contains(&"spell-drawn"));
    checkpoint(&mut session);
}
