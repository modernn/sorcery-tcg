//! Destroying, banishing, discarding and bringing back that only a card or two do. Every
//! definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, checkpoint, choose, event, manifest, minion, pass, play_site, scenario, spell,
    state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn special(what: &str) -> Value {
    json!({"op":"special","what":what})
}

fn magic(effects: &Value) -> Value {
    spell(
        "magic",
        &json!({"rarity":"elite","effectProgram":{"effects":effects}}),
    )
}

fn relic(extra: &Value) -> Value {
    common::with(
        spell(
            "artifact",
            &json!({"staticProgram":{"effects":[
                {"op":"mod-power","amount":1,"recipients":"bearer"}]}}),
        ),
        extra,
    )
}

fn zap() -> Value {
    spell(
        "magic",
        &json!({"effectProgram":{"selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
            "effects":[{"op":"damage","recipients":"target","amount":9}]}}),
    )
}

fn cast(session: &mut Session, card: &str) -> Option<Events> {
    act(session, |d| {
        d["kind"].as_str().unwrap().starts_with("cast-") && d["cardId"] == card
    })
    .map(|(_, events)| events)
}

fn cast_at(session: &mut Session, card: &str, target: &Value) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card && d["target"]["instanceId"] == *target
    })
    .map(|(_, events)| events)
}

fn card(session: &mut Session, id: &Value) -> Option<Events> {
    act(session, |d| {
        d["kind"] == "choose-ability-card" && d["cardInstanceId"] == *id
    })
    .map(|(_, events)| events)
}

fn count(session: &Session, seat: &str, zone: &str) -> usize {
    state(session)["players"][seat][zone]
        .as_array()
        .unwrap()
        .len()
}

fn hand(session: &Session, seat: &str) -> usize {
    let hand = state(session)["players"][seat]["hand"].clone();
    hand["atlas"].as_array().unwrap().len() + hand["spellbook"].as_array().unwrap().len()
}

fn decks(card: &str) -> [&str; 6] {
    [card, "plain", card, "plain", card, "plain"]
}

