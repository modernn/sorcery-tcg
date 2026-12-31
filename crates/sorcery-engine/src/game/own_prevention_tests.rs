//! A minion's own continuous effect that prevents damage to it, told apart by site and by turn.
use super::*;
use crate::synthetic::selfplay_manifest_with;

fn fixture(effect: &Value, site: &Value) -> Result<(Game, IdentityHash), GameError> {
    let encoded = selfplay_manifest_with(319, |m| {
        let zero = json!({"earth":0,"fire":0,"water":0,"air":0});
        m["cards"] = json!({
            "avatar":{"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false},
            "site":site,
            "desert":{"cardType":"site","elements":["fire"],"subtypes":["Desert"]},
            "guarded":{"cardType":"minion","attack":1,"defense":9,"manaCost":0,"thresholds":zero,
                "staticProgram":{"effects":[effect]}},
        });
        for seat in ["north", "south"] {
            m["decks"][seat] = json!({"avatar":"avatar",
                "atlas":["site","site","site","desert","desert","desert"],
                "spellbook":vec!["guarded";4]});
        }
    });
    let mut game = Game::from_manifest_json(&encoded)?;
    let card = game.position.players[0].hand_spellbook.remove(0);
    let id = card.instance_id.clone();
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
    Ok((game, id))
}

fn plain_site() -> Value {
    json!({"cardType":"site","elements":["earth"],"subtypes":[]})
}

fn from(game: &Game, card: Option<&str>) -> UnitDamageSource {
    let origin = card.map_or(DamageOrigin::Other, |name| {
        let index = game.rules.cards.iter().position(|card| card.id == name);
        DamageOrigin::Site(CardId(index.unwrap().try_into().unwrap()))
    });
    UnitDamageSource {
        card: CardId(0),
        origin,
        current_power: 0,
        lethal: true,
    }
}

fn deal(
    game: &mut Game,
    id: &IdentityHash,
    hits: &[(u16, Option<&str>)],
) -> Result<Vec<u16>, GameError> {
    let sources: Vec<_> = hits
        .iter()
        .map(|(amount, card)| (*amount, from(game, *card)))
        .collect();
    let mut events = Vec::new();
    let result = game.apply_simultaneous_unit_damage(
        UnitKind::Minion,
        Seat::North,
        id,
        &sources,
        &mut OutcomeLog::Record(&mut events),
    )?;
    assert_eq!(
        result.lethal_damage_dealt,
        result.dealt_by_source.iter().any(|dealt| *dealt > 0),
        "prevented damage is not Lethal"
    );
    Ok(result.dealt_by_source)
}

#[test]
fn only_the_part_dealt_by_a_matching_site_is_prevented() {
    let effect = json!({"op":"prevent-damage","recipients":"self",
        "from":{"site":{"subtype":"Desert"}}});
    let (mut game, id) = fixture(&effect, &plain_site()).unwrap();
    let hits = [(2, Some("desert")), (1, Some("site")), (1, None)];
    for _ in 0..2 {
        assert_eq!(deal(&mut game, &id, &hits).unwrap(), [0, 1, 1]);
    }
    assert_eq!(game.position.units[0].last_damaged_turn, None);
    game.position.units[0].disabled_until_damaged = true;
    assert_eq!(deal(&mut game, &id, &hits).unwrap(), [2, 1, 1]);
}

#[test]
fn a_site_with_unlisted_subtypes_is_refused_at_load() {
    let effect = json!({"op":"prevent-damage","recipients":"self",
        "from":{"site":{"subtype":"Desert"}}});
    let error = fixture(&effect, &json!({"cardType":"site","elements":["earth"]}))
        .err()
        .unwrap();
    assert!(error.to_string().contains("every site"), "{error}");
}

#[test]
fn the_first_damage_of_every_turn_is_prevented_as_one_moment() {
    let effect = json!({"op":"prevent-damage","recipients":"self","limit":"first-each-turn"});
    let (mut game, id) = fixture(&effect, &plain_site()).unwrap();
    // Zero damage is no damage, so it does not use up the first time.
    assert_eq!(deal(&mut game, &id, &[(0, None)]).unwrap(), [0]);
    assert_eq!(
        deal(&mut game, &id, &[(2, None), (3, None)]).unwrap(),
        [0, 0]
    );
    assert_eq!(deal(&mut game, &id, &[(2, None)]).unwrap(), [2]);
    game.position.units[0].controller = Seat::North;
    game.position.turn_number += 1;
    assert_eq!(deal(&mut game, &id, &[(2, None)]).unwrap(), [0]);
    assert_eq!(deal(&mut game, &id, &[(1, None)]).unwrap(), [1]);
}

#[test]
fn the_first_damage_counts_while_the_ability_is_gone() {
    let effect = json!({"op":"prevent-damage","recipients":"self","limit":"first-each-turn"});
    let (mut game, id) = fixture(&effect, &plain_site()).unwrap();
    game.position.units[0].disabled_until_damaged = true;
    assert_eq!(deal(&mut game, &id, &[(1, None)]).unwrap(), [1]);
    assert_eq!(
        deal(&mut game, &id, &[(1, None)]).unwrap(),
        [1],
        "it woke, but this is the second time"
    );
}

#[test]
fn a_ward_beside_it_is_refused() {
    let effect = json!({"op":"prevent-damage","recipients":"self"});
    let (mut game, id) = fixture(&effect, &plain_site()).unwrap();
    assert_eq!(deal(&mut game, &id, &[(3, None)]).unwrap(), [0]);
    game.position.units[0].warded = true;
    assert!(matches!(
        deal(&mut game, &id, &[(3, None)]),
        Err(GameError::UnsupportedMechanic(_))
    ));
}

#[test]
fn unsupported_shapes_are_refused_at_load() {
    let desert = json!({"site":{"subtype":"Desert"}});
    for (extra, expected) in [
        (
            json!({"from":desert,"limit":"first-each-turn"}),
            "both from and limit",
        ),
        (json!({"limit":"once"}), "first-each-turn"),
        (json!({"from":{"site":{}}}), "subtype"),
        (json!({"from":{"minion":"x"}}), "unknown field"),
        (json!({"amount":1}), "unknown field"),
        (
            json!({"recipients":{"area":"source","relation":"nearby"}}),
            "expected a string",
        ),
    ] {
        let mut effect = json!({"op":"prevent-damage","recipients":"self"});
        effect
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let error = fixture(&effect, &plain_site()).err().unwrap().to_string();
        assert!(error.contains(expected), "{expected}: {error}");
    }
}
