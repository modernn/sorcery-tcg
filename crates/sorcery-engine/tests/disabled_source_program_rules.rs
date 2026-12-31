//! A minion that is disabled partway through its own ability deals no more damage with it, while
//! the operations the players or the game carry out still happen.

#[path = "common/turn_programs.rs"]
mod turn_programs;

use serde_json::{Value, json};
use turn_programs::{
    act, checkpoint, draw_spell, end_turn, minion, opened, position, state, types, unit,
};

fn disable_here(exclude_source: bool) -> Value {
    json!({"op":"disable","duration":"until-your-next-turn","recipients":{"query":{
        "area":"source","kind":"minion","excludeSource":exclude_source}}})
}

fn damage(recipients: &Value) -> Value {
    json!({"op":"damage","amount":2,"recipients":{"query":recipients}})
}

#[test]
fn a_minion_that_disables_itself_deals_no_later_damage_but_still_draws() {
    let enemy_avatar = json!({"area":{"realm":{}},"kind":"avatar","controller":"enemy"});
    for spares_itself in [true, false] {
        let mut source = minion(&json!({}));
        source["genesisProgram"] = json!({"effects":[
            damage(&enemy_avatar), disable_here(spares_itself), damage(&enemy_avatar),
            draw_spell()]});
        let mut session = opened(&["source", "plain", "plain"], &json!({"source":source}));
        let (summon, receipt) = act(&mut session, |d| {
            d["kind"] == "summon-minion" && d["cardId"] == "source" && d["cell"] == "C4"
        });
        assert!(unit(&session, &summon["cardInstanceId"]).is_some());
        let life = state(&session)["players"]["south"]["avatar"]["life"].clone();
        assert_eq!(life, if spares_itself { 16 } else { 18 });
        position(&receipt, "spell-drawn");
        checkpoint(&mut session);
    }
}

#[test]
fn a_turn_trigger_that_disables_its_own_minion_deals_no_later_damage_but_still_draws() {
    let enemy_avatar = json!({"area":{"realm":{}},"kind":"avatar","controller":"enemy"});
    for (timing, turns) in [
        ("atEndOfControllerTurnProgram", 1),
        ("atStartOfControllerTurnProgram", 2),
    ] {
        for spares_itself in [true, false] {
            let mut source = minion(&json!({}));
            source[timing] = json!({"effects":[
                damage(&enemy_avatar), disable_here(spares_itself), damage(&enemy_avatar),
                draw_spell()]});
            let mut session = opened(&["source", "plain", "plain"], &json!({"source":source}));
            act(&mut session, |d| {
                d["kind"] == "summon-minion" && d["cardId"] == "source" && d["cell"] == "C4"
            });
            let mut receipt = end_turn(&mut session);
            if turns == 2 {
                act(&mut session, |d| {
                    d["kind"] == "draw" && d["zone"] == "atlas"
                });
                act(&mut session, |d| {
                    d["kind"] == "play-site" && d["cell"] == "C1"
                });
                receipt = end_turn(&mut session);
            }
            let life = state(&session)["players"]["south"]["avatar"]["life"].clone();
            assert_eq!(life, if spares_itself { 16 } else { 18 }, "{timing}");
            position(&receipt, "spell-drawn");
            checkpoint(&mut session);
        }
    }
}

#[test]
fn a_spell_deals_its_damage_after_disabling_its_caster() {
    let everyone = json!({"area":{"realm":{}},"kind":"minion"});
    let mut session = opened(
        &["spell", "caster", "plain"],
        &json!({
            "caster":minion(&json!({"spellcaster":true})),
            "spell":{"cardType":"magic","manaCost":0,
                "thresholds":{"air":0,"earth":0,"fire":0,"water":0},
                "effectProgram":{"effects":[
                    {"op":"disable","duration":"until-your-next-turn",
                        "recipients":{"query":everyone}},
                    damage(&everyone)]}},
        }),
    );
    let caster = act(&mut session, |d| {
        d["kind"] == "summon-minion" && d["cardId"] == "caster" && d["cell"] == "C4"
    })
    .0["cardInstanceId"]
        .clone();
    let (_, receipt) = act(&mut session, |d| {
        d["cardId"] == "spell" && d["casterInstanceId"] == caster
    });
    assert!(types(&receipt).contains(&"magic-damage-allocated"));
    assert_eq!(unit(&session, &caster).unwrap()["damage"], 2);
    checkpoint(&mut session);
}
