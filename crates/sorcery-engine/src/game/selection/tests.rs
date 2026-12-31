//! Staged frames follow the existing effect tests for changes between declaration and start.
use super::*;
use crate::ability::TemporaryModifierKind;
use crate::canonical::identity_hash;
use crate::facts::CardFacts;
use crate::game::effect::{AbilityEntry, EffectFrame};
use crate::game::{
    CardId, CardInstance, CardSource, OutcomeLog, Phase, SitePosition, SummonPlacement,
};
use crate::synthetic::selfplay_manifest_with;
use serde_json::json;

fn cell(name: &str) -> Cell {
    Cell::parse(name).unwrap()
}

fn fixture(anchored: bool) -> (Game, EffectFrame) {
    let manifest = selfplay_manifest_with(719, |manifest| {
        for card in manifest["cards"].as_object_mut().unwrap().values_mut() {
            if card["cardType"] == "minion" {
                card["subtypes"] = json!([]);
            }
        }
        manifest["cards"]["north-spell-2"] = json!({"cardType":"minion","manaCost":0,
            "attack":1,"defense":9,"spellcaster":true,"subtypes":["Dragon"],
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0}});
        let mut selection = json!({"kind":"location","relation":"nearby"});
        if anchored {
            selection["orNear"] = json!({"kind":"minion","controller":"allied","subtype":"Dragon"});
        }
        manifest["cards"]["north-spell-1"] = json!({"cardType":"magic","manaCost":0,
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0},
            "effectProgram":{"selection":selection,"effects":[
                {"op":"damage","amount":1,"recipients":{"query":{"area":"location","kind":"minion"}}}]}});
    });
    let mut game = Game::from_manifest_json(&manifest).unwrap();
    game.position.phase = Phase::Main;
    for (index, location) in Cell::ALL.into_iter().enumerate() {
        let mut site = game.position.players[0].atlas[index].clone();
        site.enter_realm().unwrap();
        game.position.sites[location.index()] = Some(SitePosition {
            card: site,
            controller: Seat::North,
            last_flight_turn: None,
            warded: false,
        });
    }
    let id = |name| {
        CardId(
            u16::try_from(
                game.rules
                    .cards
                    .iter()
                    .position(|card| card.id == name)
                    .unwrap(),
            )
            .unwrap(),
        )
    };
    let magic_id = id("north-spell-1");
    let minion_id = id("north-spell-2");
    for (label, location, seat) in [
        ("caster", "C4", Seat::North),
        ("anchor", "C2", Seat::North),
        ("target", "C1", Seat::South),
    ] {
        game.position.units.push(
            SummonPlacement {
                card: CardInstance {
                    card_id: minion_id,
                    instance_id: identity_hash(&json!(label)).unwrap(),
                    owner: seat,
                    realm_entry: 1,
                    source: CardSource::Spellbook,
                },
                controller: seat,
                lance_count: 0,
                location: cell(location),
                occupied_cells: None,
                region: Region::Surface,
                stealthed: false,
                warded: false,
            }
            .into_unit(),
        );
    }
    let mut source = game
        .unit_effect_source(&UnitTarget::Minion {
            instance_id: game.position.units[0].card.instance_id.clone(),
            seat: Seat::North,
        })
        .unwrap();
    source.realm = None;
    source.instance_id = identity_hash(&json!("spell")).unwrap();
    let frame = game
        .effect_frame(
            magic_id,
            AbilityEntry::Magic,
            source,
            None,
            Some(Location {
                cell: cell("C1"),
                region: Region::Surface,
            }),
            None,
        )
        .unwrap();
    (game, frame)
}

fn reaches(game: &Game, frame: &EffectFrame, target: &str) -> bool {
    let selection = game
        .compiled_ability(frame.card_id, AbilityEntry::Magic)
        .unwrap()
        .selection;
    game.compiled_magic_choices(
        Seat::North,
        &game.position.units[0].card.instance_id,
        selection,
    )
    .unwrap()
    .iter()
    .any(|choice| {
        choice.target_location
            == Some(Location {
                cell: cell(target),
                region: Region::Surface,
            })
    })
}

fn target_damage(game: &Game) -> u16 {
    game.position
        .units
        .iter()
        .find(|u| u.card.instance_id == identity_hash(&json!("target")).unwrap())
        .unwrap()
        .damage
}

