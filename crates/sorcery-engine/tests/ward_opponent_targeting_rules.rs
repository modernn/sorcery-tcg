//! Ward answers an opponent's targeting. A controller's own targeting passes it, and so does an
//! effect that taps minions without targeting them.

#[path = "common/turn_programs.rs"]
mod turn_programs;

use serde_json::{Value, json};
use sorcery_engine::contract::Receipt;
use sorcery_engine::session::Session;
use turn_programs::{act, checkpoint, end_turn, minion, opened, position, state, types, unit};

fn magic(key: &str, value: &Value) -> Value {
    json!({"cardType":"magic","manaCost":0, key:value,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}})
}

fn tap_all(controller: &str) -> Value {
    magic(
        "effectProgram",
        &json!({"effects":[{"op":"tap","recipients":{"query":{
            "area":{"realm":{}}, "kind":"minion", "controller":controller}}}]}),
    )
}

/// Only the named cards and south's: a manifest may not define a card no deck holds.
fn cards(north: &[&str; 3], south: &Value) -> Value {
    let mut all = json!({
        "own":minion(&json!({"ward":true})),
        "plain":south,
        "digger":minion(&json!({"spellcaster":true,"burrowing":true})),
        "drifter":minion(&json!({"spellcaster":true,"voidwalk":true})),
        "drown":magic("destroyMinionsAtWaterSiteWithinTwoSteps", &json!(true)),
        "raider":minion(&json!({"charge":true})),
        "return-minion":magic("returnTargetMinionToOwnerHand", &json!(true)),
        "return-site":magic("returnTargetSiteToOwnerHand", &json!(true)),
        "scout":minion(&json!({"spellcaster":true})),
        "silence":magic("silenceAndTapNearbyMinionThenMayDrawSpell", &json!(true)),
        "site":{"cardType":"site","elements":[if north.contains(&"digger") { "earth" } else { "water" }]},
        "tap-enemies":tap_all("enemy"),
        "tap-target":magic("tapTargetMinion", &json!(true)),
        "ward":magic("wardNearbyMinionOrSite", &json!(true)),
    });
    all.as_object_mut()
        .unwrap()
        .retain(|id, _| ["plain", "site"].contains(&id.as_str()) || north.contains(&id.as_str()));
    all
}

fn started(north: &[&str; 3], south: &Value) -> Session {
    opened(north, &cards(north, south))
}

fn summon_at(session: &mut Session, card_id: &str, cell: &str) -> Value {
    act(session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == card_id && d["cell"] == cell
    })
    .0["cardInstanceId"]
        .clone()
}

/// Passes to south, lets it open with a site at C1 and one more action, and passes back.
fn south_turn(session: &mut Session, action: impl Fn(&mut Session)) {
    end_turn(session);
    act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
    act(session, |d| d["kind"] == "play-site" && d["cell"] == "C1");
    action(session);
    end_turn(session);
    act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
}

fn site_at(session: &Session, cell: &str) -> Value {
    state(session)["realm"]["sites"][cell].clone()
}

fn cast_at_site(session: &mut Session, card_id: &str, site: &Value) -> Receipt {
    act(session, |d| {
        d["kind"] == "cast-magic"
            && d["cardId"] == card_id
            && d["targetSiteInstanceId"] == site["instanceId"]
    })
    .1
}

fn cast_at_minion(session: &mut Session, card_id: &str, target: &Value) -> Receipt {
    act(session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == card_id && d["target"]["instanceId"] == *target
    })
    .1
}

#[test]
fn an_untargeted_enemy_tap_taps_a_warded_minion_and_leaves_its_ward() {
    let mut session = started(
        &["tap-enemies", "tap-target", "own"],
        &minion(&json!({"ward":true})),
    );
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    act(&mut session, |d| {
        d["kind"] == "play-site" && d["cell"] == "C1"
    });
    let warded = summon_at(&mut session, "plain", "C1");
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    checkpoint(&mut session);

    // Targeting it breaks the Ward and leaves it ready.
    let mut targeted = session.clone();
    let receipt = cast_at_minion(&mut targeted, "tap-target", &warded);
    position(&receipt, "ward-broken");
    assert_eq!(unit(&targeted, &warded).unwrap()["warded"], false);
    assert_eq!(unit(&targeted, &warded).unwrap()["tapped"], false);

    let (_, receipt) = act(&mut session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == "tap-enemies"
    });
    position(&receipt, "minion-tapped");
    assert!(!types(&receipt).contains(&"ward-broken"));
    assert_eq!(unit(&session, &warded).unwrap()["warded"], true);
    assert_eq!(unit(&session, &warded).unwrap()["tapped"], true);
    checkpoint(&mut session);
}

