//! Abilities that trigger when something happens elsewhere. Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, minion, pass, play_site, scenario, spell, state, summon, unit, with,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn drain() -> Value {
    json!({"effects":[{"op":"lose-life","who":"opponent","amount":1}]})
}

fn when(moment: &Value, program: &Value) -> Value {
    json!({"whenProgram":{"when":moment,"program":program}})
}

fn zap(amount: u8) -> Value {
    spell(
        "magic",
        &json!({"effectProgram":{"selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},
            "effects":[{"op":"damage","recipients":"target","amount":amount}]}}),
    )
}

fn life(session: &Session, seat: &str) -> i64 {
    state(session)["players"][seat]["avatar"]["life"]
        .as_i64()
        .unwrap()
}

fn cast_at(session: &mut Session, card: &str, target: &Value) -> Option<()> {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card && d["target"]["instanceId"] == *target
    })
    .map(|_| ())
}

#[test]
fn a_death_nearby_sets_it_off_and_gives_its_place() {
    let bone = with(minion(&json!({"token":true})), &json!({"manaCost":null}));
    let cards = json!({
        "mourner":minion(&when(&json!({"minion-dies-nearby":{}}), &json!({"effects":[
            {"op":"lose-life","who":"opponent","amount":1},
            {"op":"summon-token","token":"bone","count":1,"destination":"chosen-location"}]}))),
        "bone":bone, "zap":zap(9)});
    scenario(
        &cards,
        &LAND,
        &["mourner", "zap", "zap", "zap", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let _ = summon(session, "mourner", "C4", None)?;
            let fallen = summon(session, "plain", "C4", None)?;
            cast_at(session, "zap", &fallen)?;
            checkpoint(session);
            assert_eq!(life(session, "south"), 19);
            let units = state(session)["realm"]["units"].as_array().unwrap().clone();
            assert!(units.iter().any(|unit| unit["cardId"] == "bone"));
            Some(())
        },
    );
}

#[test]
fn its_own_death_and_a_distant_one_do_not() {
    let cards = json!({
        "mourner":minion(&when(&json!({"minion-dies-nearby":{}}), &drain())), "zap":zap(9)});
    scenario(
        &cards,
        &LAND,
        &["mourner", "zap", "zap", "zap", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let mourner = summon(session, "mourner", "C4", None)?;
            cast_at(session, "zap", &mourner)?;
            assert_eq!(life(session, "south"), 20);
            Some(())
        },
    );
}

#[test]
fn damage_sets_it_off_each_time_but_not_when_it_kills() {
    let cards = json!({
        "zealot":minion(&when(&json!({"source-damaged":{}}), &drain())),
        "sting":zap(1), "zap":zap(9)});
    scenario(
        &cards,
        &LAND,
        &["zealot", "sting", "zap", "zealot", "sting", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let zealot = summon(session, "zealot", "C4", None)?;
            cast_at(session, "sting", &zealot)?;
            assert_eq!(life(session, "south"), 19);
            cast_at(session, "zap", &zealot)?;
            assert!(unit(session, &zealot).is_none());
            // Its source is gone before it starts.
            assert_eq!(life(session, "south"), 19);
            Some(())
        },
    );
}

#[test]
fn only_the_opponents_draws_count() {
    let cards = json!({
        "rival":minion(&when(&json!({"player-draws":{"opponent":true}}), &drain())),
        "envy":minion(&when(&json!({"player-draws":{"opponent":true}}), &json!({"effects":[
            {"op":"if","condition":{"opponent-holds-more-cards":true},"then":1},
            {"op":"lose-life","who":"opponent","amount":5}]})))});
    scenario(
        &cards,
        &LAND,
        &["rival", "envy", "rival", "envy", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let _ = summon(session, "rival", "C4", None)?;
            let _ = summon(session, "envy", "C4", None)?;
            pass(session, "atlas")?;
            checkpoint(session);
            assert_eq!(life(session, "south"), 14);
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            assert_eq!(life(session, "south"), 14);
            Some(())
        },
    );
}

