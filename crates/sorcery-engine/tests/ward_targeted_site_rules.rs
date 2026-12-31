//! A site's Ward stops what an opponent's spell would do at a site it targets. A spell that only
//! chooses its location passes the Ward, and whatever does not depend on the site still happens.

#[path = "common/turn_programs.rs"]
mod turn_programs;

use serde_json::{Value, json};
use sorcery_engine::contract::Receipt;
use sorcery_engine::session::Session;
use turn_programs::{act, checkpoint, end_turn, minion, opened, position, state, types, unit};

const UNRAVEL: &str = "destroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps";

fn magic(key: &str) -> Value {
    json!({"cardType":"magic","manaCost":0, key:true,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}})
}

struct Cast {
    ally: Value,
    receipt: Receipt,
    session: Session,
}

impl Cast {
    fn ward_broke(&self) -> bool {
        types(&self.receipt).contains(&"ward-broken")
    }

    fn site_is_warded(&self) -> bool {
        state(&self.session)["realm"]["sites"]["C1"]["warded"] == true
    }

    fn ally(&self) -> Option<Value> {
        unit(&self.session, &self.ally)
    }
}

/// South owns C1 and may ward it. North then summons an ally at `ally_cell` and casts the spell
/// with this fact at C1.
fn cast_at_enemy_site(fact: &str, element: &str, ally_cell: &str, warded: bool) -> Cast {
    // Only the spell that looks for Undead needs one. Undead are Evil, which cannot be warded.
    let mut ally = minion(&json!({"burrowing":true,"spellcaster":true}));
    if fact == UNRAVEL {
        ally["undead"] = json!(true);
    }
    let mut session = opened(
        &["spell", "ally", "ally"],
        &json!({
            "ally":ally,
            "plain":magic("wardNearbyMinionOrSite"),
            "site":{"cardType":"site","elements":[element]},
            "spell":magic(fact),
        }),
    );
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    act(&mut session, |d| {
        d["kind"] == "play-site" && d["cell"] == "C1"
    });
    let site = state(&session)["realm"]["sites"]["C1"]["instanceId"].clone();
    if warded {
        act(&mut session, |d| d["targetSiteInstanceId"] == site);
    }
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    if ally_cell == "C2" {
        // North needs a site beside C1 first.
        act(&mut session, |d| {
            d["kind"] == "play-site" && d["cell"] == "C3"
        });
        for _ in 0..2 {
            end_turn(&mut session);
            act(&mut session, |d| {
                d["kind"] == "draw" && d["zone"] == "atlas"
            });
        }
        act(&mut session, |d| {
            d["kind"] == "play-site" && d["cell"] == "C2"
        });
    }
    let ally = act(&mut session, |d| {
        d["kind"] == "summon-minion"
            && d["cardId"] == "ally"
            && d["cell"] == ally_cell
            && d["region"] != "underground"
    })
    .0["cardInstanceId"]
        .clone();
    checkpoint(&mut session);
    let (_, receipt) = act(&mut session, |d| {
        d["kind"] == "cast-magic"
            && d["targetLocation"]["cell"] == "C1"
            && (d["ally"].is_null() || d["ally"]["instanceId"] == ally)
            && (d["target"].is_null() || d["target"]["instanceId"] == ally)
            && d["drawZone"] != "atlas"
    });
    position(&receipt, "magic-resolved");
    checkpoint(&mut session);
    Cast {
        ally,
        receipt,
        session,
    }
}

#[test]
fn a_ward_keeps_a_teleporting_ally_where_it_stands() {
    for warded in [false, true] {
        let cast = cast_at_enemy_site("teleportAllyToTargetSite", "earth", "C4", warded);
        assert_eq!(cast.ward_broke(), warded);
        assert!(!cast.site_is_warded());
        let cell = if warded { "C4" } else { "C1" };
        assert_eq!(cast.ally().unwrap()["location"], cell);
    }
}

#[test]
fn a_ward_keeps_everything_on_the_site_from_being_buried() {
    for warded in [false, true] {
        let cast = cast_at_enemy_site(
            "burrowAllMinionsAndArtifactsAtTargetLandSite",
            "earth",
            "C1",
            warded,
        );
        assert_eq!(cast.ward_broke(), warded);
        assert!(!cast.site_is_warded());
        let region = if warded { "surface" } else { "underground" };
        assert_eq!(cast.ally().unwrap()["region"], region);
    }
}

#[test]
fn a_ward_keeps_the_casters_minions_there_from_being_warded() {
    for warded in [false, true] {
        let cast = cast_at_enemy_site(
            "wardEachAlliedMinionAtTargetWaterSite",
            "water",
            "C1",
            warded,
        );
        assert_eq!(cast.ward_broke(), warded);
        assert!(!cast.site_is_warded());
        assert_eq!(cast.ally().unwrap()["warded"] == true, !warded);
    }
}

#[test]
fn a_ward_stops_the_pull_but_not_the_draw_after_it() {
    for warded in [false, true] {
        let cast = cast_at_enemy_site(
            "pullAdjacentAbovegroundUnitToTargetWaterSiteThenDrawSpell",
            "water",
            "C2",
            warded,
        );
        assert_eq!(cast.ward_broke(), warded);
        assert!(!cast.site_is_warded());
        let cell = if warded { "C2" } else { "C1" };
        assert_eq!(cast.ally().unwrap()["location"], cell);
        position(&cast.receipt, "spell-drawn");
    }
}

#[test]
fn a_location_that_is_only_chosen_passes_the_sites_ward() {
    let cast = cast_at_enemy_site(UNRAVEL, "earth", "C1", true);
    assert!(!cast.ward_broke());
    assert!(cast.site_is_warded());
    assert!(cast.ally().is_none());
}

#[test]
fn casting_at_your_own_warded_site_keeps_its_ward() {
    let mut session = opened(
        &["spell", "ward", "ally"],
        &json!({
            "ally":minion(&json!({})),
            "site":{"cardType":"site","elements":["water"]},
            "spell":magic("wardEachAlliedMinionAtTargetWaterSite"),
            "ward":magic("wardNearbyMinionOrSite"),
        }),
    );
    let ally = act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == "ally" && d["cell"] == "C4"
    })
    .0["cardInstanceId"]
        .clone();
    act(&mut session, |d| {
        d["cardId"] == "ward" && !d["targetSiteInstanceId"].is_null()
    });
    let (_, receipt) = act(&mut session, |d| {
        d["cardId"] == "spell" && d["targetLocation"]["cell"] == "C4"
    });
    assert!(!types(&receipt).contains(&"ward-broken"));
    assert_eq!(unit(&session, &ally).unwrap()["warded"], true);
    assert_eq!(state(&session)["realm"]["sites"]["C4"]["warded"], true);
    checkpoint(&mut session);
}
