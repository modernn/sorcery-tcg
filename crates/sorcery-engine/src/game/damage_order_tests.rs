//! Focused proofs for engine-issued damage replacement choices.

use serde_json::json;

use super::{
    ArtifactPlacement, ArtifactPosition, CardId, CardInstance, CardSource, Cell, Game,
    IssuedAction, Phase, Region, Seat, SitePosition, SummonPlacement, UnitPosition, UnitTarget,
};
use crate::canonical::{IdentityHash, identity_hash};
use crate::synthetic::selfplay_manifest_with;

fn id(label: &str) -> IdentityHash {
    identity_hash(&json!({"damage-order-test": label})).expect("test identity")
}

fn fixture() -> Game {
    let manifest = selfplay_manifest_with(9917, |manifest| {
        let thresholds = json!({"air": 0, "earth": 0, "fire": 0, "water": 0});
        manifest["cards"]["north-spell-1"] = json!({
            "attack": 2, "cardType": "minion", "defense": 3, "manaCost": 0,
            "ranged": true, "thresholds": thresholds,
        });
        manifest["cards"]["south-spell-1"] = json!({
            "attack": 1, "cardType": "minion", "defense": 10, "manaCost": 0,
            "thresholds": thresholds,
        });
        manifest["cards"]["north-spell-48"] = json!({
            "cardType": "magic", "manaCost": 0, "thresholds": thresholds,
            "allyStrikesEachEnemyAtItsLocation": true,
        });
        manifest["cards"]["north-spell-49"] = json!({
            "bearerUnitStrike": {"damageBonus": 1, "destroyAfterStrike": true}, "cardType": "artifact", "manaCost": 0,
            "thresholds": thresholds,
        });
        manifest["cards"]["north-spell-50"] = json!({
            "cardType": "artifact", "manaCost": 0,
            "nearbyStrikesAgainstUnitsDealDoubleDamage": true, "thresholds": thresholds,
        });
    });
    let mut game = Game::from_manifest_json(&manifest).expect("damage-order fixture");
    game.position.phase = Phase::Main;
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.players[0].domain_established = true;
    game.position.players[1].domain_established = true;
    game
}

fn card_id(game: &Game, name: &str) -> CardId {
    CardId(
        u16::try_from(
            game.rules
                .cards
                .iter()
                .position(|card| card.id == name)
                .expect("fixture card"),
        )
        .expect("card index"),
    )
}

fn unit(game: &Game, name: &str, label: &str, seat: Seat, cell: &str) -> UnitPosition {
    let mut unit = SummonPlacement {
        card: CardInstance {
            card_id: card_id(game, name),
            instance_id: id(label),
            owner: seat,
            realm_entry: 1,
            source: CardSource::Spellbook,
        },
        controller: seat,
        lance_count: 0,
        location: Cell::parse(cell).expect("cell"),
        occupied_cells: None,
        region: Region::Surface,
        stealthed: false,
        warded: false,
    }
    .into_unit();
    unit.card.enter_realm().expect("realm entry");
    unit.summoning_sickness = false;
    unit
}

fn setup() -> (Game, IdentityHash, IdentityHash) {
    let mut game = fixture();
    let shooter = unit(&game, "north-spell-1", "shooter", Seat::North, "C3");
    let target = unit(&game, "south-spell-1", "target", Seat::South, "C4");
    let shooter_id = shooter.card.instance_id.clone();
    let target_id = target.card.instance_id.clone();
    for (seat, cell) in [
        (Seat::North, Cell::parse("C3").unwrap()),
        (Seat::South, Cell::parse("C4").unwrap()),
    ] {
        let card = game.position.players[super::seat_index(seat)]
            .hand_atlas
            .remove(0);
        game.position.sites[cell.index()] = Some(SitePosition {
            card,
            controller: seat,
            last_flight_turn: None,
            warded: false,
        });
    }
    game.position.units = vec![shooter, target];
    game.position.artifacts = vec![
        ArtifactPosition {
            card: CardInstance {
                card_id: card_id(&game, "north-spell-49"),
                instance_id: id("add"),
                owner: Seat::North,
                realm_entry: 1,
                source: CardSource::Spellbook,
            },
            placement: ArtifactPlacement::Carried {
                bearer: UnitTarget::Minion {
                    instance_id: shooter_id.clone(),
                    seat: Seat::North,
                },
                cell: None,
            },
        },
        ArtifactPosition {
            card: CardInstance {
                card_id: card_id(&game, "north-spell-50"),
                instance_id: id("double"),
                owner: Seat::North,
                realm_entry: 1,
                source: CardSource::Spellbook,
            },
            placement: ArtifactPlacement::Loose {
                location: Cell::parse("C4").unwrap(),
                region: Region::Surface,
            },
        },
    ];
    (game, shooter_id, target_id)
}