#[test]
fn a_magic_on_one_ally_wards_it() {
    let cards = json!({
        "book":spell("artifact", &when(&json!({"bearer-casts-magic-on-ally":{}}),
            &json!({"effects":[{"op":"give-ward","recipients":"chosen"}]}))),
        "sting":zap(1)});
    scenario(
        &cards,
        &LAND,
        &["book", "sting", "sting", "book", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let ally = summon(session, "plain", "C4", None)?;
            act(session, |d| {
                d["cardId"] == "book" && d["bearer"]["kind"] == "avatar"
            })?;
            cast_at(session, "sting", &ally)?;
            assert_eq!(unit(session, &ally).unwrap()["warded"], true);
            Some(())
        },
    );
}

#[test]
fn a_genesis_asks_who_has_fewer_sites() {
    let cards = json!({
        "spring":{"cardType":"site","elements":["water"],"genesisProgram":{"effects":[
            {"op":"if","condition":{"fewer-sites-than-opponent":true},"then":1},
            {"op":"draw","zone":"atlas","count":3}]}}});
    let hand = |session: &Session, seat: &str| {
        state(session)["players"][seat]["hand"]["atlas"]
            .as_array()
            .expect("a hand")
            .len()
    };
    scenario(
        &cards,
        &["spring", "spring", "spring", "land", "land", "land"],
        &["plain"; 6],
        |session| {
            play_site(session, "spring", "C4")?;
            pass(session, "spellbook")?;
            let before = hand(session, "south");
            play_site(session, "spring", "C1")?;
            // One each: no fewer.
            assert_eq!(hand(session, "south"), before - 1);
            pass(session, "spellbook")?;
            play_site(session, "land", "C3")?;
            pass(session, "spellbook")?;
            Some(())
        },
    );
}

#[test]
fn a_replaced_site_of_the_opponent_gives_the_turn_back() {
    let cards = json!({
        "asker":{"cardType":"site","elements":["earth"],"genesisProgram":{"effects":[
            {"op":"choose-unit","kind":"minion","alliedOnly":true,"relation":"nearby"},
            {"op":"give-ward","recipients":"chosen"}]}},
        "renew":spell("magic", &json!({"effectProgram":{"effects":[
            {"op":"replace-sites","sites":"column-forward"}]}}))});
    scenario(
        &cards,
        &["asker", "asker", "asker", "asker", "asker", "land"],
        &["renew", "plain", "plain", "plain", "plain", "renew"],
        |session| {
            play_site(session, "asker", "C4")?;
            pass(session, "spellbook")?;
            play_site(session, "asker", "C1")?;
            let _ = summon(session, "plain", "C1", None)?;
            let _ = summon(session, "plain", "C1", None)?;
            pass(session, "spellbook")?;
            act(session, |d| d["kind"] == "cast-magic")?;
            act(session, |d| d["kind"] == "choose-ability")?;
            checkpoint(session);
            assert_eq!(state(session)["decisionSeat"], "north");
            pass(session, "spellbook").expect("north ends the turn");
            Some(())
        },
    );
}

#[test]
fn what_is_not_worked_out_is_refused() {
    for (moment, program) in [
        (json!({"minion-dies-nearby":{"ally":true}}), drain()),
        (json!({"bearer-casts-magic-on-ally":{}}), drain()),
        (
            json!({"source-damaged":{}}),
            json!({"effects":[{"op":"give-ward","recipients":"chosen"}]}),
        ),
        (
            json!({"source-damaged":{}}),
            json!({"effects":[{"op":"untap","recipients":"source"}]}),
        ),
    ] {
        let cards = json!({"bad":minion(&when(&moment, &program))});
        let text = common::manifest(1, &cards, &LAND, &["bad"; 6]);
        assert!(Session::new(&text).is_err(), "{moment}");
    }
}
