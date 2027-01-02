//! An Aura that shelters its sites for a round, and one that erupts as its controller's turn starts.
//! Every definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    act, checkpoint, event, minion, pass, play_site, scenario, spell, state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const LAND: [&str; 6] = ["land"; 6];

fn cast(session: &mut Session, card: &str, cell: &str) -> Option<()> {
    act(session, |d| {
        d["kind"] == "cast-aura"
            && d["cardId"] == card
            && d["cells"].as_array().unwrap().iter().any(|at| at == cell)
    })
    .map(|_| ())
}

fn auras(session: &Session) -> usize {
    state(session)["realm"]["auras"]
        .as_array()
        .map_or(0, Vec::len)
}

#[test]
fn sheltered_sites_and_units_are_not_attacked_for_one_round() {
    let shelter = spell(
        "aura",
        &json!({"shelterAffectedSitesUntilControllerTurn":true}),
    );
    for cast_it in [true, false] {
        scenario(
            &json!({"shelter":shelter,"raider":minion(&json!({"charge":true}))}),
            &LAND,
            &["shelter", "raider", "plain", "shelter", "raider", "plain"],
            |session| {
                play_site(session, "land", "C4")?;
                let guard = summon(session, "plain", "C4", None)?;
                if cast_it {
                    cast(session, "shelter", "C4")?;
                }
                pass(session, "spellbook")?;
                play_site(session, "land", "C1")?;
                let raider = summon(session, "raider", "C4", None)?;
                act(session, |d| {
                    d["unitInstanceId"] == raider || d["attackerInstanceId"] == raider
                })?;
                checkpoint(session);
                let attacks = session
                    .legal_actions()
                    .unwrap()
                    .iter()
                    .any(|action| action.descriptor["kind"] == "declare-attack");
                assert_eq!(attacks, !cast_it);
                if !cast_it {
                    return Some(());
                }
                while act(session, |d| {
                    d["kind"] != "end-turn" && d["kind"].as_str().unwrap().contains("decline")
                })
                .is_some()
                {}
                let seen = pass(session, "atlas")?;
                assert_eq!(auras(session), 0, "{seen:#?}");
                assert!(unit(session, &guard).is_some());
                checkpoint(session);
                Some(())
            },
        );
    }
}

#[test]
fn an_eruption_burns_outward_and_destroys_its_own_site() {
    let eruption = spell("aura", &json!({"atStartOfControllerTurnErupt":[5,3,1]}));
    let tough = minion(&json!({"defense":9,"burrowing":true}));
    let hurt = |session: &Session, id: &Value| {
        unit(session, id).map(|unit| unit["damage"].as_i64().unwrap_or(0))
    };
    scenario(
        &json!({"eruption":eruption,"tough":tough}),
        &LAND,
        &["eruption", "tough", "tough", "plain", "tough", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            pass(session, "spellbook")?;
            play_site(session, "land", "C1")?;
            pass(session, "spellbook")?;
            play_site(session, "land", "B4")?;
            let centre = summon(session, "tough", "B4", Some("underground"))?;
            let near = summon(session, "tough", "C4", Some("underground"))?;
            let far = summon(session, "plain", "C1", None)?;
            cast(session, "eruption", "B4")?;
            pass(session, "atlas")?;
            play_site(session, "land", "C2")?;
            assert_eq!(auras(session), 1, "only its controller's turn sets it off");
            let (_, events) = act(session, |d| d["kind"] == "end-turn")?;
            assert!(event(&events, "site-destroyed").is_some());
            assert_eq!(hurt(session, &centre), None);
            assert_eq!(hurt(session, &near), Some(3), "{events:#?}");
            assert_eq!(hurt(session, &far), Some(0));
            assert_eq!(auras(session), 0);
            let now = state(session);
            assert_eq!(now["realm"]["sites"]["B4"]["rubble"], true);
            assert_eq!(now["players"]["north"]["avatar"]["life"], 17);
            assert_eq!(now["phase"], "draw");
            checkpoint(session);
            Some(())
        },
    );
}
