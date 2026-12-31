//! Disabling any unit, asking which minions are disabled, and abilities that need two elements
//! at once. Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, avatar, checkpoint, manifest, minion, pass, play_site, scenario, spell, state,
    summon, unit, with,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const ATLAS: [&str; 12] = ["land"; 12];

fn disable(recipients: &Value) -> Value {
    json!({"op":"disable","duration":"until-your-next-turn","recipients":recipients})
}

fn magic(program: &Value) -> Value {
    spell("magic", &json!({ "effectProgram": program }))
}

/// Disables one minion anywhere.
fn doze() -> Value {
    magic(
        &json!({"selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
        "effects":[disable(&json!("target"))]}),
    )
}

/// Each card twice, with `plain` ones to make a legal deck.
fn deck(named: &[&'static str]) -> Vec<&'static str> {
    let mut spells: Vec<_> = named.iter().chain(named).copied().collect();
    spells.push("plain");
    spells.resize(spells.len().max(6), "plain");
    spells
}

fn cast(session: &mut Session, card: &str, target: &Value) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "cast-magic"
            && d["cardId"] == card
            && (d["target"]["instanceId"] == *target || (target.is_null() && d["target"].is_null()))
    })
    .map(|(_, events)| events)
}

/// The ids that casting `card` may name.
fn targets(session: &Session, card: &str) -> Vec<Value> {
    let mut ids: Vec<_> = session
        .legal_actions()
        .unwrap()
        .iter()
        .filter(|action| {
            action.descriptor["kind"] == "cast-magic" && action.descriptor["cardId"] == card
        })
        .map(|action| {
            let target = &action.descriptor["target"]["instanceId"];
            if target.is_null() {
                action.descriptor["targetArtifactInstanceId"].clone()
            } else {
                target.clone()
            }
        })
        .collect();
    ids.sort_by_key(Value::to_string);
    ids.dedup();
    ids
}

fn sorted(mut ids: Vec<Value>) -> Vec<Value> {
    ids.sort_by_key(Value::to_string);
    ids
}

fn count(events: &Events, kind: &str) -> usize {
    events.iter().filter(|(event, _)| event == kind).count()
}

fn disabled(session: &Session, id: &Value) -> bool {
    unit(session, id).is_some_and(|unit| {
        unit["disableEffects"]
            .as_array()
            .is_some_and(|effects| !effects.is_empty())
    })
}

fn avatar_of(session: &Session, seat: &str) -> Value {
    state(session)["players"][seat]["avatar"].clone()
}

#[track_caller]
fn refused(cards: &Value, expected: &str) {
    let error = Session::new(&manifest(1, cards, &ATLAS, &["plain"; 6]))
        .err()
        .expect("refused at load")
        .to_string();
    assert!(error.contains(expected), "{expected}: {error}");
}

/// A minion whose Genesis names any one unit next to it.
fn chiller() -> Value {
    minion(&json!({"genesisProgram":{
        "selection":{"kind":"unit","relation":"adjacent"},
        "effects":[disable(&json!("target"))]}}))
}

#[test]
fn any_unit_can_be_named_and_only_an_avatar_stays_as_it_was() {
    let cards = json!({ "chiller": chiller() });
    for victim in ["minion", "own avatar", "itself"] {
        scenario(&cards, &ATLAS, &deck(&["chiller", "plain"]), |session| {
            play_site(session, "land", "C4")?;
            let ally = summon(session, "plain", "C4", None)?;
            let caster = avatar_of(session, "north")["card"]["instanceId"].clone();
            let before = avatar_of(session, "north");
            let (summoned, mut events) = act(session, |d| {
                d["kind"] == "summon-minion" && d["cardId"] == "chiller" && d["cell"] == "C4"
            })?;
            let source = summoned["cardInstanceId"].clone();
            let target = match victim {
                "minion" => &ally,
                "own avatar" => &caster,
                _ => &source,
            };
            if state(session)["phase"] != "main" {
                checkpoint(session);
                events = act(session, |d| d["target"]["instanceId"] == *target)?.1;
            }
            assert_eq!(state(session)["phase"], "main");
            assert_eq!(
                count(&events, "minion-disabled"),
                usize::from(victim != "own avatar")
            );
            assert_eq!(disabled(session, &ally), victim == "minion");
            assert_eq!(disabled(session, &source), victim == "itself");
            assert_eq!(avatar_of(session, "north"), before, "an Avatar never is");
            checkpoint(session);
            Some(())
        });
    }
}