#[test]
fn returning_a_warded_site_is_stopped_only_for_an_opponent() {
    let mut session = started(
        &["return-site", "ward", "own"],
        &magic("wardNearbyMinionOrSite", &json!(true)),
    );
    let own = site_at(&session, "C4");
    cast_at_site(&mut session, "ward", &own);
    assert_eq!(site_at(&session, "C4")["warded"], true);
    south_turn(&mut session, |session| {
        let site = site_at(session, "C1");
        cast_at_site(session, "plain", &site);
    });
    checkpoint(&mut session);

    let enemy = site_at(&session, "C1");
    assert_eq!(enemy["warded"], true);
    let mut opposing = session.clone();
    let receipt = cast_at_site(&mut opposing, "return-site", &enemy);
    position(&receipt, "ward-broken");
    assert!(!types(&receipt).contains(&"site-returned-to-hand"));
    assert_ne!(site_at(&opposing, "C1")["warded"], true);
    checkpoint(&mut opposing);

    let receipt = cast_at_site(&mut session, "return-site", &own);
    position(&receipt, "site-returned-to-hand");
    assert!(!types(&receipt).contains(&"ward-broken"));
    assert!(site_at(&session, "C4").is_null());
    checkpoint(&mut session);
}

#[test]
fn returning_a_warded_minion_is_stopped_only_for_an_opponent() {
    let mut session = started(
        &["return-minion", "own", "tap-target"],
        &minion(&json!({"ward":true})),
    );
    let own = summon_at(&mut session, "own", "C4");
    south_turn(&mut session, |session| {
        summon_at(session, "plain", "C1");
    });
    let enemy = state(&session)["realm"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["instanceId"] != own)
        .unwrap()["instanceId"]
        .clone();

    let mut opposing = session.clone();
    let receipt = cast_at_minion(&mut opposing, "return-minion", &enemy);
    position(&receipt, "ward-broken");
    assert_eq!(unit(&opposing, &enemy).unwrap()["warded"], false);

    let receipt = cast_at_minion(&mut session, "return-minion", &own);
    assert!(!types(&receipt).contains(&"ward-broken"));
    assert!(unit(&session, &own).is_none());
    checkpoint(&mut session);
}

#[test]
fn a_warded_water_site_stops_an_opponents_drowning() {
    for warded in [false, true] {
        let mut session = started(
            &["drown", "scout", "tap-target"],
            &magic("wardNearbyMinionOrSite", &json!(true)),
        );
        south_turn(&mut session, |session| {
            if warded {
                let site = site_at(session, "C1");
                cast_at_site(session, "plain", &site);
            }
        });
        // Only the scout is close enough to reach the site it stands on.
        let scout = summon_at(&mut session, "scout", "C1");
        let (_, receipt) = act(&mut session, |d| {
            d["kind"] == "cast-magic"
                && d["cardId"] == "drown"
                && d["targetLocation"]["cell"] == "C1"
        });
        assert_eq!(types(&receipt).contains(&"ward-broken"), warded);
        assert_eq!(unit(&session, &scout).is_some(), warded);
        assert_ne!(site_at(&session, "C1")["warded"], true);
        checkpoint(&mut session);
    }
}

