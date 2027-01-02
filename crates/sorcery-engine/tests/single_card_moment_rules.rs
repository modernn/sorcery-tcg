//! Abilities set off by casting, killing, fighting or coming up. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, avatar, checkpoint, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn step(what: &str) -> Value {
    json!({"op":"special","what":what})
}

fn when(moment: &str, effects: &Value) -> Value {
    json!({"when":{moment:{}},"program":{"effects":effects}})
}

fn cast(session: &mut Session, card: &str) -> Option<common::Events> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card
    })
    .map(|(_, events)| events)
}

fn answer(session: &mut Session, yes: bool) -> Option<()> {
    act(session, |d| {
        d["kind"] == "choose-ability-may" && d["accept"] == yes
    })
    .or_else(|| act(session, |d| d["kind"] == "choose-may" && d["accept"] == yes))
    .map(|_| ())
}

fn life(session: &Session, seat: &str) -> u64 {
    state(session)["players"][seat]["avatar"]["life"]
        .as_u64()
        .unwrap()
}

fn attack(session: &mut Session, who: &Value, to: &str, foe: &Value) -> Option<()> {
    act(session, |d| {
        d["kind"] == "move-and-attack" && d["unitInstanceId"] == *who && d["to"]["cell"] == to
    })?;
    act(session, |d| {
        d["kind"] == "declare-attack" && d["target"]["instanceId"] == *foe
    })?;
    while act(session, |d| d["kind"] == "close-defend").is_some() {}
    Some(())
}

