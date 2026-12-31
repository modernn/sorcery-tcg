//! The whole ability of a tapping avatar that floods a site near its body of water and holds
//! down every minion there that cannot submerge. Every fixture definition is synthetic.

#[path = "common/site_scenarios.rs"]
mod common;

use common::{
    Events, act, avatar, checkpoint, choose, event, minion, offered, pass, play_site, scenario,
    state, summon, unit,
};
use serde_json::{Value, json};
use sorcery_engine::session::Session;

const MIXED: [&str; 6] = ["lake", "land", "lake", "land", "lake", "land"];

fn cards() -> Value {
    let there = json!({"query":{"area":"chosen-site","kind":"minion","withoutKeyword":"submerge"}});
    json!({
        "avatar":avatar(&json!({"activatedProgram":{"cost":[{"cost":"tap"}],"program":{"effects":[
            {"op":"choose-site","area":"near-source-body-of-water"},
            {"op":"flood-site","site":"chosen","duration":"until-used-again"},
            {"op":"tap","recipients":there},
            {"op":"skip-next-untap","recipients":there}]}}})),
        "lake":{"cardType":"site","elements":["water"]},
        "swimmer":minion(&json!({"submerge":true})),
    })
}

fn activate(session: &mut Session) -> Option<Events> {
    act(session, |d| d["kind"] == "activate-program").map(|(_, events)| events)
}

fn tapped(session: &Session, id: &Value) -> bool {
    unit(session, id).expect("a unit in the realm")["tapped"] == true
}

#[test]
fn it_floods_and_holds_down_both_sides_for_one_untap() {
    let spells = ["plain", "swimmer", "plain"];
    scenario(&cards(), &MIXED, &spells, |session| {
        play_site(session, "lake", "C4")?;
        assert!(activate(session).is_none(), "playing the site tapped it");
        let mine = summon(session, "plain", "C4", None)?;
        let swimmer = summon(session, "swimmer", "C4", None)?;
        pass(session, "atlas")?;
        play_site(session, "land", "C1")?;
        let theirs = summon(session, "plain", "C4", None)?;
        pass(session, "atlas")?;
        let events = activate(session)?;
        assert_eq!(event(&events, "ability-activated")?["tapped"], true);
        assert_eq!(offered(session), ["C4"]);
        checkpoint(session);
        choose(session, "C4")?;
        let avatar = |session: &Session| state(session)["players"]["north"]["avatar"].clone();
        assert_eq!(avatar(session)["tapped"], true);
        assert!(tapped(session, &mine) && tapped(session, &theirs));
        assert!(!tapped(session, &swimmer), "it has Submerge");
        checkpoint(session);

        pass(session, "atlas")?;
        assert!(tapped(session, &theirs), "it skips this untap");
        pass(session, "atlas")?;
        assert!(tapped(session, &mine), "it skips this untap");
        assert_eq!(avatar(session)["tapped"], false, "avatars untap as usual");
        checkpoint(session);
        pass(session, "atlas")?;
        assert!(!tapped(session, &theirs));
        pass(session, "atlas")?;
        assert!(!tapped(session, &mine));
        assert_eq!(state(session)["siteFloods"].as_array()?.len(), 1);
        checkpoint(session);
        Some(())
    });
}

#[test]
fn out_of_water_it_may_still_be_used_for_nothing() {
    scenario(
        &cards(),
        &MIXED,
        &["plain", "swimmer", "plain"],
        |session| {
            play_site(session, "land", "C4")?;
            let mine = summon(session, "plain", "C4", None)?;
            pass(session, "atlas")?;
            play_site(session, "land", "C1")?;
            pass(session, "atlas")?;
            let events = activate(session)?;
            assert_eq!(event(&events, "ability-activated")?["tapped"], true);
            assert!(event(&events, "site-flooded").is_none());
            assert_eq!(state(session)["phase"], "main");
            assert!(!tapped(session, &mine));
            assert!(activate(session).is_none(), "the tap was paid");
            checkpoint(session);
            Some(())
        },
    );
}