#[test]
fn silenced_and_disabled_allies_still_anchor() {
    for disabled in [false, true] {
        let (mut game, frame) = fixture(true);
        let anchor = &mut game.position.units[1];
        if disabled {
            anchor.disabled_until_damaged = true;
        } else {
            anchor.temporary_modifiers.grant(
                TemporaryModifierKind::Silence,
                1,
                anchor.card.instance_id.clone(),
            );
        }
        assert!(reaches(&game, &frame, "C1"));
        game.run_effect_frame(frame, &mut OutcomeLog::Ignore)
            .unwrap();
        assert_eq!(target_damage(&game), 1);
    }
}

#[test]
fn other_region_adds_nothing_and_large_ally_uses_its_far_square() {
    let (mut game, frame) = fixture(true);
    game.position.units[1].region = Region::Underground;
    assert!(!reaches(&game, &frame, "C1"));
    game.position.units[1].region = Region::Surface;
    game.position.units[1].location = cell("A2");
    assert!(!reaches(&game, &frame, "C1"));
    game.position.units[1].occupied_cells = Some([cell("A2"), cell("A3"), cell("B2"), cell("B3")]);
    assert!(reaches(&game, &frame, "C1"));
    game.run_effect_frame(frame, &mut OutcomeLog::Ignore)
        .unwrap();
    assert_eq!(target_damage(&game), 1);
}

#[test]
fn replacement_anchor_that_was_enemy_at_declaration_keeps_target() {
    let (mut game, frame) = fixture(true);
    assert!(reaches(&game, &frame, "C1"));
    game.position.units[1].controller = Seat::South;
    game.position.units[2].controller = Seat::North;
    game.run_effect_frame(frame, &mut OutcomeLog::Ignore)
        .unwrap();
    assert_eq!(target_damage(&game), 1);
}

#[test]
fn last_anchor_departed_moved_or_changed_side_invalidates_target() {
    for change in ["departed", "moved", "changed-side", "changed-region"] {
        let (mut game, frame) = fixture(true);
        assert!(reaches(&game, &frame, "C1"));
        match change {
            "departed" => {
                game.position.units.remove(1);
            }
            "moved" => game.position.units[1].location = cell("E4"),
            "changed-side" => game.position.units[1].controller = Seat::South,
            "changed-region" => game.position.units[1].region = Region::Underground,
            _ => unreachable!(),
        }
        game.run_effect_frame(frame, &mut OutcomeLog::Ignore)
            .unwrap();
        assert_eq!(target_damage(&game), 0, "{change}");
    }
}

#[test]
fn caster_departure_cancels_and_movement_is_unsupported() {
    let (mut game, frame) = fixture(true);
    game.position.units.remove(0);
    game.run_effect_frame(frame, &mut OutcomeLog::Ignore)
        .unwrap();
    assert_eq!(target_damage(&game), 0);
    let (mut game, frame) = fixture(true);
    game.position.units[0].location = cell("C3");
    let error = game
        .run_effect_frame(frame, &mut OutcomeLog::Ignore)
        .unwrap_err();
    assert!(
        matches!(error, GameError::UnsupportedMechanic(ref message) if message.contains("spellcaster moved"))
    );
}

#[test]
fn caster_control_change_is_unsupported_only_with_or_near() {
    for anchored in [false, true] {
        let (mut game, frame) = fixture(anchored);
        // Put the target within plain caster reach, keeping its bound site identity.
        game.position.units[2].location = cell("C3");
        let frame = game
            .effect_frame(
                frame.card_id,
                AbilityEntry::Magic,
                frame.source,
                None,
                Some(Location {
                    cell: cell("C3"),
                    region: Region::Surface,
                }),
                None,
            )
            .unwrap();
        game.position.units[0].controller = Seat::South;
        let result = game.run_effect_frame(frame, &mut OutcomeLog::Ignore);
        if anchored {
            assert!(
                matches!(result, Err(GameError::UnsupportedMechanic(ref message)) if message.contains("changed controller"))
            );
        } else {
            result.unwrap();
            assert_eq!(target_damage(&game), 1);
        }
    }
}

#[test]
fn missing_current_subtype_membership_errors_in_declaration_and_resolution() {
    let (mut game, frame) = fixture(true);
    let id = game.position.units[1].card.card_id;
    let rules = std::sync::Arc::get_mut(&mut game.rules).unwrap();
    let CardFacts::Minion(facts) = &mut rules.cards[usize::from(id.0)].facts else {
        unreachable!()
    };
    facts.subtypes = None;
    let selection = game
        .compiled_ability(frame.card_id, AbilityEntry::Magic)
        .unwrap()
        .selection;
    assert!(
        game.compiled_magic_choices(
            Seat::North,
            &game.position.units[0].card.instance_id,
            selection
        )
        .is_err()
    );
    assert!(
        game.run_effect_frame(frame, &mut OutcomeLog::Ignore)
            .is_err()
    );
}