/// The damage still reaches the Avatars.
#[test]
fn a_group_with_avatars_in_it_disables_its_minions() {
    let everyone = json!({"bound":1});
    let cards = json!({"frost":magic(&json!({"effects":[
        {"op":"bind-unit-set","id":1,"query":{"area":{"realm":{}}}},
        {"op":"damage","amount":1,"recipients":everyone},
        disable(&everyone)]}))});
    scenario(&cards, &ATLAS, &deck(&["frost", "plain"]), |session| {
        play_site(session, "land", "C4")?;
        let ally = summon(session, "plain", "C4", None)?;
        let events = cast(session, "frost", &Value::Null)?;
        assert_eq!(count(&events, "minion-disabled"), 1);
        assert!(disabled(session, &ally));
        for seat in ["north", "south"] {
            assert_eq!(avatar_of(session, seat)["life"], 19);
        }
        checkpoint(session);
        // It lasts until its controller's next turn begins.
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        assert!(disabled(session, &ally));
        pass(session, "atlas")?;
        assert!(!disabled(session, &ally));
        Some(())
    });
}

#[test]
fn a_target_limited_to_disabled_minions_offers_no_other() {
    let program = |unit: bool| {
        let (kind, op) = if unit {
            (json!({"kind":"unit","unitKind":"minion"}), "destroy")
        } else {
            (json!({"kind":"minion-or-artifact"}), "submerge")
        };
        magic(
            &json!({"selection":with(kind, &json!({"relation":"anywhere","disabled":true})),
            "effects":[{"op":op,"recipients":"target"}]}),
        )
    };
    let cards = json!({"doze":doze(), "shatter":program(true), "sink":program(false),
        "relic":spell("artifact", &json!({"grantsBearerPower":2}))});
    let named = ["doze", "shatter", "sink", "relic", "plain"];
    // The two limits are read in separate games, to keep each opening hand small.
    for (card, artifact) in [("shatter", false), ("sink", true)] {
        scenario(&cards, &ATLAS, &deck(&named), |session| {
            play_site(session, "land", "C4")?;
            let relic = if artifact {
                let cast = act(session, |d| d["cardId"] == "relic" && d["cell"] == "C4")?.0;
                Some(cast["cardInstanceId"].clone())
            } else {
                None
            };
            let ally = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let foe = summon(session, "plain", "C1", None)?;
            pass(session, "spellbook")?;
            let relic: Vec<_> = relic.into_iter().collect();
            state(session)["players"]["north"]["hand"]["spellbook"]
                .as_array()?
                .iter()
                .find(|held| held["cardId"] == card)?;
            assert_eq!(targets(session, card), relic, "nobody is disabled yet");
            cast(session, "doze", &foe)?;
            let mut both = relic.clone();
            both.push(foe.clone());
            assert_eq!(targets(session, card), sorted(both));
            cast(session, card, &foe)?;
            assert!(unit(session, &ally).is_some());
            assert_eq!(unit(session, &foe).is_none(), card == "shatter");
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn a_group_of_disabled_minions_is_read_when_the_step_runs() {
    let cards = json!({"doze":doze(), "sweep":magic(&json!({"effects":[{"op":"destroy",
        "recipients":{"query":{"area":{"realm":{}},"kind":"minion","disabled":true}}}]}))});
    let named = ["doze", "sweep", "plain"];
    scenario(&cards, &ATLAS, &deck(&named), |session| {
        play_site(session, "land", "C4")?;
        let asleep = summon(session, "plain", "C4", None)?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        let awake = summon(session, "plain", "C1", None)?;
        pass(session, "spellbook")?;
        cast(session, "doze", &asleep)?;
        cast(session, "sweep", &Value::Null)?;
        assert!(unit(session, &asleep).is_none());
        assert!(unit(session, &awake).is_some());
        checkpoint(session);
        Some(())
    });
}

fn mage(extra: &Value) -> Value {
    avatar(&json!({"activatedProgram":with(
        json!({"limit":"once-per-turn","program":{"effects":[{"op":"draw-card"}]}}), extra)}))
}

fn usable(session: &Session) -> bool {
    session
        .legal_actions()
        .unwrap()
        .iter()
        .any(|action| action.descriptor["kind"] == "activate-program")
}

#[test]
fn an_ability_can_need_two_elements_at_once() {
    let site = |element: &str| json!({"cardType":"site","elements":[element]});
    let both =
        json!({"requires":[{"affinity":"air","atLeast":1},{"affinity":"water","atLeast":1}]});
    let ability = mage(&both)["activatedProgram"].clone();
    for on_avatar in [true, false] {
        let mut cards = json!({"land":site("air"), "lake":site("water"),
            "adept":minion(&json!({"activatedProgram":ability}))});
        if on_avatar {
            cards = with(
                cards,
                &json!({"avatar":mage(&both),"adept":minion(&json!({}))}),
            );
        }
        let atlas = ["land", "lake", "land", "lake", "land", "lake"];
        cards["plain"] = minion(&json!({}));
        let spells = ["adept", "adept", "adept", "plain", "plain", "plain"];
        scenario(&cards, &atlas, &spells, |session| {
            play_site(session, "land", "C4")?;
            summon(session, "adept", "C4", None)?;
            assert!(!usable(session), "Air alone is not enough");
            pass(session, "atlas")?;
            play_site(session, "lake", "C1")?;
            assert!(!usable(session), "the enemy's Air does not count");
            pass(session, "atlas")?;
            play_site(session, "lake", "C3")?;
            assert!(usable(session));
            let mana = state(session)["players"]["north"]["mana"].clone();
            act(session, |d| d["kind"] == "activate-program")?;
            act(session, |d| d["kind"] == "choose-ability-draw")?;
            assert_eq!(state(session)["players"]["north"]["mana"], mana);
            assert!(!usable(session), "once each turn");
            checkpoint(session);
            Some(())
        });
    }
}

#[test]
fn shapes_that_are_not_settled_are_refused_at_load() {
    let need = |element: &str, at_least: u8| json!({"affinity":element,"atLeast":at_least});
    for (requires, expected) in [
        (json!([]), "at least two elements"),
        (json!([need("air", 2)]), "at least two elements"),
        (json!([need("air", 2), need("air", 1)]), "each element once"),
        (
            json!([need("air", 2), need("water", 0)]),
            "atLeast must be 1-20",
        ),
        (json!([need("air", 2), ["water", 2]]), "a list of objects"),
        (json!("air"), "a list of objects"),
    ] {
        refused(
            &json!({"avatar":mage(&json!({ "requires": requires }))}),
            expected,
        );
    }
    let program = |selection: &Value, effect: &Value| {
        let mut program = json!({"effects":[effect]});
        if !selection.is_null() {
            program["selection"] = selection.clone();
        }
        json!({ "plain": magic(&program) })
    };
    let named = |kind: &str, flag: bool| json!({"kind":"unit","unitKind":kind,"relation":"anywhere","disabled":flag});
    let destroy = json!({"op":"destroy","recipients":"target"});
    let sleepers = |extra: &Value| {
        let query = with(json!({"area":{"realm":{}},"disabled":true}), extra);
        json!({"op":"tap","recipients":{"query":query}})
    };
    let avatars = json!({"kind":"unit","unitKind":"avatar","relation":"anywhere"});
    for (cards, expected) in [
        (
            program(&avatars, &disable(&json!("target"))),
            "can be disabled",
        ),
        (
            program(
                &Value::Null,
                &disable(&json!({"query":{"area":{"realm":{}},"kind":"avatar"}})),
            ),
            "can be disabled",
        ),
        (program(&named("minion", false), &destroy), "must be true"),
        (
            program(&named("avatar", true), &disable(&json!("target"))),
            "disabled requires unitKind minion",
        ),
        (
            program(&Value::Null, &sleepers(&json!({}))),
            "disabled requires minion kind",
        ),
    ] {
        refused(&cards, expected);
    }
    refused(
        &json!({"plain":minion(&json!({"staticProgram":{"effects":[{"op":"mod-power","amount":1,
            "recipients":{"area":{"realm":{}},"kind":"minion","disabled":true}}]}}))}),
        "cannot use disabled",
    );
}
