//! Continuous effects that hold only while something on the board or about the turn is so.
//! Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{act, checkpoint, minion, pass, play_site, scenario, spell, summon};
use serde_json::{Value, json};
use sorcery_engine::contract::Seat;
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn boosted(condition: &Value) -> Value {
    minion(&json!({"staticProgram":{"condition":condition,
        "effects":[{"op":"mod-power","amount":2,"recipients":"self"}]}}))
}

fn power(session: &Session, id: &Value) -> i64 {
    session.public_view(Seat::North).unwrap()["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["instanceId"] == *id)
        .unwrap()["attack"]
        .as_i64()
        .unwrap()
}

fn two_sites(session: &mut Session) -> Option<()> {
    play_site(session, "land", "C4")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C1")?;
    pass(session, "atlas")?;
    play_site(session, "land", "C3").map(|_| ())
}

#[test]
fn power_on_the_opponents_turn() {
    let cards = json!({"knight":boosted(&json!("enemy-turn"))});
    scenario(
        &cards,
        &LAND,
        &["knight", "knight", "plain", "plain", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let knight = summon(session, "knight", "C4", None)?;
            let own = power(session, &knight);
            pass(session, "atlas")?;
            checkpoint(session);
            assert_eq!(power(session, &knight), own + 2);
            Some(())
        },
    );
}

#[test]
fn power_while_alone_in_front() {
    let cards = json!({"van":boosted(&json!("alone-furthest-forward"))});
    scenario(
        &cards,
        &LAND,
        &["van", "van", "plain", "plain", "plain", "plain"],
        |session| {
            two_sites(session)?;
            let back = summon(session, "van", "C4", None)?;
            let base = power(session, &back);
            let front = summon(session, "van", "C3", None)?;
            assert_eq!(power(session, &front), base + 2);
            assert_eq!(power(session, &back), base);
            let _ = summon(session, "plain", "C3", None)?;
            assert_eq!(power(session, &front), base);
            Some(())
        },
    );
}

#[test]
fn power_after_losing_life_and_while_a_card_is_dead() {
    let cards = json!({
        "imp":boosted(&json!("lost-life-this-turn")),
        "boar":boosted(&json!({"any-cemetery-has":"prick"})),
        "prick":spell("magic", &json!({"effectProgram":{"effects":[
            {"op":"lose-life","amount":1,"who":"controller"}]}}))});
    scenario(
        &cards,
        &LAND,
        &["imp", "boar", "prick", "plain", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let imp = summon(session, "imp", "C4", None)?;
            let boar = summon(session, "boar", "C4", None)?;
            let base = power(session, &imp);
            assert_eq!(power(session, &boar), base);
            act(session, |d| d["kind"] == "cast-magic")?;
            checkpoint(session);
            assert_eq!(power(session, &imp), base + 2);
            assert_eq!(power(session, &boar), base + 2);
            pass(session, "atlas")?;
            assert_eq!(power(session, &imp), base);
            assert_eq!(power(session, &boar), base + 2);
            Some(())
        },
    );
}

#[test]
fn nothing_without_an_allied_ward_beside_it() {
    let cards = json!({
        "ghost":minion(&json!({"staticProgram":{"condition":"no-allied-ward-adjacent",
            "effects":[{"op":"no-power","recipients":"self"}]}})),
        "saint":minion(&json!({"ward":true}))});
    scenario(
        &cards,
        &LAND,
        &["ghost", "saint", "plain", "plain", "plain", "plain"],
        |session| {
            two_sites(session)?;
            let ghost = summon(session, "ghost", "C4", None)?;
            assert_eq!(power(session, &ghost), 0);
            summon(session, "saint", "C3", None)?;
            assert!(power(session, &ghost) > 0);
            Some(())
        },
    );
}

#[test]
fn a_root_below_holds_whoever_stands_above() {
    let cards = json!({
        "root":minion(&json!({"burrowing":true,"staticProgram":{"effects":[
            {"op":"suppress","how":"disabled","recipients":{
                "area":"above-source","kind":"minion"}}]}}))});
    scenario(
        &cards,
        &LAND,
        &["root", "root", "plain", "plain", "plain", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let plain = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            let moves = |session: &Session| {
                session.legal_actions().unwrap().iter().any(|action| {
                    action.descriptor["kind"] == "begin-movement"
                        && action
                            .descriptor
                            .to_string()
                            .contains(plain.as_str().unwrap())
                })
            };
            let before = session
                .legal_actions()
                .unwrap()
                .iter()
                .filter(|a| a.descriptor.to_string().contains(plain.as_str().unwrap()))
                .count();
            assert!(before > 0);
            summon(session, "root", "C4", Some("underground"))?;
            checkpoint(session);
            let after = session
                .legal_actions()
                .unwrap()
                .iter()
                .filter(|a| {
                    a.descriptor["unitInstanceId"] == plain
                        || a.descriptor["minionInstanceId"] == plain
                })
                .count();
            assert_eq!(after, 0);
            assert!(!moves(session));
            Some(())
        },
    );
}