#[test]
fn a_ring_answers_its_bearers_spells() {
    let ring = json!({"cardType":"artifact","elements":["earth"],"manaCost":0,"subtypes":["Relic"],
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0},
        "whenProgram":when("caster-casts", &json!([{"op":"choose-unit","relation":"nearby","targets":true,"optional":true},
            step("done-unless-chosen"),
            {"op":"damage","recipients":"chosen","amount":1},
            {"op":"heal","who":"controller","amount":1}]))});
    let pain = spell(
        "magic",
        &json!({"effectProgram":{"effects":[
        {"op":"lose-life","who":"controller","amount":5}]}}),
    );
    scenario(
        &json!({"ring":ring, "pain":pain}),
        &LAND,
        &["ring", "pain", "plain", "ring", "pain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let prey = summon(session, "plain", "C4", None)?;
            act(session, |d| {
                d["kind"] == "cast-artifact" && d["bearer"]["kind"] == "avatar"
            })?;
            cast(session, "pain")?;
            checkpoint(session);
            act(session, |d| {
                d["kind"] == "choose-ability" && d["target"]["instanceId"] == prey
            })?;
            assert_eq!(unit(session, &prey)?["damage"], 1);
            assert_eq!(life(session, "north"), 16);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn casting_or_coming_up_sets_off_a_site_again() {
    let river = json!({"cardType":"site","elements":["water"],"subtypes":["River"],
        "genesisProgram":{"effects":[{"op":"lose-life","who":"opponent","amount":1}]}});
    let muse = minion(
        &json!({"spellcaster":true,"whenProgram":when("caster-casts", &json!([
        {"op":"choose-site","area":"river-near-source"}, {"op":"may","then":1}, step("set-off-genesis")]))}),
    );
    let noop = spell(
        "magic",
        &json!({"effectProgram":{"effects":[
        {"op":"heal","who":"controller","amount":1}]}}),
    );
    scenario(
        &json!({"river":river, "muse":muse, "noop":noop}),
        &["river", "land", "river", "land", "river", "land"],
        &["muse", "noop", "plain", "muse", "noop", "plain"],
        |session| {
            play_site(session, "river", "C4")?;
            assert_eq!(life(session, "south"), 19);
            let muse = summon(session, "muse", "C4", None)?;
            act(session, |d| {
                d["kind"] == "cast-magic" && d["casterInstanceId"] == muse
            })?;
            checkpoint(session);
            common::choose(session, "C4")?;
            answer(session, true)?;
            assert_eq!(life(session, "south"), 18);
            checkpoint(session);
            play_site(session, "land", "B4");
            Some(())
        },
    );
}

#[test]
fn killing_what_it_attacks_rewards_the_avatar() {
    let mage = avatar(
        &json!({"attack":4,"whenProgram":when("kills-in-attack", &json!([
        {"op":"may","then":1}, {"op":"draw","zone":"spellbook","count":1}]))}),
    );
    for defense in [3, 9] {
        scenario(
            &json!({"avatar":mage, "foe":minion(&json!({"defense":defense}))}),
            &LAND,
            &["foe", "plain", "foe", "plain", "foe", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                pass(session, "atlas")?;
                play_site(session, "land", "C1")?;
                let foe = summon(session, "foe", "C4", None)?;
                pass(session, "atlas")?;
                let hand = |session: &Session| {
                    state(session)["players"]["north"]["hand"]["spellbook"]
                        .as_array()
                        .map_or(0, Vec::len)
                };
                let before = hand(session);
                act(session, |d| {
                    d["kind"] == "move-and-attack" && d["to"]["cell"] == "C4"
                })?;
                act(session, |d| {
                    d["kind"] == "declare-attack" && d["target"]["instanceId"] == foe
                })?;
                while act(session, |d| d["kind"] == "close-defend").is_some() {}
                assert_eq!(answer(session, true).is_some(), defense == 3);
                assert_eq!(hand(session), before + usize::from(defense == 3));
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn the_first_fight_of_a_turn_untaps_the_knight() {
    let knight = minion(&json!({"defense":9,"charge":true,
        "whenProgram":when("first-fight", &json!([step("untap-source")]))}));
    scenario(
        &json!({"knight":knight, "foe":minion(&json!({"defense":9}))}),
        &LAND,
        &["knight", "foe", "plain", "knight", "foe", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let foe = summon(session, "foe", "C4", None)?;
            pass(session, "atlas")?;
            let knight = summon(session, "knight", "C4", None)?;
            attack(session, &knight, "C4", &foe)?;
            assert_eq!(unit(session, &knight)?["tapped"], false);
            checkpoint(session);
            attack(session, &knight, "C4", &foe)?;
            assert_eq!(unit(session, &knight)?["tapped"], true);
            checkpoint(session);
            Some(())
        },
    );
}

#[test]
fn only_one_strike_is_doubled() {
    let surge = spell(
        "magic",
        &json!({"effectProgram":{"effects":[step("double-next-strike")]}}),
    );
    scenario(
        &json!({"surge":surge, "foe":minion(&json!({"attack":0,"defense":9})),
            "plain":minion(&json!({"charge":true}))}),
        &LAND,
        &["surge", "foe", "plain", "plain", "surge", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            let foe = summon(session, "foe", "C4", None)?;
            pass(session, "atlas")?;
            let one = summon(session, "plain", "C4", None)?;
            let two = summon(session, "plain", "C4", None)?;
            cast(session, "surge")?;
            attack(session, &one, "C4", &foe)?;
            assert_eq!(unit(session, &foe)?["damage"], 2);
            checkpoint(session);
            attack(session, &two, "C4", &foe)?;
            assert_eq!(unit(session, &foe)?["damage"], 3);
            Some(())
        },
    );
}

#[test]
fn coming_up_sets_off_a_desert() {
    let desert = json!({"cardType":"site","elements":["fire"],"subtypes":["Desert"],
        "genesisProgram":{"effects":[{"op":"lose-life","who":"opponent","amount":1}]}});
    let mummy = minion(
        &json!({"burrowing":true,"charge":true,"whenProgram":when("comes-up", &json!([
        {"op":"choose-site","area":"desert-near-source"}, {"op":"may","then":1}, step("set-off-genesis")]))}),
    );
    scenario(
        &json!({"desert":desert, "mummy":mummy, "land":{"cardType":"site","elements":["earth"]}}),
        &["desert", "land", "desert", "land", "desert", "land"],
        &["mummy", "plain", "mummy", "plain", "mummy", "plain"],
        |session| {
            play_site(session, "desert", "C4")?;
            let mummy = summon(session, "mummy", "C4", Some("underground"))?;
            act(session, |d| {
                d["kind"] == "move-and-attack"
                    && d["unitInstanceId"] == mummy
                    && d["to"] == json!({"cell":"C4","region":"surface"})
            })?;
            act(session, |d| d["kind"] == "decline-attack");
            common::choose(session, "C4")?;
            answer(session, true)?;
            assert_eq!(life(session, "south"), 18);
            checkpoint(session);
            Some(())
        },
    );
}