fn ranged_action(game: &Game, shooter: &IdentityHash, target: &IdentityHash) -> IssuedAction {
    game.legal_actions().expect("legal actions").into_iter().find(|action| {
        matches!(&action.descriptor, super::ActionDescriptor::ShootProjectile { shooter_instance_id, hit: Some(UnitTarget::Minion { instance_id, .. }), .. } if shooter_instance_id == shooter && instance_id == target)
    }).expect("issued ranged hit")
}

#[test]
fn same_controller_order_can_choose_add_then_double_or_double_then_add() {
    for choose_double_first in [false, true] {
        let (mut game, shooter, target) = setup();
        let action = ranged_action(&game, &shooter, &target);
        let (events, _) = game.apply_action_recorded(&action).expect("ranged strike");
        assert_eq!(game.position.phase, Phase::DamageOrder);
        let choices = game.legal_actions().expect("damage choices");
        assert_eq!(choices.len(), 2);
        let selected = choices
            .into_iter()
            .find(|choice| {
                let index = choice.descriptor.clone();
                if let super::ActionDescriptor::ChooseDamageModifier { modifier_index } = index {
                    (choose_double_first && modifier_index == 1)
                        || (!choose_double_first && modifier_index == 0)
                } else {
                    false
                }
            })
            .expect("selected replacement");
        let (first_events, _) = game.apply_action_recorded(&selected).expect("replacement");
        let expected = if choose_double_first { 5 } else { 6 };
        assert_ne!(game.position.phase, Phase::DamageOrder);
        assert_eq!(game.position.units[1].damage, expected);
        assert!(first_events.iter().any(|(kind, data)| kind == "damage-modifier-applied" && data["amount"] == expected));
        assert!(events.iter().any(|(kind, _)| kind == "projectile-shot"));
        assert_eq!(game.position.artifacts.len(), 1);
        assert_eq!(
            first_events
                .iter()
                .filter(|(kind, _)| kind == "artifact-consumed-after-strike")
                .count(),
            1
        );
    }
}

#[test]
fn forged_or_stale_damage_choice_is_rejected() {
    let (mut game, shooter, target) = setup();
    let action = ranged_action(&game, &shooter, &target);
    game.apply_action_recorded(&action).expect("ranged strike");
    let stale = game
        .legal_actions()
        .expect("damage choices")
        .into_iter()
        .next()
        .expect("choice");
    let mut forged = stale.clone();
    forged.descriptor = super::ActionDescriptor::ChooseDamageModifier {
        modifier_index: 999,
    };
    let phase = game.position.phase;
    let state_version = game.position.state_version;
    assert!(game.apply_action_recorded(&forged).is_err());
    assert_eq!(game.position.phase, phase);
    assert_eq!(game.position.state_version, state_version);
    let valid = game
        .legal_actions()
        .expect("damage choices")
        .into_iter()
        .next()
        .expect("valid choice");
    game.apply_action_recorded(&valid)
        .expect("valid replacement");
    assert!(game.apply_action_recorded(&stale).is_err());
}

#[test]
fn active_then_nonactive_controller_order_is_forced_without_choice() {
    let (mut game, shooter, target) = setup();
    game.position.artifacts[1].placement = ArtifactPlacement::Carried {
        bearer: UnitTarget::Minion {
            instance_id: target.clone(),
            seat: Seat::South,
        },
        cell: None,
    };
    let action = ranged_action(&game, &shooter, &target);
    let (events, _) = game.apply_action_recorded(&action).expect("ranged strike");
    assert_ne!(game.position.phase, Phase::DamageOrder);
    assert!(
        events
            .iter()
            .any(|(kind, data)| { kind == "strike-damage-allocated" && data["amount"] == 6 })
    );
    assert_eq!(game.position.artifacts.len(), 1);
}