#[test]
fn everything_goes_but_the_avatars() {
    let cards = json!({"end":magic(&json!([special("destroy-everything")])),
        "relic":relic(&json!({}))});
    scenario(
        &cards,
        &LAND,
        &["end", "plain", "relic", "plain", "end", "relic"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            let plain = summon(session, "plain", "C4", None)?;
            cast(session, "relic")?;
            cast(session, "end")?;
            assert!(unit(session, &plain).is_none());
            let realm = state(session)["realm"].clone();
            assert!(realm["artifacts"].as_array().is_none_or(Vec::is_empty));
            assert!(
                realm["sites"]["C4"]["cardId"].is_null()
                    && realm["sites"]["C1"]["cardId"].is_null()
            );
            assert_eq!(count(session, "north", "cemetery"), 4);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn only_the_noble_fall_and_every_rarity_must_be_known() {
    let cards = |plain: &str| {
        json!({"revolt":magic(&json!([special("destroy-noble")])),
            "king":minion(&json!({"rarity":"unique"})),
            "plain":minion(&json!({"rarity":plain,"ordinary":true})),
            "land":{"cardType":"site","elements":["earth"],"rarity":"elite"}})
    };
    scenario(
        &cards("ordinary"),
        &LAND,
        &["king", "plain", "revolt", "plain", "king", "revolt"],
        |session| {
            play_site(session, "land", "C4")?;
            let plain = summon(session, "plain", "C4", None)?;
            let king = summon(session, "king", "C4", None)?;
            cast(session, "revolt")?;
            assert!(unit(session, &king).is_none());
            assert!(unit(session, &plain).is_some());
            assert!(state(session)["realm"]["sites"]["C4"]["cardId"].is_null());
            checkpoint(session);
            Some(())
        },
    );
    let mut unknown = cards("ordinary");
    unknown["king"] = minion(&json!({}));
    let decks = ["king", "plain", "revolt", "plain", "king", "revolt"];
    assert!(Session::new(&manifest(1, &unknown, &LAND, &decks)).is_err());
}

#[test]
fn fire_reaches_below_and_ash_kills_whoever_goes_there() {
    let ash = json!({"cardType":"site","elements":["fire"],
        "staticProgram":{"effects":[special("kill-below-near")]}});
    let cards = json!({"fire":magic(&json!([special("destroy-below"),
        {"op":"damage","amount":2,"recipients":{"query":{"area":{"realm":{"region":"surface"}},"kind":"minion"}}}])),
        "mole":minion(&json!({"burrowing":true})),"ash":ash});
    scenario(
        &cards,
        &["land", "ash", "land", "ash", "land", "ash"],
        &["mole", "plain", "fire", "plain", "mole", "fire"],
        |session| {
            play_site(session, "land", "C4")?;
            let mole = summon(session, "mole", "C4", Some("underground"))?;
            let plain = summon(session, "plain", "C4", None)?;
            cast(session, "fire")?;
            assert!(unit(session, &mole).is_none());
            assert_eq!(unit(session, &plain)?["damage"], 2);
            checkpoint(session);
            Some(())
        },
    );
    scenario(
        &cards,
        &["land", "ash", "land", "ash", "land", "ash"],
        &["mole", "plain", "fire", "mole", "mole", "fire"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            let mole = summon(session, "mole", "C4", Some("underground"))?;
            let above = summon(session, "mole", "C4", None)?;
            play_site(session, "ash", "C3")?;
            assert!(unit(session, &mole).is_none());
            assert!(unit(session, &above).is_some());
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn random_losses_hit_artifacts_and_hands() {
    let cards = json!({
        "imp":minion(&json!({"genesisProgram":{"effects":[special("destroy-random-artifact")]}})),
        "relic":relic(&json!({})),
        "pooka":minion(&json!({"deathriteProgram":{"effects":[special("opponent-discards-random")]}})),
        "jester":minion(&json!({"atEndOfControllerTurnProgram":{"effects":[special("near-avatars-discard-random")]}})),
        "zap":zap()});
    scenario(
        &cards,
        &LAND,
        &["imp", "relic", "pooka", "jester", "zap", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            cast(session, "relic")?;
            summon(session, "imp", "C4", None)?;
            assert!(
                state(session)["realm"]["artifacts"]
                    .as_array()
                    .is_none_or(Vec::is_empty)
            );
            checkpoint(session);
            Some(())
        },
    );
    scenario(
        &cards,
        &LAND,
        &["imp", "relic", "pooka", "jester", "zap", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let pooka = summon(session, "pooka", "C4", None)?;
            let before = hand(session, "south");
            cast_at(session, "zap", &pooka)?;
            assert_eq!(hand(session, "south"), before - 1);
            assert_eq!(count(session, "south", "cemetery"), 1);
            summon(session, "jester", "C4", None)?;
            let mine = hand(session, "north");
            act(session, |d| d["kind"] == "end-turn")?;
            assert_eq!(hand(session, "north"), mine - 1);
            assert_eq!(count(session, "south", "cemetery"), 1);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_stolen_spell_comes_back_when_the_thief_leaves() {
    let cards = json!({"zap":zap(),
        "thief":minion(&json!({"genesisProgram":{"effects":[special("steal-random-spell")]}}))});
    scenario(
        &cards,
        &LAND,
        &["thief", "zap", "thief", "zap", "thief", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let before = hand(session, "south");
            let thief = summon(session, "thief", "C4", None)?;
            assert_eq!(hand(session, "south"), before - 1);
            checkpoint(session);
            cast_at(session, "zap", &thief)?;
            assert_eq!(hand(session, "south"), before);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn arms_nearby_may_all_be_destroyed() {
    let forge = json!({"cardType":"site","elements":["fire"],"genesisProgram":{"effects":[
        {"op":"may","then":1}, special("destroy-arms-near")]}});
    let cards = json!({"forge":forge,"sword":relic(&json!({"subtypes":["Weapon"]})),
        "orb":relic(&json!({"subtypes":["Relic"]}))});
    scenario(
        &cards,
        &["land", "forge", "land", "forge", "land", "forge"],
        &["sword", "orb", "sword", "orb", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            cast(session, "sword")?;
            cast(session, "orb")?;
            play_site(session, "forge", "C3")?;
            act(session, |d| {
                d["kind"] == "choose-ability-may" && d["accept"] == true
            })?;
            let left = state(session)["realm"]["artifacts"].clone();
            assert_eq!(left.as_array().unwrap().len(), 1);
            assert!(left.to_string().contains("orb"));
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn a_lord_may_banish_a_site_without_an_avatar() {
    let cards = json!({"lord":minion(&json!({"voidwalk":true,"atEndOfControllerTurnProgram":{"effects":[
        {"op":"choose-site","area":"adjacent-without-avatar"},{"op":"may","then":1},
        special("banish-site")]}}))});
    scenario(&cards, &LAND, &decks("lord"), |session| {
        play_site(session, "land", "C4")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        pass(session, "atlas")?;
        play_site(session, "land", "C3")?;
        let plain = summon(session, "plain", "C3", None)?;
        let lord = summon(session, "lord", "C4", None)?;
        act(session, |d| d["kind"] == "end-turn")?;
        // The avatar's own site is out of the question.
        assert!(choose(session, "C4").is_none());
        let _ = choose(session, "C3");
        act(session, |d| {
            d["kind"] == "choose-ability-may" && d["accept"] == true
        })?;
        let realm = state(session)["realm"].clone();
        assert!(realm["sites"]["C3"].is_null() && realm["rubble"]["C3"].is_null());
        assert!(unit(session, &plain).is_none());
        assert!(unit(session, &lord).is_some());
        assert_eq!(count(session, "north", "cemetery"), 0);
        checkpoint(session);
        Some(())
    });
}

#[test]
fn cards_of_one_cemetery_are_banished_three_at_most() {
    let pyre = json!({"cardType":"site","elements":["fire"],"genesisProgram":{"effects":[
        {"op":"choose-card","from":"any-cemetery","cards":{},"optional":true},
        {"op":"move-card","to":"banished"},
        {"op":"choose-card","from":"same-cemetery","cards":{},"optional":true},
        {"op":"move-card","to":"banished"}]}});
    let cards =
        json!({"pyre":pyre,"zap":zap(),"end":magic(&json!([special("destroy-everything")]))});
    scenario(
        &cards,
        &["land", "pyre", "land", "pyre", "land", "pyre"],
        &["zap", "plain", "zap", "plain", "zap", "end"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            let plain = summon(session, "plain", "C4", None)?;
            cast_at(session, "zap", &plain)?;
            play_site(session, "pyre", "C3")?;
            card(session, &plain)?;
            assert_eq!(count(session, "north", "cemetery"), 1);
            let zap = state(session)["players"]["north"]["cemetery"][0]["instanceId"].clone();
            card(session, &zap)?;
            assert_eq!(count(session, "north", "cemetery"), 0);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn only_this_turns_dead_come_back() {
    let cards = json!({"zap":zap(),"healer":minion(&json!({"genesisProgram":{"effects":[
        {"op":"choose-card","from":"own-dead-this-turn","cards":{"kind":"minion"},"optional":true},
        {"op":"move-card","to":"hand"}]}}))});
    for wait in [false, true] {
        scenario(
            &cards,
            &LAND,
            &["healer", "plain", "zap", "plain", "healer", "zap"],
            |session| {
                play_site(session, "land", "C4")?;
                let plain = summon(session, "plain", "C4", None)?;
                cast_at(session, "zap", &plain)?;
                if wait {
                    pass(session, "atlas")?;
                    play_site(session, "land", "C1")?;
                    pass(session, "atlas")?;
                }
                summon(session, "healer", "C4", None)?;
                assert_eq!(card(session, &plain).is_some(), !wait);
                assert_eq!(
                    count(session, "north", "cemetery"),
                    if wait { 2 } else { 1 }
                );
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn legends_go_back_into_the_decks() {
    let cards = json!({"legacy":magic(&json!([
        {"op":"choose-card","from":"own-cemetery","cards":{"rarity":"unique"},"optional":true},
        special("shuffle-in-card"), {"op":"draw-card"}])),
        "zap":common::with(zap(), &json!({"rarity":"elite"})),
        "plain":minion(&json!({"rarity":"unique"})),
        "land":{"cardType":"site","elements":["earth"],"rarity":"ordinary","ordinary":true}});
    scenario(
        &cards,
        &LAND,
        &["legacy", "plain", "zap", "plain", "legacy", "zap"],
        |session| {
            play_site(session, "land", "C4")?;
            let plain = summon(session, "plain", "C4", None)?;
            cast_at(session, "zap", &plain)?;
            let before = count(session, "north", "spellbook");
            cast(session, "legacy")?;
            card(session, &plain)?;
            assert_eq!(count(session, "north", "spellbook"), before + 1);
            checkpoint(session);
            act(session, |d| d["kind"] == "choose-ability-draw")?;
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn each_player_raises_one_of_their_own() {
    let yard = json!({"cardType":"site","elements":["earth"],"genesisProgram":{"effects":[
        {"op":"choose-card","from":"own-cemetery","cards":{"kind":"minion"},"optional":true,"byOpponent":true},
        special("hold-card"),
        {"op":"choose-card","from":"own-cemetery","cards":{"kind":"minion"},"optional":true},
        special("raise-both")]}});
    scenario(
        &json!({"yard":yard,"zap":zap()}),
        &["land", "yard", "land", "yard", "land", "yard"],
        &["zap", "plain", "zap", "plain", "zap", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let theirs = summon(session, "plain", "C1", None)?;
            pass(session, "spellbook")?;
            let mine = summon(session, "plain", "C4", None)?;
            cast_at(session, "zap", &mine)?;
            cast_at(session, "zap", &theirs)?;
            play_site(session, "yard", "C3")?;
            assert!(card(session, &mine).is_none());
            card(session, &theirs)?;
            checkpoint(session);
            card(session, &mine)?;
            assert_eq!(unit(session, &mine)?["location"], "C3");
            assert_eq!(unit(session, &theirs)?["controller"], "south");
            assert_eq!(state(session)["decisionSeat"], "north");
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn the_opponent_must_match_each_sacrifice() {
    let step = |kind: &str| {
        vec![
            json!({"op":"choose-card","from":"own-realm","cards":{"kind":kind},"optional":true}),
            special("sacrifice-card-or-skip"),
            json!({"op":"choose-card","from":"own-realm","cards":{"kind":kind},"byOpponent":true}),
            special("sacrifice-card"),
        ]
    };
    let effects = [step("minion"), step("artifact")].concat();
    let cards = json!({"grief":magic(&json!(effects))});
    for give in [true, false] {
        scenario(&cards, &LAND, &decks("grief"), |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let theirs = summon(session, "plain", "C1", None)?;
            pass(session, "atlas")?;
            let mine = summon(session, "plain", "C4", None)?;
            cast(session, "grief")?;
            assert!(card(session, &theirs).is_none());
            let picked = if give { mine.clone() } else { Value::Null };
            let events = card(session, &picked)?;
            assert_eq!(event(&events, "minion-sacrificed").is_some(), give);
            assert_eq!(unit(session, &mine).is_none(), give);
            assert_eq!(unit(session, &theirs).is_none(), give);
            checkpoint(session);
            Some(())
        });
    }
}
