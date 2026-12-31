//! A move is judged one step at a time from where the unit stands, Silence frees a minion from its
//! printed restraints, and a site that bars strong units reads average power.

#[path = "common/turn_programs.rs"]
mod turn_programs;

use serde_json::{Value, json};
use sorcery_engine::session::Session;
use turn_programs::{act, checkpoint, end_turn, minion, opened};

fn aura() -> Value {
    json!({"cardType":"aura","manaCost":0,"silenceMinionsAtAffectedSites":true,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0}})
}

/// North holds the minion and a silencing Aura; the third card fills the hand.
fn started(mover: &Value) -> Session {
    opened(
        &["mover", "aura", "plain"],
        &json!({"mover":mover, "aura":aura()}),
    )
}

fn draw_site(session: &mut Session) {
    act(session, |d| d["kind"] == "draw" && d["zone"] == "atlas");
}

fn play_site(session: &mut Session, cell: &str) {
    act(session, |d| d["kind"] == "play-site" && d["cell"] == cell);
}

/// South passes, playing a site if named, and north starts its next turn with a new site.
fn next_north_turn(session: &mut Session, south: Option<&str>, north: &str) {
    end_turn(session);
    draw_site(session);
    if let Some(cell) = south {
        play_site(session, cell);
    }
    end_turn(session);
    draw_site(session);
    play_site(session, north);
}

fn summon_at(session: &mut Session, card_id: &str, cell: &str) -> Value {
    act(session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == card_id && d["cell"] == cell
    })
    .0["cardInstanceId"]
        .clone()
}

fn silence(session: &mut Session, cells: [&str; 4]) {
    act(session, |d| {
        d["kind"] == "cast-aura"
            && cells
                .iter()
                .all(|cell| d.to_string().contains(&format!("\"{cell}\"")))
    });
}

/// Each path the unit may walk, as its cells joined by dashes.
fn paths(session: &Session, unit: &Value) -> Vec<String> {
    session
        .legal_actions()
        .unwrap()
        .into_iter()
        .filter(|action| {
            action.descriptor["kind"] == "move-and-attack"
                && action.descriptor["unitInstanceId"] == *unit
        })
        .map(|action| {
            action.descriptor["path"]
                .as_array()
                .unwrap()
                .iter()
                .map(|step| step["cell"].as_str().unwrap())
                .collect::<Vec<_>>()
                .join("-")
        })
        .collect()
}

fn has(paths: &[String], path: &str) -> bool {
    paths.iter().any(|candidate| candidate == path)
}

#[test]
fn silence_frees_a_minion_from_its_printed_restraints() {
    // Every site here is land, so Waterbound disables its minion until Silence removes it.
    for (restraint, held) in [
        (json!({"immobile":true}), vec!["C4"]),
        (json!({"waterbound":true}), vec![]),
    ] {
        let mut session = started(&minion(&restraint));
        let mover = summon_at(&mut session, "mover", "C4");
        next_north_turn(&mut session, Some("C1"), "C3");
        assert_eq!(paths(&session, &mover), held, "{restraint}");
        silence(&mut session, ["B3", "B4", "C3", "C4"]);
        assert!(has(&paths(&session, &mover), "C4-C3"), "{restraint}");
        checkpoint(&mut session);
    }
}

#[test]
fn entering_silence_ends_extra_movement_and_diagonal_steps() {
    let mut session = started(&minion(&json!({"airborne":true,"movementBonus":1})));
    let mover = summon_at(&mut session, "mover", "C4");
    next_north_turn(&mut session, Some("C1"), "C3");
    next_north_turn(&mut session, None, "C2");
    next_north_turn(&mut session, None, "B2");
    let free = paths(&session, &mover);
    assert!(has(&free, "C4-C3-C2") && has(&free, "C4-C3-B2"));

    silence(&mut session, ["B2", "B3", "C2", "C3"]);
    let stopped = paths(&session, &mover);
    assert!(has(&stopped, "C4-C3"));
    assert!(!stopped.iter().any(|path| path.starts_with("C4-C3-")));
    checkpoint(&mut session);
}

#[test]
fn leaving_silence_restores_extra_movement() {
    let mut session = started(&minion(&json!({"movementBonus":1})));
    next_north_turn(&mut session, Some("C1"), "C3");
    let mover = summon_at(&mut session, "mover", "C3");
    silence(&mut session, ["B3", "B4", "C3", "C4"]);
    next_north_turn(&mut session, None, "C2");
    let paths = paths(&session, &mover);
    assert!(has(&paths, "C3-C2-C1"));
    // The first step stayed inside Silence, so a second is not allowed.
    assert!(has(&paths, "C3-C4") && !has(&paths, "C3-C4-C3"));
    let (_, _) = act(&mut session, |d| {
        d["kind"] == "move-and-attack" && d["unitInstanceId"] == mover && d["to"]["cell"] == "C1"
    });
    checkpoint(&mut session);
}

#[test]
fn a_site_bars_strong_units_by_average_power_rounded_down() {
    let site = json!({"cardType":"site","elements":["earth"],
        "preventsUnitsWithPowerAtLeastFromEntering":3});
    for (attack, defense, enters) in [(4, 1, true), (3, 2, true), (4, 2, false), (1, 5, false)] {
        let session = opened(
            &["mover", "plain", "plain"],
            &json!({"mover":minion(&json!({"attack":attack,"defense":defense})),
                "plain":minion(&json!({"defense":1})), "site":site}),
        );
        let offered = session.legal_actions().unwrap().iter().any(|action| {
            action.descriptor["kind"] == "summon-minion" && action.descriptor["cardId"] == "mover"
        });
        assert_eq!(offered, enters, "{attack}/{defense}");
    }
}

#[test]
fn power_above_a_byte_still_lists_actions() {
    let grow = json!({"cardType":"magic","manaCost":0,
        "thresholds":{"air":0,"earth":0,"fire":0,"water":0},
        "effectProgram":{"effects":[{"op":"grant","duration":"this-turn","modifier":"power",
            "amount":200,"recipients":{"query":{"area":{"realm":{}},"kind":"minion"}}}]}});
    let mut session = opened(
        &["mover", "grow", "plain"],
        &json!({"mover":minion(&json!({"attack":100,"defense":100})), "grow":grow}),
    );
    let mover = summon_at(&mut session, "mover", "C4");
    next_north_turn(&mut session, Some("C1"), "C3");
    act(&mut session, |d| {
        d["kind"] == "cast-magic" && d["cardId"] == "grow"
    });
    assert!(has(&paths(&session, &mover), "C4-C3"));
    checkpoint(&mut session);
}

#[test]
fn a_spellcaster_that_needs_one_nearby_counts_itself_as_it_enters_and_moves() {
    let mut session = started(&minion(&json!({
        "disabledUnlessAdjacentAlliedSpellcaster":true, "movementBonus":2,
        "spellcaster":true, "ward":true})));
    next_north_turn(&mut session, Some("C1"), "C3");
    next_north_turn(&mut session, None, "C2");
    // C1 is two steps away from north's Avatar at C4 and next to nothing allied.
    let mover = summon_at(&mut session, "mover", "C1");
    assert_eq!(
        turn_programs::unit(&session, &mover).unwrap()["warded"],
        true
    );
    end_turn(&mut session);
    draw_site(&mut session);
    end_turn(&mut session);
    draw_site(&mut session);
    assert!(has(&paths(&session, &mover), "C1-C2-C3-C4"));
    checkpoint(&mut session);
}