#[test]
fn prevention_happens_after_replacement_and_consumption_still_occurs() {
    let (mut game, shooter, target) = setup();
    game.position.units[1].warded = true;
    let action = ranged_action(&game, &shooter, &target);
    game.apply_action_recorded(&action).expect("ranged strike");
    let choice = game
        .legal_actions()
        .expect("damage choices")
        .into_iter()
        .next()
        .expect("choice");
    let (events, _) = game
        .apply_action_recorded(&choice)
        .expect("replacement and prevention");
    assert_eq!(game.position.units[1].damage, 0);
    let last_modifier = events
        .iter()
        .rposition(|(kind, _)| kind == "damage-modifier-applied")
        .unwrap();
    let prevention = events
        .iter()
        .position(|(kind, _)| kind == "ward-broken")
        .unwrap();
    let consumption = events
        .iter()
        .position(|(kind, _)| kind == "artifact-consumed-after-strike")
        .unwrap();
    assert!(last_modifier < prevention && prevention < consumption);
    assert_eq!(game.position.artifacts.len(), 1);
    assert!(
        events
            .iter()
            .any(|(kind, data)| { kind == "ward-broken" && data["instanceId"] == target.as_str() })
    );
    assert!(
        events
            .iter()
            .any(|(kind, _)| kind == "artifact-consumed-after-strike")
    );
}

#[test]
fn legacy_counter_bonuses_remain_independently_orderable() {
    let (mut game, shooter, target) = setup();
    game.position.units[0].carried_lance_count = 2;
    game.position.artifacts.remove(0);
    let action = ranged_action(&game, &shooter, &target);
    game.apply_action_recorded(&action).expect("ranged strike");
    for selected_index in [0, 1] {
        let action = game.legal_actions().unwrap().into_iter().find(|action| {
            matches!(action.descriptor, super::ActionDescriptor::ChooseDamageModifier { modifier_index } if modifier_index == selected_index)
        }).unwrap();
        game.apply_action_recorded(&action)
            .expect("add then double, final add automatic");
    }
    assert_eq!(game.position.units[1].damage, 7);
    assert_eq!(game.position.units[0].carried_lance_count, 0);
    assert!(game.position.pending_damage_order.is_none());
}

fn fight_setup() -> (Game, IdentityHash, IdentityHash) {
    let (mut game, attacker, defender) = setup();
    game.position.units[0].location = Cell::parse("C4").unwrap();
    let mut bonus = game.position.artifacts[0].clone();
    bonus.card.instance_id = id("defender-bonus");
    bonus.card.owner = Seat::South;
    bonus.placement = ArtifactPlacement::Carried {
        bearer: UnitTarget::Minion {
            instance_id: defender.clone(),
            seat: Seat::South,
        },
        cell: None,
    };
    let mut double = game.position.artifacts[1].clone();
    double.card.instance_id = id("defender-double");
    double.card.owner = Seat::South;
    game.position.artifacts.extend([bonus, double]);
    game.position.pending_combat = Some(super::PendingCombat {
        allocations: vec![super::StrikeAllocation {
            amount: 3,
            target_instance_id: defender.clone(),
        }],
        attacker_instance_id: attacker.clone(),
        attacker_kind: super::UnitKind::Minion,
        attacking_seat: Seat::North,
        cell: Cell::parse("C4").unwrap(),
        combatants: vec![UnitTarget::Minion {
            instance_id: defender.clone(),
            seat: Seat::South,
        }],
        defenders: vec![],
        origin: super::FightOrigin::Attack,
        original_target: None,
        region: Region::Surface,
        struck_first: Vec::new(),
        target_removed: false,
    });
    (game, attacker, defender)
}

fn choose_operation(game: &mut Game, operation: &str) -> Vec<(String, serde_json::Value)> {
    let pending = game
        .position
        .pending_damage_order
        .as_ref()
        .unwrap()
        .value(game);
    let action = game
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| {
            let super::ActionDescriptor::ChooseDamageModifier { modifier_index } =
                action.descriptor
            else {
                return false;
            };
            pending["remaining"][usize::try_from(modifier_index).unwrap()]["operation"] == operation
        })
        .expect("issued modifier choice");
    game.apply_action_recorded(&action)
        .expect("apply modifier")
        .0
}

