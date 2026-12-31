//! Damage of one element that a minion turns into power, against other damage of the same
//! moment, a Ward, and the loss of its abilities.
use super::*;
use crate::synthetic::selfplay_manifest_with;

fn effect() -> Value {
    json!({"op":"replace-damage","recipients":"self","from":{"element":"fire"},
        "with":{"gain":"power","amount":1,"duration":"this-turn"}})
}

fn fixture(effects: &Value, other: &Value) -> Result<Game, GameError> {
    let encoded = selfplay_manifest_with(319, |m| {
        let zero = json!({"earth":0,"fire":0,"water":0,"air":0});
        let spell = |kind: &str, extra: &Value| {
            let mut card = json!({"cardType":kind,"manaCost":0,"thresholds":zero});
            let fields = card.as_object_mut().unwrap();
            fields.extend(extra.as_object().unwrap().clone());
            card
        };
        m["cards"] = json!({
            "avatar":{"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false},
            "site":{"cardType":"site","elements":["earth"]},
            "volcano":{"cardType":"site","elements":["fire"]},
            "phoenix":spell("minion", &json!({"attack":2,"defense":2,"elements":["fire"],
                "staticProgram":{"effects":effects}})),
            "mixed":spell("minion", &json!({"attack":1,"defense":1,"elements":["fire","air"]})),
            "threshold":spell("minion", &json!({"attack":1,"defense":1,
                "thresholds":{"earth":0,"fire":1,"water":0,"air":0}})),
            "framed":spell("magic", &json!({"elements":["fire"],"drawSpells":1})),
            "aura":spell("aura", &json!({"elements":["fire"],"affectedSitesAreFlooded":true})),
            "other":spell("minion", other),
        });
        for seat in ["north", "south"] {
            m["decks"][seat] = json!({"avatar":"avatar",
                "atlas":["site","site","site","volcano","volcano","volcano"],
                "spellbook":["phoenix","phoenix","phoenix","phoenix","mixed","threshold",
                    "framed","aura","other"]});
        }
    });
    let mut game = Game::from_manifest_json(&encoded)?;
    let player = &mut game.position.players[0];
    let phoenix = game.rules.cards.iter().position(|c| c.id == "phoenix");
    let card = [&mut player.hand_spellbook, &mut player.spellbook]
        .into_iter()
        .find_map(|zone| {
            zone.iter()
                .position(|card| Some(usize::from(card.card_id.0)) == phoenix)
                .map(|index| zone.remove(index))
        })
        .unwrap();
    game.position.units.push(
        SummonPlacement {
            card,
            controller: Seat::North,
            lance_count: 0,
            location: Cell::parse("C3").unwrap(),
            occupied_cells: None,
            region: Region::Surface,
            stealthed: false,
            warded: false,
        }
        .into_unit(),
    );
    Ok(game)
}

fn game() -> Game {
    fixture(
        &json!([effect()]),
        &json!({"attack":1,"defense":1,"elements":[]}),
    )
    .unwrap()
}

/// Deals the hits as one moment, each Lethal, and names what died.
fn deal(game: &mut Game, hits: &[(u16, &str)]) -> (Vec<u16>, bool, Vec<&'static str>) {
    let sources: Vec<_> = hits
        .iter()
        .map(|(amount, name)| {
            let index = game.rules.cards.iter().position(|card| card.id == *name);
            let source = UnitDamageSource {
                card: CardId(index.unwrap().try_into().unwrap()),
                origin: DamageOrigin::Other,
                current_power: 0,
                lethal: false,
            };
            (*amount, source)
        })
        .collect();
    let id = game.position.units[0].card.instance_id.clone();
    let mut events = Vec::new();
    let mut log = OutcomeLog::Record(&mut events);
    let result = game
        .apply_simultaneous_unit_damage(UnitKind::Minion, Seat::North, &id, &sources, &mut log)
        .unwrap();
    let dead = game
        .finish_damage_group(Vec::new(), Vec::new(), &mut log)
        .unwrap();
    let seen = ["damage-replaced", "damage-dealt", "ward-broken"]
        .into_iter()
        .filter(|kind| events.iter().any(|(event, _)| event == kind))
        .collect();
    (result.dealt_by_source, !dead.minions.is_empty(), seen)
}

fn power(game: &Game) -> u16 {
    game.minion_current_stats(&game.position.units[0])
        .unwrap()
        .1
}

#[test]
fn each_source_of_the_element_gives_power_once_whatever_it_would_have_dealt() {
    for (name, expected) in [
        ("volcano", 1),
        ("mixed", 1),
        ("threshold", 1),
        ("framed", 1),
        ("aura", 1),
        ("phoenix", 1),
        ("site", 0),
        ("avatar", 0),
        ("other", 0),
    ] {
        let mut game = game();
        let (dealt, dead, seen) = deal(&mut game, &[(1, name)]);
        assert_eq!(dealt, [1 - expected], "{name}");
        assert_eq!(power(&game), 2 + expected, "{name}");
        assert!(!dead, "{name}");
        let event = if expected == 1 {
            "damage-replaced"
        } else {
            "damage-dealt"
        };
        assert_eq!(seen, [event], "{name}");
    }
    let mut game = game();
    assert_eq!(
        deal(&mut game, &[(9, "volcano"), (0, "mixed"), (3, "mixed")]).0,
        [0; 3]
    );
    assert_eq!(power(&game), 4, "one for each source that would have dealt");
    assert_eq!(game.position.units[0].damage, 0);
}

#[test]
fn the_power_counts_before_deaths_from_the_same_moment() {
    let mut saved = game();
    let (dealt, dead, _) = deal(&mut saved, &[(2, "other"), (5, "mixed")]);
    assert_eq!((dealt, dead, power(&saved)), (vec![2, 0], false, 3));
    let (_, dead, _) = deal(&mut game(), &[(3, "other"), (5, "mixed")]);
    assert!(dead, "one more power is not enough");
}

#[test]
fn a_ward_answers_only_what_is_left() {
    let mut game = game();
    game.position.units[0].warded = true;
    let (_, _, seen) = deal(&mut game, &[(3, "mixed")]);
    assert_eq!(seen, ["damage-replaced"]);
    assert!(game.position.units[0].warded);
    let (dealt, dead, seen) = deal(&mut game, &[(3, "mixed"), (9, "other")]);
    assert_eq!((dealt, dead), (vec![0, 0], false));
    assert_eq!(seen, ["damage-replaced", "damage-dealt", "ward-broken"]);
    assert_eq!(power(&game), 4);
}

#[test]
fn without_its_abilities_it_is_hurt_but_keeps_power_it_gained() {
    let mut game = game();
    deal(&mut game, &[(1, "mixed")]);
    let id = game.position.units[0].card.instance_id.clone();
    game.position.units[0]
        .temporary_modifiers
        .grant(TemporaryModifierKind::Silence, 1, id);
    let (dealt, dead, _) = deal(&mut game, &[(2, "mixed")]);
    assert_eq!((dealt, dead, power(&game)), (vec![2], false, 3));
}

#[test]
fn a_card_with_unlisted_elements_is_refused_unless_its_threshold_answers() {
    let error = fixture(&json!([effect()]), &json!({"attack":1,"defense":1}))
        .err()
        .unwrap();
    assert!(error.to_string().contains("list its elements"), "{error}");
}

#[test]
fn unsupported_shapes_are_refused_at_load() {
    let with = |field: &str, value: Value| {
        let mut effect = effect();
        effect[field] = value;
        json!([effect])
    };
    let gain = |amount: Value| json!({"gain":"power","amount":amount,"duration":"this-turn"});
    let other = json!({"attack":1,"defense":1,"elements":[]});
    for (effects, expected) in [
        (with("from", json!({"element":"smoke"})), "element"),
        (with("from", json!({})), "missing field"),
        (
            with("from", json!({"element":"fire","site":{}})),
            "unknown field",
        ),
        (with("from", Value::Null), "from cannot be null"),
        (with("with", gain(json!(0))), "1-100"),
        (with("with", gain(json!(101))), "1-100"),
        (
            with(
                "with",
                json!({"gain":"life","amount":1,"duration":"this-turn"}),
            ),
            "gain must be",
        ),
        (
            with(
                "with",
                json!({"gain":"power","amount":1,"duration":"forever"}),
            ),
            "duration must be",
        ),
        (
            with("recipients", json!({"area":"source"})),
            "expected a string",
        ),
        (with("limit", json!("first-each-turn")), "unknown field"),
        (json!([effect(), effect()]), "only once"),
        (
            json!([effect(), {"op":"prevent-damage","recipients":"self"}]),
            "only once",
        ),
    ] {
        let error = fixture(&effects, &other).err().unwrap().to_string();
        assert!(error.contains(expected), "{expected}: {error}");
    }
}