#[test]
fn a_burrowed_caster_may_ward_the_site_above_but_not_a_minion_on_it() {
    let mut session = started(&["digger", "ward", "own"], &minion(&json!({})));
    let own = summon_at(&mut session, "own", "C4");
    let digger = act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == "digger" && d["region"] == "underground"
    })
    .0["cardInstanceId"]
        .clone();
    let site = site_at(&session, "C4");
    let choices: Vec<_> = session
        .legal_actions()
        .unwrap()
        .into_iter()
        .map(|action| action.descriptor)
        .filter(|d| {
            d["kind"] == "cast-magic" && d["cardId"] == "ward" && d["casterInstanceId"] == digger
        })
        .collect();
    assert!(!choices.iter().any(|d| d["target"]["instanceId"] == own));
    assert!(
        choices
            .iter()
            .any(|d| d["targetSiteInstanceId"] == site["instanceId"])
    );
    act(&mut session, |d| {
        d["kind"] == "cast-magic"
            && d["casterInstanceId"] == digger
            && d["targetSiteInstanceId"] == site["instanceId"]
    });
    assert_eq!(site_at(&session, "C4")["warded"], true);
    checkpoint(&mut session);
}

#[test]
fn a_ward_takes_an_undefended_strike_on_its_site() {
    for warded in [false, true] {
        let mut session = started(
            &["raider", "return-site", "tap-target"],
            &magic("wardNearbyMinionOrSite", &json!(true)),
        );
        south_turn(&mut session, |session| {
            if warded {
                let site = site_at(session, "C1");
                cast_at_site(session, "plain", &site);
            }
        });
        let raider = summon_at(&mut session, "raider", "C1");
        act(&mut session, |d| {
            d["kind"] == "move-and-attack"
                && d["unitInstanceId"] == raider
                && d["to"]["cell"] == "C1"
        });
        let site = site_at(&session, "C1")["instanceId"].clone();
        let (_, mut receipt) = act(&mut session, |d| d["target"]["instanceId"] == site);
        if state(&session)["phase"] == "defend" {
            receipt = act(&mut session, |d| d["kind"] == "close-defend").1;
        }
        position(&receipt, "undefended-site-struck");
        assert_eq!(types(&receipt).contains(&"ward-broken"), warded);
        assert_eq!(
            state(&session)["players"]["south"]["avatar"]["life"],
            if warded { 20 } else { 19 }
        );
        assert_ne!(site_at(&session, "C1")["warded"], true);
        checkpoint(&mut session);
    }
}

#[test]
fn a_caster_in_the_void_may_ward_a_nearby_site() {
    let mut session = started(&["drifter", "ward", "own"], &minion(&json!({})));
    let drifter = summon_at(&mut session, "drifter", "C4");
    south_turn(&mut session, |_| ());
    act(&mut session, |d| {
        d["kind"] == "move-and-attack"
            && d["unitInstanceId"] == drifter
            && d["to"]["region"] == "void"
    });
    if state(&session)["phase"] == "attack" {
        act(&mut session, |d| d["kind"] == "decline-attack");
    }
    assert_eq!(unit(&session, &drifter).unwrap()["region"], "void");
    let site = site_at(&session, "C4");
    act(&mut session, |d| {
        d["kind"] == "cast-magic"
            && d["cardId"] == "ward"
            && d["casterInstanceId"] == drifter
            && d["targetSiteInstanceId"] == site["instanceId"]
    });
    assert_eq!(site_at(&session, "C4")["warded"], true);
    checkpoint(&mut session);
}

#[test]
fn stealth_does_not_hide_an_enemy_minion_from_an_untargeted_ward() {
    let mut session = started(
        &["ward", "tap-target", "own"],
        &minion(&json!({"stealth":true})),
    );
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    act(&mut session, |d| {
        d["kind"] == "play-site" && d["cell"] == "C1"
    });
    let hidden = summon_at(&mut session, "plain", "C4");
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    assert!(!session.legal_actions().unwrap().iter().any(|action| {
        action.descriptor["cardId"] == "tap-target"
            && action.descriptor["target"]["instanceId"] == hidden
    }));
    cast_at_minion(&mut session, "ward", &hidden);
    let warded = unit(&session, &hidden).unwrap();
    assert_eq!(warded["warded"], true);
    assert_eq!(warded["stealthed"], true);
    checkpoint(&mut session);
}