#[test]
fn simultaneous_fight_holds_damage_and_consumption_until_both_players_finish_ordering() {
    let (mut game, attacker, defender) = fight_setup();
    game.resolve_pending_fight(&mut super::OutcomeLog::Ignore)
        .expect("fight");
    assert_eq!(game.position.phase, Phase::DamageOrder);
    assert_eq!(game.position.decision_seat, Seat::North);
    choose_operation(&mut game, "add");
    assert_eq!(game.position.phase, Phase::DamageOrder);
    assert_eq!(game.position.decision_seat, Seat::South);
    assert!(game.position.units.iter().all(|unit| unit.damage == 0));
    assert_eq!(game.position.artifacts.len(), 4);
    let events = choose_operation(&mut game, "add");
    assert!(game.position.pending_damage_order.is_none());
    assert!(game.position.pending_combat.is_none());
    // Both lethal packets were determined with both doubling sources still in play.
    assert!(
        !game
            .position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == attacker || unit.card.instance_id == defender)
    );
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "artifact-consumed-after-strike")
            .count(),
        2
    );
    assert!(
        game.position.players[0]
            .cemetery
            .iter()
            .any(|card| card.instance_id == attacker)
    );
    assert!(
        game.position.players[1]
            .cemetery
            .iter()
            .any(|card| card.instance_id == defender)
    );
}

#[test]
fn fight_ward_waits_for_all_replacements_and_still_consumes_both_bonuses() {
    let (mut game, attacker, _) = fight_setup();
    game.position.units[0].warded = true;
    game.resolve_pending_fight(&mut super::OutcomeLog::Ignore)
        .expect("fight");
    choose_operation(&mut game, "add");
    assert!(game.position.units[0].warded);
    let events = choose_operation(&mut game, "double");
    let survivor = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == attacker)
        .unwrap();
    assert_eq!(survivor.damage, 0);
    assert!(!survivor.warded);
    let last_modifier = events
        .iter()
        .rposition(|(kind, _)| kind == "damage-modifier-applied")
        .unwrap();
    let ward = events
        .iter()
        .position(|(kind, _)| kind == "ward-broken")
        .unwrap();
    let consumed = events
        .iter()
        .position(|(kind, _)| kind == "artifact-consumed-after-strike")
        .unwrap();
    assert!(last_modifier < ward && ward < consumed);
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "artifact-consumed-after-strike")
            .count(),
        2
    );
}

#[test]
fn first_strike_resumes_only_surviving_retaliators_after_ordered_damage() {
    for defender_warded in [false, true] {
        let (mut game, attacker, defender) = fight_setup();
        game.position.units[0].temporary_modifiers.grant(
            super::TemporaryModifierKind::FirstStrike,
            1,
            id("first-strike"),
        );
        game.position.units[1].warded = defender_warded;
        game.resolve_pending_fight(&mut super::OutcomeLog::Ignore)
            .expect("first strike");
        assert_eq!(game.position.phase, Phase::DamageOrder);
        assert_eq!(game.position.decision_seat, Seat::North);
        choose_operation(&mut game, "add");
        if defender_warded {
            assert_eq!(game.position.phase, Phase::DamageOrder);
            assert_eq!(game.position.decision_seat, Seat::South);
            assert!(game.position.units.iter().all(|unit| unit.damage == 0));
            assert!(!game.position.units[1].warded);
            choose_operation(&mut game, "add");
            assert!(
                !game
                    .position
                    .units
                    .iter()
                    .any(|unit| unit.card.instance_id == attacker)
            );
            assert!(
                game.position
                    .units
                    .iter()
                    .any(|unit| unit.card.instance_id == defender)
            );
        } else {
            assert!(game.position.pending_damage_order.is_none());
            assert!(
                !game
                    .position
                    .units
                    .iter()
                    .any(|unit| unit.card.instance_id == defender)
            );
            assert_eq!(
                game.position
                    .units
                    .iter()
                    .find(|unit| unit.card.instance_id == attacker)
                    .unwrap()
                    .damage,
                0
            );
        }
        assert!(game.position.pending_combat.is_none());
    }
}

#[test]
fn several_retaliations_share_one_prevention_window_after_all_choices() {
    let (mut game, attacker, _) = fight_setup();
    game.position.artifacts.remove(0);
    game.position.units[0].warded = true;
    let mut defender = game.position.units[1].clone();
    defender.card.instance_id = id("second-defender");
    let target = UnitTarget::Minion {
        instance_id: defender.card.instance_id.clone(),
        seat: Seat::South,
    };
    let mut bonus = game.position.artifacts[1].clone();
    bonus.card.instance_id = id("second-defender-bonus");
    bonus.placement = ArtifactPlacement::Carried {
        bearer: target.clone(),
        cell: None,
    };
    game.position.artifacts.push(bonus);
    game.position.units.push(defender);
    let pending = game.position.pending_combat.as_mut().unwrap();
    pending.allocations[0].amount = 1;
    pending.allocations.push(super::StrikeAllocation {
        amount: 1,
        target_instance_id: target.instance_id().clone(),
    });
    pending.combatants.push(target);
    game.resolve_pending_fight(&mut super::OutcomeLog::Ignore)
        .expect("several return strikes");
    assert_eq!(game.position.decision_seat, Seat::South);
    choose_operation(&mut game, "add");
    assert_eq!(game.position.phase, Phase::DamageOrder);
    assert!(game.position.units.iter().all(|unit| unit.damage == 0));
    assert!(game.position.units[0].warded);
    let events = choose_operation(&mut game, "add");
    assert!(game.position.pending_damage_order.is_none());
    assert_eq!(game.position.units.len(), 3);
    for unit in &game.position.units {
        assert_eq!(
            unit.damage,
            if unit.card.instance_id == attacker {
                0
            } else {
                4
            }
        );
    }
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "ward-broken")
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "artifact-consumed-after-strike")
            .count(),
        2
    );
}

#[test]
fn mixed_attacker_bonus_split_stays_explicitly_unsupported_without_mutation() {
    let (mut game, _, _) = fight_setup();
    let mut defender = game.position.units[1].clone();
    defender.card.instance_id = id("split-defender");
    let target = UnitTarget::Minion {
        instance_id: defender.card.instance_id.clone(),
        seat: Seat::South,
    };
    game.position.units.push(defender);
    let pending = game.position.pending_combat.as_mut().unwrap();
    pending.allocations[0].amount = 2;
    pending.allocations.push(super::StrikeAllocation {
        amount: 1,
        target_instance_id: target.instance_id().clone(),
    });
    pending.combatants.push(target);
    let before = game.position.clone();
    assert!(matches!(
        game.resolve_pending_fight(&mut super::OutcomeLog::Ignore),
        Err(super::GameError::UnsupportedMechanic(_))
    ));
    assert_eq!(game.position, before);
}

#[test]
fn effect_strikes_apply_full_bonus_to_each_target_before_consuming_source_once() {
    let (mut game, source, _) = setup();
    game.position.units[0].location = Cell::parse("C4").unwrap();
    let mut second = game.position.units[1].clone();
    second.card.instance_id = id("second-effect-target");
    game.position.units.push(second);
    game.apply_genesis_here_damage(&source, true, &mut super::OutcomeLog::Ignore)
        .unwrap();
    assert_eq!(game.position.phase, Phase::DamageOrder);
    let first_target = game
        .position
        .pending_damage_order
        .as_ref()
        .unwrap()
        .value(&game)["damage"][0]["target"]["instanceId"]
        .as_str()
        .unwrap()
        .to_owned();
    choose_operation(&mut game, "add");
    assert_eq!(game.position.phase, Phase::DamageOrder);
    assert!(game.position.units.iter().all(|unit| unit.damage == 0));
    assert_eq!(game.position.artifacts.len(), 2);
    let events = choose_operation(&mut game, "double");
    assert_eq!(
        game.position.units[0].damage, 0,
        "effect strikes do not retaliate"
    );
    for unit in &game.position.units[1..] {
        assert_eq!(
            unit.damage,
            if unit.card.instance_id.as_str() == first_target {
                6
            } else {
                5
            }
        );
    }
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "artifact-consumed-after-strike")
            .count(),
        1
    );
    assert_eq!(game.position.artifacts.len(), 1);
    assert!(game.position.pending_damage_order.is_none());
}