#[test]
fn drowning_passes_the_casters_own_site_ward_but_spends_the_minions() {
    let mut session = started(&["drown", "ward", "own"], &minion(&json!({})));
    let own = summon_at(&mut session, "own", "C4");
    let site = site_at(&session, "C4");
    cast_at_site(&mut session, "ward", &site);
    let (_, receipt) = act(&mut session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == "drown" && d["targetLocation"]["cell"] == "C4"
    });
    // Any destruction spends a minion's own Ward, whoever causes it.
    let broken: Vec<_> = receipt
        .events
        .iter()
        .filter(|event| event.event_type == "ward-broken")
        .map(|event| event.payload["instanceId"].clone())
        .collect();
    assert_eq!(broken, std::slice::from_ref(&own));
    assert_eq!(unit(&session, &own).unwrap()["warded"], false);
    assert_eq!(site_at(&session, "C4")["warded"], true);
    checkpoint(&mut session);
}

/// North wards its site and may defend it; south attacks it with `attacker`.
fn attack_on_a_warded_site(attacker: &Value, defended: bool) -> (Session, Receipt, Value) {
    let mut session = started(&["ward", "own", "tap-target"], attacker);
    let own = summon_at(&mut session, "own", "C4");
    let site = site_at(&session, "C4");
    cast_at_site(&mut session, "ward", &site);
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    act(&mut session, |d| {
        d["kind"] == "play-site" && d["cell"] == "C1"
    });
    let attacker_id = summon_at(&mut session, "plain", "C4");
    act(&mut session, |d| {
        d["kind"] == "move-and-attack"
            && d["unitInstanceId"] == attacker_id
            && d["to"]["cell"] == "C4"
    });
    let (_, mut receipt) = act(&mut session, |d| {
        d["target"]["instanceId"] == site["instanceId"]
    });
    if defended {
        act(&mut session, |d| {
            d["kind"] == "defend" && d["unitInstanceId"] == own
        });
    }
    if state(&session)["phase"] == "defend" {
        receipt = act(&mut session, |d| d["kind"] == "close-defend").1;
    }
    checkpoint(&mut session);
    (session, receipt, attacker_id)
}

#[test]
fn only_a_strike_that_would_damage_the_site_uses_up_its_ward() {
    for (attack, breaks) in [(0, false), (2, true)] {
        let (session, receipt, attacker) = attack_on_a_warded_site(
            &minion(&json!({"attack":attack,"charge":true,"stealth":true})),
            false,
        );
        position(&receipt, "undefended-site-struck");
        assert_eq!(types(&receipt).contains(&"ward-broken"), breaks);
        assert_eq!(site_at(&session, "C4")["warded"] == true, !breaks);
        // Attacking ends Stealth either way, and no life is lost.
        assert_eq!(unit(&session, &attacker).unwrap()["stealthed"], false);
        assert_eq!(state(&session)["players"]["north"]["avatar"]["life"], 20);
    }
}

#[test]
fn a_defended_attack_leaves_the_sites_ward() {
    let (session, receipt, _) =
        attack_on_a_warded_site(&minion(&json!({"attack":2,"charge":true})), true);
    position(&receipt, "fight-started");
    assert!(!types(&receipt).contains(&"undefended-site-struck"));
    assert_eq!(site_at(&session, "C4")["warded"], true);
    assert_eq!(state(&session)["players"]["north"]["avatar"]["life"], 20);
}

#[test]
fn a_minions_ward_stops_the_silence_but_not_the_draw_after_it() {
    let mut session = started(
        &["silence", "scout", "tap-target"],
        &minion(&json!({"ward":true})),
    );
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    act(&mut session, |d| {
        d["kind"] == "play-site" && d["cell"] == "C1"
    });
    let enemy = summon_at(&mut session, "plain", "C4");
    end_turn(&mut session);
    act(&mut session, |d| {
        d["kind"] == "draw" && d["zone"] == "atlas"
    });
    let (_, receipt) = act(&mut session, |d| {
        d["cardId"] == "silence"
            && d["target"]["instanceId"] == enemy
            && d["drawZone"] == "spellbook"
    });
    assert!(position(&receipt, "ward-broken") < position(&receipt, "spell-drawn"));
    assert_eq!(unit(&session, &enemy).unwrap()["warded"], false);
    assert_eq!(unit(&session, &enemy).unwrap()["tapped"], false);
    checkpoint(&mut session);
}