#[test]
fn later_legacy_genesis_control_waits_until_damage_choices_finish() {
    let (mut game, source, target) = setup();
    game.position.units[0].location = Cell::parse("C4").unwrap();
    game.position.units[1].tapped = true;
    let card_id = game.position.units[0].card.card_id;
    let super::CardFacts::Minion(facts) =
        &mut std::sync::Arc::get_mut(&mut game.rules).unwrap().cards[usize::from(card_id.0)].facts
    else {
        panic!("minion")
    };
    facts.genesis_strike_each_enemy_here = true;
    facts.genesis_gain_control_of_tapped_minions_here_until_this_leaves = true;
    game.apply_minion_genesis(
        Seat::North,
        &source,
        card_id,
        &mut super::OutcomeLog::Ignore,
    )
    .unwrap();
    assert_eq!(game.position.phase, Phase::DamageOrder);
    assert_eq!(game.position.units[1].controller, Seat::South);
    assert_eq!(game.position.units[1].damage, 0);
    assert!(
        game.position
            .pending_damage_order
            .as_ref()
            .unwrap()
            .after
            .is_some()
    );
    let events = choose_operation(&mut game, "add");
    let target = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == target)
        .unwrap();
    assert_eq!(target.damage, 6);
    assert_eq!(target.controller, Seat::North);
    assert!(
        events
            .iter()
            .any(|(kind, _)| kind == "artifact-consumed-after-strike")
    );
    assert!(game.position.pending_damage_order.is_none());
}

#[test]
fn effect_magic_completes_once_after_ordered_damage_and_ordered_deathrites() {
    let (mut game, source, _) = setup();
    game.position.units[0].location = Cell::parse("C4").unwrap();
    game.position.units[1].damage = 5;
    let mut second = game.position.units[1].clone();
    second.card.instance_id = id("second-deathrite-target");
    game.position.units.push(second);
    let card = game.position.units[1].card.card_id;
    let super::CardFacts::Minion(facts) =
        &mut std::sync::Arc::get_mut(&mut game.rules).unwrap().cards[usize::from(card.0)].facts
    else {
        panic!("minion")
    };
    facts.deathrite_heal = Some(2);
    game.recompile_deathrites();
    game.position.players[1].avatar.life = 10;
    let magic = id("effect-magic");
    let mut initial = Vec::new();
    game.finish_leap_attack(
        &super::LeapAttackContinuation {
            ally: UnitTarget::Minion {
                instance_id: source,
                seat: Seat::North,
            },
            card_id: "north-spell-48".to_owned(),
            instance_id: magic.clone(),
            owner: Seat::North,
            strike_location: super::Location {
                cell: Cell::parse("C4").unwrap(),
                region: Region::Surface,
            },
        },
        &mut super::OutcomeLog::Record(&mut initial),
    )
    .unwrap();
    assert!(!initial.iter().any(|(kind, _)| kind == "magic-resolved"));
    choose_operation(&mut game, "add");
    let mut events = choose_operation(&mut game, "add");
    assert!(game.position.pending_damage_order.is_none());
    assert!(game.position.pending_deathrites.is_some());
    assert!(!events.iter().any(|(kind, _)| kind == "magic-resolved"));
    assert_eq!(game.position.players[1].avatar.life, 10);
    while game.position.pending_deathrites.is_some() {
        let action = game
            .legal_actions()
            .unwrap()
            .into_iter()
            .next()
            .expect("deathrite order");
        events.extend(game.apply_action_recorded(&action).unwrap().0);
    }
    assert_eq!(game.position.players[1].avatar.life, 14);
    assert_eq!(
        events
            .iter()
            .filter(|(kind, data)| kind == "magic-resolved" && data["instanceId"] == magic.as_str())
            .count(),
        1
    );
    assert_eq!(game.position.units.len(), 1);
    assert_eq!(game.position.units[0].damage, 0);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the approved proof matrix keeps each simultaneous owner and its continuation assertions together"
)]
fn effect_damage_order_wakes_all_recipients_before_one_power_check() {
    for source_seat in [Seat::North, Seat::South] {
        for reverse in [false, true] {
            for ordered in [false, true] {
                let (mut game, striker, _) = setup();
                let target_seat = super::other_seat(source_seat);
                let target_card = game.position.units[1].card.card_id;
                let super::CardFacts::Minion(facts) = &mut std::sync::Arc::get_mut(&mut game.rules)
                    .unwrap()
                    .cards[usize::from(target_card.0)]
                .facts
                else {
                    panic!("recipient")
                };
                facts.defense = if ordered { 5 } else { 3 };
                facts.other_nearby_allies_power_bonus = true;
                game.position.active_seat = source_seat;
                game.position.decision_seat = source_seat;
                game.position.units[0].controller = source_seat;
                game.position.units[0].card.owner = source_seat;
                game.position.units[1].controller = target_seat;
                game.position.units[1].card.owner = target_seat;
                for artifact in &mut game.position.artifacts {
                    artifact.card.owner = source_seat;
                    if let ArtifactPlacement::Carried { bearer, .. } = &mut artifact.placement {
                        *bearer = UnitTarget::Minion {
                            instance_id: striker.clone(),
                            seat: source_seat,
                        };
                    }
                }
                if !ordered {
                    game.position.artifacts.pop();
                }
                let mut provider = game.position.units[1].clone();
                provider.card.instance_id = id("sleeping-ordered-provider");
                provider.disabled_until_damaged = true;
                game.position.units.push(provider);
                let mut targets: Vec<_> = game.position.units[1..]
                    .iter()
                    .map(|u| UnitTarget::Minion {
                        instance_id: u.card.instance_id.clone(),
                        seat: target_seat,
                    })
                    .collect();
                if reverse {
                    targets.reverse();
                }
                let group = super::EffectStrikes {
                    source: UnitTarget::Minion {
                        instance_id: striker.clone(),
                        seat: source_seat,
                    },
                    targets,
                    strike: game
                        .combatant_strike_stats(super::UnitKind::Minion, source_seat, &striker)
                        .unwrap(),
                    reveal_source: true,
                    return_phase: Phase::Main,
                    return_seat: source_seat,
                };
                let mut repeated = game.clone();
                let mut silent = game.clone();
                let mut owned = game.clone();
                let mut events = Vec::new();
                let mut repeated_events = Vec::new();
                game.resolve_effect_strikes(&group, &mut super::OutcomeLog::Record(&mut events))
                    .unwrap();
                repeated
                    .resolve_effect_strikes(
                        &group,
                        &mut super::OutcomeLog::Record(&mut repeated_events),
                    )
                    .unwrap();
                silent
                    .resolve_effect_strikes(&group, &mut super::OutcomeLog::Ignore)
                    .unwrap();
                owned
                    .resolve_effect_strikes(&group, &mut super::OutcomeLog::Ignore)
                    .unwrap();
                assert_eq!(events, repeated_events);
                if ordered {
                    assert_eq!(game.position.phase, Phase::DamageOrder);
                    assert!(game.position.units.iter().all(|u| u.damage == 0));
                    for g in [&mut game, &mut repeated, &mut silent, &mut owned] {
                        g.position.pending_damage_order.as_mut().unwrap().after =
                            Some(super::ResolutionContinuation::MagicResolved {
                                resolution: super::DeferredMagicResolved {
                                    card_id: card_id(g, "north-spell-48"),
                                    instance_id: id("ordered-after-magic"),
                                    owner: source_seat,
                                },
                                held_card: None,
                            });
                    }
                    while game.position.pending_damage_order.is_some() {
                        let pending = game
                            .position
                            .pending_damage_order
                            .as_ref()
                            .unwrap()
                            .value(&game);
                        let action = game.legal_actions().unwrap().into_iter().find(|a| {
                            let super::ActionDescriptor::ChooseDamageModifier { modifier_index } = a.descriptor else { return false };
                            pending["remaining"][usize::try_from(modifier_index).unwrap()]["operation"] == "double"
                        }).unwrap();
                        let (next, _) = game.apply_action_recorded(&action).unwrap();
                        let (again, _) = repeated.apply_action_recorded(&action).unwrap();
                        assert_eq!(next, again);
                        events.extend(next);
                        silent.apply_action(&action).unwrap();
                        owned = owned.apply_action_owned(&action).unwrap();
                        assert_eq!(game.position, silent.position);
                        assert_eq!(game.position, owned.position);
                    }
                    assert_eq!(
                        events.iter().filter(|(k, _)| k == "magic-resolved").count(),
                        1
                    );
                }
                assert_eq!(game.position, repeated.position);
                assert_eq!(game.position, silent.position);
                assert_eq!(game.position, owned.position);
                assert_eq!(game.position.units.len(), 3);
                assert_eq!(game.position.phase, Phase::Main);
                assert_eq!(game.position.decision_seat, source_seat);
                assert!(
                    game.position.units[1..]
                        .iter()
                        .all(|u| !u.disabled_until_damaged
                            && u.damage == if ordered { 5 } else { 3 })
                );
                assert!(!events.iter().any(|(kind, _)| kind == "minion-died"));
                assert_eq!(
                    events
                        .iter()
                        .filter(|(kind, _)| kind == "artifact-consumed-after-strike")
                        .count(),
                    1
                );
            }
        }
    }
}
