use super::*;

fn swap_game_seats_for_mirrored_rule_proof(game: &mut Game) {
    let swap = |seat| match seat {
        Seat::North => Seat::South,
        Seat::South => Seat::North,
    };
    game.position.players.swap(0, 1);
    for player in &mut game.position.players {
        player.avatar.card.owner = swap(player.avatar.card.owner);
        for card in player
            .atlas
            .iter_mut()
            .chain(&mut player.spellbook)
            .chain(&mut player.hand_atlas)
            .chain(&mut player.hand_spellbook)
            .chain(&mut player.cemetery)
        {
            card.owner = swap(card.owner);
        }
    }
    game.position.active_seat = swap(game.position.active_seat);
    game.position.decision_seat = swap(game.position.decision_seat);
    game.position.turn_controller = game.position.turn_controller.map(swap);
    for site in game.position.sites.iter_mut().flatten() {
        site.controller = swap(site.controller);
        site.card.owner = swap(site.card.owner);
    }
    for unit in &mut game.position.units {
        unit.controller = swap(unit.controller);
        unit.card.owner = swap(unit.card.owner);
        for effect in &mut unit.disable_effects {
            effect.expires_at_seat = swap(effect.expires_at_seat);
        }
    }
    for artifact in &mut game.position.artifacts {
        artifact.card.owner = swap(artifact.card.owner);
        if let ArtifactPlacement::Carried { bearer, .. } = &mut artifact.placement {
            match bearer {
                UnitTarget::Avatar { seat, .. } | UnitTarget::Minion { seat, .. } => {
                    *seat = swap(*seat);
                }
            }
        }
    }
    for aura in &mut game.position.auras {
        aura.controller = swap(aura.controller);
        aura.card.owner = swap(aura.card.owner);
    }
    for effect in &mut game.position.temporary_controls {
        effect.revert_to = swap(effect.revert_to);
    }
}

#[test]
fn location_ward_helper_only_consumes_opponents_ward() {
    let manifest = crate::synthetic::selfplay_manifest_with(31, |_| {});
    let mut game = Game::from_manifest_json(&manifest).expect("Ward helper fixture");
    let cell = Cell::parse("C3").expect("C3");
    let card = game.position.players[seat_index(Seat::South)]
        .hand_atlas
        .remove(0);
    game.position.sites[cell.index()] = Some(SitePosition {
        card,
        controller: Seat::South,
        last_flight_turn: None,
        warded: true,
    });
    let location = Location {
        cell,
        region: Region::Surface,
    };
    let mut events = Vec::new();
    assert!(game.protect_warded_location(
        location,
        Seat::North,
        &mut OutcomeLog::Record(&mut events),
    ));
    assert!(!game.position.sites[cell.index()].as_ref().unwrap().warded);
    assert_eq!(
        events
            .iter()
            .map(|(kind, _)| kind.as_str())
            .collect::<Vec<_>>(),
        ["ward-broken"]
    );

    let site = game.position.sites[cell.index()].as_mut().unwrap();
    site.warded = true;
    site.controller = Seat::North;
    assert!(!game.protect_warded_location(location, Seat::North, &mut OutcomeLog::Ignore));
    assert!(game.position.sites[cell.index()].as_ref().unwrap().warded);

    game.position.sites[cell.index()]
        .as_mut()
        .unwrap()
        .controller = Seat::South;
    game.position.sites[cell.index()].as_mut().unwrap().warded = false;
    assert!(!game.protect_warded_location(location, Seat::North, &mut OutcomeLog::Ignore));
    assert!(!game.position.sites[cell.index()].as_ref().unwrap().warded);
}

#[test]
#[allow(clippy::too_many_lines)]
fn artifact_location_ward_keeps_activation_costs_and_skips_damage() {
    let manifest = crate::synthetic::selfplay_manifest_with(43, |manifest| {
        for ordinal in 1..=50 {
            manifest["cards"][format!("north-spell-{ordinal}")] = json!({
                "attack": 1,
                "cardType": "minion",
                "defense": 4,
                "manaCost": 2,
                "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
            });
        }
        manifest["cards"]["north-spell-50"] = json!({
            "cardType": "artifact",
            "manaCost": 0,
            "tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps": true,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
    });
    let mut game = Game::from_manifest_json(&manifest).expect("artifact Ward fixture");
    let card_id = |name: &str| {
        CardId(
            u16::try_from(
                game.rules
                    .cards
                    .iter()
                    .position(|card| card.id == name)
                    .expect("fixture card definition"),
            )
            .expect("fixture card index"),
        )
    };
    let target_cell = Cell::parse("C3").expect("C3");
    let bearer_cell = Cell::parse("C4").expect("C4");
    let site = game.position.players[seat_index(Seat::South)]
        .hand_atlas
        .remove(0);
    game.position.sites[target_cell.index()] = Some(SitePosition {
        card: site,
        controller: Seat::South,
        last_flight_turn: None,
        warded: true,
    });
    let source_site = game.position.players[seat_index(Seat::North)]
        .hand_atlas
        .remove(0);
    game.position.sites[bearer_cell.index()] = Some(SitePosition {
        card: source_site,
        controller: Seat::North,
        last_flight_turn: None,
        warded: false,
    });
    let bearer_id = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let helper_id = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let target_id = "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
    let minion = |name: &str, instance_id: &str, owner: Seat, location: Cell| {
        SummonPlacement {
            card: CardInstance {
                realm_entry: 0,
                card_id: card_id(name),
                instance_id: IdentityHash::parse(instance_id).expect("minion identity"),
                owner,
                source: CardSource::Spellbook,
            },
            controller: owner,
            lance_count: 0,
            location,
            occupied_cells: None,
            region: Region::Surface,
            stealthed: false,
            warded: false,
        }
        .into_unit()
    };
    game.position.units = vec![
        minion("north-spell-1", bearer_id, Seat::North, bearer_cell),
        minion("north-spell-2", helper_id, Seat::North, bearer_cell),
        minion("south-spell-1", target_id, Seat::South, target_cell),
    ];
    for unit in &mut game.position.units {
        unit.tapped = false;
        unit.summoning_sickness = false;
    }
    let artifact_id =
        identity_hash(&json!({ "fixture": "warded-trebuchet" })).expect("artifact identity");
    let artifact_card_id = card_id("north-spell-50");
    game.position.artifacts = vec![ArtifactPosition {
        card: CardInstance {
            realm_entry: 0,
            card_id: artifact_card_id,
            instance_id: artifact_id.clone(),
            owner: Seat::North,
            source: CardSource::Spellbook,
        },
        placement: ArtifactPlacement::Carried {
            bearer: UnitTarget::Minion {
                instance_id: IdentityHash::parse(bearer_id).unwrap(),
                seat: Seat::North,
            },
            cell: None,
        },
    }];
    let north = &mut game.position.players[seat_index(Seat::North)];
    north.domain_established = true;
    north.mana = 0;
    game.position.phase = Phase::Main;
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;

    let discard_id = north.hand_spellbook[0].instance_id.clone();
    let before_version = game.position.state_version;
    let action = game
        .legal_actions()
        .expect("engine-issued artifact action")
        .into_iter()
        .find(|action| {
            matches!(
                &action.descriptor,
                ActionDescriptor::ActivateArtifactDiscardAreaDamage {
                    artifact_instance_id,
                    discard_card_instance_id,
                    helper,
                    target_location,
                    ..
                } if artifact_instance_id == &artifact_id
                    && discard_card_instance_id == &discard_id
                    && helper.instance_id().as_str() == helper_id
                    && target_location.cell == target_cell
            )
        })
        .expect("issued location activation");
    let (events, random) = game
        .apply_action_recorded(&action)
        .expect("protected artifact activation");
    assert!(random.is_empty());
    assert_eq!(
        events
            .iter()
            .map(|(kind, _)| kind.as_str())
            .collect::<Vec<_>>(),
        [
            "card-discarded",
            "artifact-discard-area-damage-activated",
            "ward-broken"
        ]
    );
    assert_eq!(game.position.state_version, before_version + 1);
    assert!(
        !game.position.sites[target_cell.index()]
            .as_ref()
            .unwrap()
            .warded
    );
    assert!(game.position.units[0].tapped);
    assert!(game.position.units[1].tapped);
    assert_eq!(game.position.units[2].damage, 0);
    assert!(
        game.position.players[seat_index(Seat::North)]
            .cemetery
            .iter()
            .any(|card| card.instance_id == discard_id)
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn artifact_targeted_magic_does_not_consume_ward_from_its_target_location() {
    let manifest = crate::synthetic::selfplay_manifest_with(47, |manifest| {
        manifest["cards"]["north-spell-1"] = json!({
            "cardType": "magic",
            "destroyOwnArtifactAtLocationForAreaDamage": 3,
            "manaCost": 0,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
        manifest["cards"]["north-spell-50"] = json!({
            "cardType": "artifact",
            "grantsBearerPower": 2,
            "manaCost": 0,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
        manifest["cards"]["south-spell-1"] = json!({
            "attack": 1,
            "cardType": "minion",
            "defense": 4,
            "manaCost": 0,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
    });
    let mut game = Game::from_manifest_json(&manifest).expect("targeted artifact fixture");
    let card_id = |name: &str| {
        CardId(
            u16::try_from(
                game.rules
                    .cards
                    .iter()
                    .position(|card| card.id == name)
                    .expect("fixture card definition"),
            )
            .expect("fixture card index"),
        )
    };
    let target_cell = Cell::parse("C3").expect("C3");
    let source_cell = Cell::parse("C4").expect("C4");
    let north_site = game.position.players[seat_index(Seat::North)]
        .hand_atlas
        .remove(0);
    let south_site = game.position.players[seat_index(Seat::South)]
        .hand_atlas
        .remove(0);
    game.position.sites[source_cell.index()] = Some(SitePosition {
        card: north_site,
        controller: Seat::North,
        last_flight_turn: None,
        warded: false,
    });
    game.position.sites[target_cell.index()] = Some(SitePosition {
        card: south_site,
        controller: Seat::South,
        last_flight_turn: None,
        warded: true,
    });
    let target_id = "sha256:dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
    game.position.units.push(
        SummonPlacement {
            card: CardInstance {
                realm_entry: 0,
                card_id: card_id("south-spell-1"),
                instance_id: IdentityHash::parse(target_id).unwrap(),
                owner: Seat::South,
                source: CardSource::Spellbook,
            },
            controller: Seat::South,
            lance_count: 0,
            location: target_cell,
            occupied_cells: None,
            region: Region::Surface,
            stealthed: false,
            warded: false,
        }
        .into_unit(),
    );
    let artifact_id =
        identity_hash(&json!({ "fixture": "own-artifact-target" })).expect("artifact identity");
    game.position.artifacts.push(ArtifactPosition {
        card: CardInstance {
            realm_entry: 0,
            card_id: card_id("north-spell-50"),
            instance_id: artifact_id.clone(),
            owner: Seat::North,
            source: CardSource::Spellbook,
        },
        placement: ArtifactPlacement::Loose {
            location: target_cell,
            region: Region::Surface,
        },
    });
    let magic_id = identity_hash(&json!({ "fixture": "detonate-magic" })).expect("Magic identity");
    game.position.players[seat_index(Seat::North)]
        .hand_spellbook
        .push(CardInstance {
            realm_entry: 0,
            card_id: card_id("north-spell-1"),
            instance_id: magic_id.clone(),
            owner: Seat::North,
            source: CardSource::Spellbook,
        });
    let north = &mut game.position.players[seat_index(Seat::North)];
    north.domain_established = true;
    north.mana = 0;
    north.avatar.location = source_cell;
    north.mulligan_complete = true;
    game.position.phase = Phase::Main;
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    let location = Location {
        cell: target_cell,
        region: Region::Surface,
    };
    let action = game
        .legal_actions()
        .expect("legal targeted Magic action")
        .into_iter()
        .find(|action| {
            matches!(
                &action.descriptor,
                ActionDescriptor::CastMagic {
                    card_instance_id,
                    target_artifact_instance_id: Some(target_artifact),
                    target_location: Some(target),
                    ..
                } if card_instance_id == &magic_id
                    && target_artifact == &artifact_id
                    && *target == location
            )
        })
        .expect("issued artifact-targeted action");
    let version = game.position.state_version;
    let (events, _) = game
        .apply_action_recorded(&action)
        .expect("resolve artifact-targeted Magic");
    assert!(!events.iter().any(|(kind, _)| kind == "ward-broken"));
    assert!(
        game.position.sites[target_cell.index()]
            .as_ref()
            .unwrap()
            .warded
    );
    assert_eq!(game.position.units[0].damage, 3);
    assert!(game.position.artifacts.is_empty());
    assert_eq!(game.position.state_version, version + 1);
}

#[test]
#[allow(clippy::too_many_lines)]
fn warded_random_location_magic_has_record_ignore_position_and_prng_parity() {
    let manifest = crate::synthetic::selfplay_manifest_with(53, |manifest| {
        manifest["cards"]["north-spell-1"] = json!({
            "cardType": "magic",
            "damageRandomUnitAtLocation": 1,
            "manaCost": 0,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
    });
    let mut recorded = Game::from_manifest_json(&manifest).expect("random Ward fixture");
    let card_id = |name: &str| {
        CardId(
            u16::try_from(
                recorded
                    .rules
                    .cards
                    .iter()
                    .position(|card| card.id == name)
                    .expect("fixture card definition"),
            )
            .expect("fixture card index"),
        )
    };
    let target_cell = Cell::parse("C3").expect("C3");
    let source_cell = Cell::parse("C4").expect("C4");
    for (seat, cell, warded) in [
        (Seat::North, source_cell, false),
        (Seat::South, target_cell, true),
    ] {
        let site = recorded.position.players[seat_index(seat)]
            .hand_atlas
            .remove(0);
        recorded.position.sites[cell.index()] = Some(SitePosition {
            card: site,
            controller: seat,
            last_flight_turn: None,
            warded,
        });
    }
    let target_id = "sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
    recorded.position.units.push(
        SummonPlacement {
            card: CardInstance {
                realm_entry: 0,
                card_id: card_id("south-spell-1"),
                instance_id: IdentityHash::parse(target_id).unwrap(),
                owner: Seat::South,
                source: CardSource::Spellbook,
            },
            controller: Seat::South,
            lance_count: 0,
            location: target_cell,
            occupied_cells: None,
            region: Region::Surface,
            stealthed: false,
            warded: false,
        }
        .into_unit(),
    );
    let magic_id =
        identity_hash(&json!({ "fixture": "random-location-magic" })).expect("Magic identity");
    recorded.position.players[seat_index(Seat::North)]
        .hand_spellbook
        .push(CardInstance {
            realm_entry: 0,
            card_id: card_id("north-spell-1"),
            instance_id: magic_id.clone(),
            owner: Seat::North,
            source: CardSource::Spellbook,
        });
    let north = &mut recorded.position.players[seat_index(Seat::North)];
    north.domain_established = true;
    north.mana = 0;
    north.avatar.location = source_cell;
    recorded.position.phase = Phase::Main;
    recorded.position.active_seat = Seat::North;
    recorded.position.decision_seat = Seat::North;
    let target_location = Location {
        cell: target_cell,
        region: Region::Surface,
    };
    let action = recorded
        .legal_actions()
        .expect("legal random Magic")
        .into_iter()
        .find(|action| {
            matches!(
                &action.descriptor,
                ActionDescriptor::CastMagic {
                    card_instance_id,
                    target_location: Some(location),
                    ..
                } if card_instance_id == &magic_id && *location == target_location
            )
        })
        .expect("issued random Magic action");
    let mut ignored = recorded.clone();
    let ignored_action = ignored
        .legal_actions()
        .expect("Ignore branch legal actions")
        .into_iter()
        .find(|candidate| candidate.descriptor == action.descriptor)
        .expect("matching Ignore branch action");
    let (events, random_draws) = recorded
        .apply_action_recorded(&action)
        .expect("recorded protected random Magic");
    ignored
        .apply_action(&ignored_action)
        .expect("ignored protected random Magic");
    assert!(random_draws.is_empty());
    assert!(
        !events
            .iter()
            .any(|(kind, _)| kind == "magic-damage-allocated")
    );
    assert_eq!(recorded.position, ignored.position);
    assert_eq!(
        recorded.legal_actions().unwrap(),
        ignored.legal_actions().unwrap()
    );
    assert_eq!(
        recorded.state_hash().unwrap(),
        ignored.state_hash().unwrap()
    );
    assert_eq!(recorded.position.units[0].damage, 0);
}

fn damage_transaction_fixture(prevention: Option<(&str, u8)>) -> (Game, IdentityHash) {
    let manifest = crate::synthetic::selfplay_manifest_with(31, |manifest| {
        for ordinal in 1..=50 {
            manifest["cards"][format!("north-spell-{ordinal}")] = json!({
                "cardType": "magic",
                "manaCost": 1,
                "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
                "damageEachAbovegroundMinion": 1,
                "discardCardAsAdditionalCost": true,
            });
            let card = &mut manifest["cards"][format!("south-spell-{ordinal}")];
            card["attack"] = json!(8);
            card["defense"] = json!(8);
            if let Some((field, amount)) = prevention {
                card[field] = json!(amount);
            }
        }
    });
    let mut game = Game::from_manifest_json(&manifest).expect("damage fixture");
    let card = game.position.players[seat_index(Seat::South)]
        .hand_spellbook
        .remove(0);
    let id = card.instance_id.clone();
    game.position.units.push(
        SummonPlacement {
            card,
            controller: Seat::South,
            lance_count: 0,
            location: Cell::parse("C3").expect("cell"),
            occupied_cells: None,
            region: Region::Surface,
            stealthed: false,
            warded: false,
        }
        .into_unit(),
    );
    game.position.phase = Phase::Main;
    let player = &mut game.position.players[seat_index(Seat::North)];
    player.domain_established = true;
    player.mana = 3;
    (game, id)
}

fn strike_healing_fixture() -> (Game, IdentityHash) {
    let (mut game, id) = damage_transaction_fixture(None);
    let card_id = game.position.units[0].card.card_id;
    let CardFacts::Minion(facts) = &mut Arc::get_mut(&mut game.rules)
        .expect("unshared fixture rules")
        .cards[usize::from(card_id.0)]
    .facts
    else {
        panic!("minion fixture");
    };
    facts.heals_controller_for_strike_damage = true;
    game.position.players[seat_index(Seat::South)].avatar.life = 15;
    (game, id)
}

fn assert_mixed_terminal_rollback_modes(game: &Game, action: &IssuedAction, expected_reason: &str) {
    let before = game.position.clone();
    let before_hash = game.state_hash().expect("pre-action hash");
    let before_actions = game.legal_actions().expect("pre-action actions");
    let north_view = game.public_view(Seat::North).expect("North view");
    let south_view = game.public_view(Seat::South).expect("South view");

    let mut recorded = game.clone();
    assert!(matches!(
        recorded.apply_action_recorded(action),
        Err(GameError::UnsupportedMechanic(reason)) if reason == expected_reason
    ));
    assert_eq!(recorded.position, before);
    assert_eq!(recorded.state_hash().unwrap(), before_hash);
    assert_eq!(recorded.legal_actions().unwrap(), before_actions);
    assert_eq!(recorded.public_view(Seat::North).unwrap(), north_view);
    assert_eq!(recorded.public_view(Seat::South).unwrap(), south_view);

    let mut ignored = game.clone();
    assert!(matches!(
        ignored.apply_action(action),
        Err(GameError::UnsupportedMechanic(reason)) if reason == expected_reason
    ));
    assert_eq!(ignored.position, before);
    assert_eq!(ignored.state_hash().unwrap(), before_hash);
    assert_eq!(ignored.legal_actions().unwrap(), before_actions);
    assert_eq!(ignored.public_view(Seat::North).unwrap(), north_view);
    assert_eq!(ignored.public_view(Seat::South).unwrap(), south_view);

    let owned_root = game.clone();
    assert!(matches!(
        game.clone().apply_action_owned(action),
        Err(GameError::UnsupportedMechanic(reason)) if reason == expected_reason
    ));
    assert_eq!(owned_root.position, before);
    assert_eq!(owned_root.state_hash().unwrap(), before_hash);
    assert_eq!(owned_root.legal_actions().unwrap(), before_actions);
    assert_eq!(owned_root.public_view(Seat::North).unwrap(), north_view);
    assert_eq!(owned_root.public_view(Seat::South).unwrap(), south_view);
}

#[allow(clippy::too_many_lines)] // Keep the complete scenario and its transaction comparisons together.
fn mixed_unravel_terminal_rollback_fixture() -> Game {
    let mut game = Game::from_manifest_json(
        &crate::synthetic::synthetic_demo_manifest_json(7821).expect("synthetic manifest"),
    )
    .expect("mixed Unravel rollback fixture");
    let cell = Cell::parse("C4").expect("target site");
    let north_index = seat_index(Seat::North);
    let south_index = seat_index(Seat::South);
    let site_card = game.position.players[north_index].hand_atlas.remove(0);
    game.position.sites[cell.index()] = Some(SitePosition {
        card: site_card,
        controller: Seat::North,
        last_flight_turn: None,
        warded: false,
    });

    let mut magic_card = game.position.players[north_index].hand_spellbook.remove(0);
    let magic_instance_id = magic_card.instance_id.clone();
    let magic_id = magic_card.card_id;
    Arc::get_mut(&mut game.rules)
        .expect("unique fixture rules")
        .cards[usize::from(magic_id.0)]
    .facts = CardFacts::Magic(MagicFacts {
        rarity: None,
        ordinary: false,
        also_cast_by: Vec::new(),
        cast_from_cemetery_then_banished: false,
        elements: None,
        discard_card_as_additional_cost: false,
        effect: MagicEffect::DestroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps,
        mana_cost: 1,
        pay_life_as_additional_cost: None,
        thresholds: Thresholds::default(),
    });
    magic_card.card_id = magic_id;
    game.position.players[north_index]
        .hand_spellbook
        .push(magic_card);

    let artifact_card = game.position.players[north_index].hand_spellbook.remove(0);
    let artifact_id = artifact_card.instance_id.clone();
    Arc::get_mut(&mut game.rules)
        .expect("unique fixture rules")
        .cards[usize::from(artifact_card.card_id.0)]
    .facts = CardFacts::Artifact(ArtifactFacts {
        lent: None,
        moment: None,
        static_program: None,
        bearer_spellcaster_elements: None,
        bearer_power_bonus: None,
        bearer_unit_strike: None,
        cannot_be_carried: false,
        cast_entry: None,
        elements: None,
        effect: ArtifactEffect::PassiveModifiers,
        mana_cost: Some(0),
        token: false,
        nearby_strikes_against_units_deal_double_damage: false,
        rarity: None,
        subtypes: None,
        thresholds: Thresholds::default(),
    });
    game.position.artifacts.push(ArtifactPosition {
        card: artifact_card,
        placement: ArtifactPlacement::Loose {
            location: cell,
            region: Region::Surface,
        },
    });

    let token_card_id = "north-spell-27";
    let token_definition_index = game
        .rules
        .cards
        .binary_search_by(|definition| definition.id.as_str().cmp(token_card_id))
        .expect("synthetic token definition");
    Arc::get_mut(&mut game.rules)
        .expect("unique fixture rules")
        .cards[token_definition_index]
        .facts = CardFacts::Artifact(ArtifactFacts {
        lent: None,
        moment: None,
        static_program: None,
        bearer_spellcaster_elements: None,
        bearer_power_bonus: None,
        bearer_unit_strike: None,
        cannot_be_carried: false,
        cast_entry: None,
        elements: None,
        effect: ArtifactEffect::PassiveModifiers,
        mana_cost: None,
        token: true,
        nearby_strikes_against_units_deal_double_damage: false,
        rarity: None,
        subtypes: None,
        thresholds: Thresholds::default(),
    });
    let mut token_artifact = game
        .create_token_card(
            Seat::North,
            token_card_id,
            &magic_instance_id,
            cell,
            0,
            game.position.state_version,
        )
        .expect("valid token Artifact identity");
    token_artifact
        .enter_realm()
        .expect("token Artifact enters the realm");
    game.position.artifacts.push(ArtifactPosition {
        card: token_artifact,
        placement: ArtifactPlacement::Loose {
            location: cell,
            region: Region::Surface,
        },
    });

    let deathrite_card = game.position.players[south_index].hand_spellbook.remove(0);
    let deathrite_id = deathrite_card.card_id;
    let CardFacts::Minion(facts) = &mut Arc::get_mut(&mut game.rules)
        .expect("unique fixture rules")
        .cards[usize::from(deathrite_id.0)]
    .facts
    else {
        panic!("synthetic source is a minion")
    };
    facts.undead = true;
    facts.deathrite_damage_each_unit_here = Some(1);
    facts.deathrite_heal = Some(1);
    facts.defense = 3;
    assert!(!facts.deathrite_lose_life_per_nearby_site_controlled);
    assert!(!facts.deathrite_draw_site);
    assert!(!facts.deathrite_draw_spells);
    assert!(!facts.deathrite_mill_sites);
    assert!(!facts.deathrite_mill_spells);
    assert_eq!(facts.deathrite_heal, Some(1));
    game.recompile_deathrites();
    game.position.units.push(
        SummonPlacement {
            card: deathrite_card,
            controller: Seat::South,
            lance_count: 0,
            location: cell,
            occupied_cells: None,
            region: Region::Surface,
            stealthed: false,
            warded: false,
        }
        .into_unit(),
    );

    let turn_number = game.position.turn_number;
    for seat in [Seat::North, Seat::South] {
        let player = &mut game.position.players[seat_index(seat)];
        player.avatar.location = cell;
        player.avatar.life = 0;
        player.avatar.death_door_turn = Some(turn_number);
        player.mulligan_complete = true;
    }
    game.position.turn_number += 1;
    game.position.players[north_index].domain_established = true;
    game.position.players[north_index].mana = 2;
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.phase = Phase::Main;
    assert!(
        game.position
            .artifacts
            .iter()
            .any(|artifact| artifact.card.instance_id == artifact_id)
    );
    game
}

#[test]
fn avatar_reduction_precedes_death_blow_and_protected_turn_checks() {
    let (mut game, _) = damage_transaction_fixture(None);
    let avatar = &mut game.position.players[seat_index(Seat::South)].avatar;
    let id = avatar.card.instance_id.clone();
    let card_id = avatar.card.card_id;
    avatar.life = 0;
    avatar.death_door_turn = Some(game.position.turn_number);
    let CardFacts::Avatar(facts) =
        &mut Arc::get_mut(&mut game.rules).unwrap().cards[usize::from(card_id.0)].facts
    else {
        panic!("avatar fixture");
    };
    facts.damage_prevention = Some(DamagePrevention::TakesLessDamage(2));
    let source = UnitDamageSource {
        card: CardId(0),
        origin: DamageOrigin::Other,
        current_power: 3,
        lethal: false,
    };
    let mut events = Vec::new();
    let result = game
        .apply_simultaneous_unit_damage(
            UnitKind::Avatar,
            Seat::South,
            &id,
            &[(3, source)],
            &mut OutcomeLog::Record(&mut events),
        )
        .unwrap();
    assert!(
        !result.avatar_defeated,
        "protected turn still prevents remaining damage"
    );
    assert_eq!(result.dealt_by_source, [0]);
    game.position.turn_number += 1;
    for amount in [1, 2, 3] {
        let result = game
            .apply_simultaneous_unit_damage(
                UnitKind::Avatar,
                Seat::South,
                &id,
                &[(amount, source)],
                &mut OutcomeLog::Record(&mut events),
            )
            .unwrap();
        assert_eq!(result.avatar_defeated, amount == 3);
        assert_eq!(result.dealt_by_source, [amount.saturating_sub(2)]);
    }
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| *kind == "death-blow")
            .count(),
        1
    );
}

#[test]
fn numeric_prevention_reduces_each_simultaneous_source_for_any_unit() {
    let (mut game, minion_id) = damage_transaction_fixture(Some(("takesLessDamage", 2)));
    let source = UnitDamageSource {
        card: CardId(0),
        origin: DamageOrigin::Other,
        current_power: 4,
        lethal: false,
    };
    let sources = [(1, source), (2, source), (3, source)];
    let mut events = Vec::new();
    let result = game
        .apply_simultaneous_unit_damage(
            UnitKind::Minion,
            Seat::South,
            &minion_id,
            &sources,
            &mut OutcomeLog::Record(&mut events),
        )
        .unwrap();
    assert_eq!(game.position.units[0].damage, 1);
    assert_eq!(result.dealt_by_source, [0, 0, 1]);
    assert_eq!(events[0].1["amount"], 1);
    let avatar = &game.position.players[seat_index(Seat::South)].avatar;
    let avatar_id = avatar.card.instance_id.clone();
    let card_id = avatar.card.card_id;
    let old_life = avatar.life;
    let CardFacts::Avatar(facts) =
        &mut Arc::get_mut(&mut game.rules).unwrap().cards[usize::from(card_id.0)].facts
    else {
        panic!("avatar fixture");
    };
    facts.damage_prevention = Some(DamagePrevention::TakesLessDamage(2));
    let result = game
        .apply_simultaneous_unit_damage(
            UnitKind::Avatar,
            Seat::South,
            &avatar_id,
            &sources,
            &mut OutcomeLog::Record(&mut events),
        )
        .unwrap();
    assert_eq!(result.dealt_by_source, [0, 0, 1]);
    assert_eq!(
        game.position.players[seat_index(Seat::South)].avatar.life,
        old_life - 1
    );
}

#[test]
fn avatar_overkill_remains_dealt_damage_for_each_source() {
    let (mut game, _) = damage_transaction_fixture(None);
    let avatar = &mut game.position.players[seat_index(Seat::South)].avatar;
    avatar.life = 1;
    let id = avatar.card.instance_id.clone();
    let sources = [
        (
            3,
            UnitDamageSource {
                card: CardId(0),
                origin: DamageOrigin::Other,
                current_power: 3,
                lethal: false,
            },
        ),
        (
            4,
            UnitDamageSource {
                card: CardId(0),
                origin: DamageOrigin::Other,
                current_power: 4,
                lethal: false,
            },
        ),
    ];
    let result = game
        .apply_simultaneous_unit_damage(
            UnitKind::Avatar,
            Seat::South,
            &id,
            &sources,
            &mut OutcomeLog::Ignore,
        )
        .expect("simultaneous overkill");
    assert_eq!(
        game.position.players[seat_index(Seat::South)].avatar.life,
        0
    );
    assert_eq!(result.dealt_by_source, [3, 4]);
}

#[test]
fn effective_strike_healing_fact_tracks_current_controller_and_suppression() {
    let (mut game, id) = strike_healing_fixture();
    assert!(
        game.combatant_strike_stats(UnitKind::Minion, Seat::South, &id)
            .unwrap()
            .heals_controller_for_strike_damage
    );
    game.position.units[0]
        .temporary_modifiers
        .grant(TemporaryModifierKind::Silence, 1, id.clone());
    assert!(
        !game
            .combatant_strike_stats(UnitKind::Minion, Seat::South, &id)
            .unwrap()
            .heals_controller_for_strike_damage
    );
    game.position.units[0].temporary_modifiers = TemporaryModifiers::default();
    game.position.units[0].controller = Seat::North;
    assert!(
        game.combatant_strike_stats(UnitKind::Minion, Seat::North, &id)
            .unwrap()
            .heals_controller_for_strike_damage
    );
}

#[test]
fn effect_strike_healing_uses_source_attributed_damage_and_current_controller() {
    let (mut game, source_id) = strike_healing_fixture();
    let strike = game
        .combatant_strike_stats(UnitKind::Minion, Seat::South, &source_id)
        .unwrap();
    let target_id = game.position.players[seat_index(Seat::North)]
        .avatar
        .card
        .instance_id
        .clone();
    let group = effect_strikes::EffectStrikes {
        source: UnitTarget::Minion {
            instance_id: source_id.clone(),
            seat: Seat::South,
        },
        targets: vec![UnitTarget::Avatar {
            instance_id: target_id,
            seat: Seat::North,
        }],
        strike,
        reveal_source: false,
        return_phase: Phase::Main,
        return_seat: Seat::North,
    };
    let mut events = Vec::new();
    game.finish_effect_strikes(&group, None, &mut OutcomeLog::Record(&mut events))
        .unwrap();
    assert_eq!(
        game.position.players[seat_index(Seat::South)].avatar.life,
        20
    );
    assert!(events.iter().any(|(kind, payload)| {
        kind == "avatar-healed"
            && payload["sourceInstanceId"] == source_id.as_str()
            && payload["attemptedAmount"] == 8
            && payload["amount"] == 5
    }));
}

fn wide_effect_strikes_fixture(
    heals_controller: bool,
) -> (Game, effect_strikes::EffectStrikes, IdentityHash) {
    let (mut game, source_id) = strike_healing_fixture();
    game.position.players[seat_index(Seat::South)].avatar.life = 15;
    let source = game.position.units[0].clone();
    let targets = ["wide-effect-target-a", "wide-effect-target-b"]
        .into_iter()
        .enumerate()
        .map(|(index, label)| {
            let mut target = source.clone();
            target.card.instance_id =
                identity_hash(&json!({ "fixture": label })).expect("synthetic target identity");
            target.card.owner = Seat::North;
            target.controller = Seat::North;
            target.location =
                Cell::parse(if index == 0 { "C2" } else { "C4" }).expect("target cell");
            target
        })
        .collect::<Vec<_>>();
    let target_ids = targets
        .iter()
        .map(|target| target.card.instance_id.clone())
        .collect::<Vec<_>>();
    game.position.units.extend(targets);
    let mut strike = game
        .combatant_strike_stats(UnitKind::Minion, Seat::South, &source_id)
        .expect("healing source strike snapshot");
    strike.amount = 40_000;
    strike.heals_controller_for_strike_damage = heals_controller;
    let group = effect_strikes::EffectStrikes {
        source: UnitTarget::Minion {
            instance_id: source_id.clone(),
            seat: Seat::South,
        },
        targets: target_ids
            .into_iter()
            .map(|instance_id| UnitTarget::Minion {
                instance_id,
                seat: Seat::North,
            })
            .collect(),
        strike,
        reveal_source: false,
        return_phase: Phase::Main,
        return_seat: Seat::South,
    };
    (game, group, source_id)
}

#[test]
fn effect_strike_healing_uses_exact_u64_aggregate_above_u16() {
    let (mut game, group, source_id) = wide_effect_strikes_fixture(true);
    let mut events = Vec::new();
    game.finish_effect_strikes(&group, None, &mut OutcomeLog::Record(&mut events))
        .expect("wide effect strike completes");
    let heals: Vec<_> = events
        .iter()
        .filter(|(kind, _)| kind == "avatar-healed")
        .map(|(_, payload)| payload)
        .collect();
    assert_eq!(heals.len(), 1);
    assert_eq!(heals[0]["attemptedAmount"], 80_000);
    assert_eq!(heals[0]["amount"], 5);
    assert_eq!(heals[0]["seat"], json!(Seat::South));
    assert_eq!(heals[0]["sourceInstanceId"], source_id.as_str());
    assert_eq!(
        game.position.players[seat_index(Seat::South)].avatar.life,
        20
    );
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "minion-died")
            .count(),
        2
    );
}

#[test]
fn effect_strike_without_healing_fact_skips_wide_aggregate() {
    let (mut game, group, _) = wide_effect_strikes_fixture(false);
    let mut events = Vec::new();
    game.finish_effect_strikes(&group, None, &mut OutcomeLog::Record(&mut events))
        .expect("non-healing effect strike completes");
    assert!(!events.iter().any(|(kind, _)| kind == "avatar-healed"));
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "minion-died")
            .count(),
        2
    );
}

#[test]
fn fight_healing_keeps_multiple_return_sources_attributed_independently() {
    let (mut game, first_id) = strike_healing_fixture();
    let second_card = game.position.players[seat_index(Seat::South)]
        .hand_spellbook
        .remove(0);
    let second_id = second_card.instance_id.clone();
    let second_card_id = second_card.card_id;
    game.position.units.push(
        SummonPlacement {
            card: second_card,
            controller: Seat::South,
            lance_count: 0,
            location: Cell::parse("C2").expect("second source cell"),
            occupied_cells: None,
            region: Region::Surface,
            stealthed: false,
            warded: false,
        }
        .into_unit(),
    );
    for (id, attack) in [
        (game.position.units[0].card.card_id, 1),
        (second_card_id, 2),
    ] {
        let CardFacts::Minion(facts) = &mut Arc::get_mut(&mut game.rules)
            .expect("unshared fixture rules")
            .cards[usize::from(id.0)]
        .facts
        else {
            panic!("minion fixture");
        };
        facts.attack = attack;
        facts.heals_controller_for_strike_damage = true;
    }
    game.position.players[seat_index(Seat::South)].avatar.life = 15;
    let north_avatar_id = game.position.players[seat_index(Seat::North)]
        .avatar
        .card
        .instance_id
        .clone();
    let pending = PendingCombat {
        allocations: vec![
            StrikeAllocation {
                amount: 1,
                target_instance_id: first_id.clone(),
            },
            StrikeAllocation {
                amount: 1,
                target_instance_id: second_id.clone(),
            },
        ],
        attacker_instance_id: north_avatar_id,
        attacker_kind: UnitKind::Avatar,
        attacking_seat: Seat::North,
        cell: Cell::parse("C3").expect("combat cell"),
        combatants: vec![
            UnitTarget::Minion {
                instance_id: first_id.clone(),
                seat: Seat::South,
            },
            UnitTarget::Minion {
                instance_id: second_id.clone(),
                seat: Seat::South,
            },
        ],
        defenders: Vec::new(),
        origin: FightOrigin::Attack,
        original_target: None,
        region: Region::Surface,
        struck_first: Vec::new(),
        target_removed: false,
    };
    let mut events = Vec::new();
    game.resolve_fight_window_with_damage(
        &pending,
        true,
        &[first_id.clone(), second_id.clone()],
        None,
        None,
        &mut OutcomeLog::Record(&mut events),
    )
    .expect("simultaneous return damage");
    let heals: Vec<_> = events
        .iter()
        .filter(|(kind, _)| kind == "avatar-healed")
        .map(|(_, payload)| payload)
        .collect();
    assert_eq!(heals.len(), 2);
    assert_eq!(heals[0]["sourceInstanceId"], first_id.as_str());
    assert_eq!(heals[0]["attemptedAmount"], 1);
    assert_eq!(heals[1]["sourceInstanceId"], second_id.as_str());
    assert_eq!(heals[1]["attemptedAmount"], 2);
    assert!(heals.iter().all(|heal| heal["seat"] == json!(Seat::South)));
    assert_eq!(
        game.position.players[seat_index(Seat::South)].avatar.life,
        18
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one synthetic proof covers the ranged strike healing path"
)]
fn ranged_strike_healing_uses_source_attributed_damage() {
    let (mut game, source_id) = strike_healing_fixture();
    let strike = game
        .combatant_strike_stats(UnitKind::Minion, Seat::South, &source_id)
        .unwrap();
    let target_id = game.position.players[seat_index(Seat::North)]
        .avatar
        .card
        .instance_id
        .clone();
    let target = UnitTarget::Avatar {
        instance_id: target_id,
        seat: Seat::North,
    };
    let mut ignored = game.clone();
    let mut events = Vec::new();
    game.finish_ranged_damage(
        &strike,
        &target,
        (Seat::South, &source_id),
        Phase::Main,
        2,
        &mut OutcomeLog::Record(&mut events),
    )
    .unwrap();
    ignored
        .finish_ranged_damage(
            &strike,
            &target,
            (Seat::South, &source_id),
            Phase::Main,
            2,
            &mut OutcomeLog::Ignore,
        )
        .unwrap();
    assert_eq!(game.position, ignored.position);
    assert_eq!(
        game.position.players[seat_index(Seat::South)].avatar.life,
        17
    );
    assert!(events.iter().any(|(kind, payload)| {
        kind == "avatar-healed"
            && payload["sourceInstanceId"] == source_id.as_str()
            && payload["attemptedAmount"] == 2
            && payload["amount"] == 2
    }));

    let (mut controlled, source_id) = strike_healing_fixture();
    controlled.position.units[0].controller = Seat::North;
    controlled.position.units[0].stealthed = true;
    controlled
        .position
        .temporary_controls
        .push(TemporaryControl {
            expiry: TemporaryControlExpiry::UntilStealthLost,
            instance_id: source_id.clone(),
            revert_to: Seat::South,
            source_instance_id: source_id.clone(),
        });
    let strike = controlled
        .combatant_strike_stats(UnitKind::Minion, Seat::North, &source_id)
        .unwrap();
    let target_id = controlled.position.players[seat_index(Seat::South)]
        .avatar
        .card
        .instance_id
        .clone();
    controlled.position.players[seat_index(Seat::North)]
        .avatar
        .life = 15;
    let target = UnitTarget::Avatar {
        instance_id: target_id,
        seat: Seat::South,
    };
    let mut events = Vec::new();
    controlled
        .finish_ranged_damage(
            &strike,
            &target,
            (Seat::North, &source_id),
            Phase::Main,
            2,
            &mut OutcomeLog::Record(&mut events),
        )
        .unwrap();
    assert_eq!(controlled.position.units[0].controller, Seat::South);
    assert_eq!(
        controlled.position.players[seat_index(Seat::North)]
            .avatar
            .life,
        17
    );
    let heal_at = events
        .iter()
        .position(|(kind, _)| kind == "avatar-healed")
        .unwrap();
    let revert_at = events
        .iter()
        .position(|(kind, payload)| {
            kind == "minion-control-changed" && payload["seat"] == json!(Seat::South)
        })
        .unwrap();
    assert!(heal_at < revert_at);
    assert_eq!(events[heal_at].1["seat"], json!(Seat::North));
    assert_eq!(events[heal_at].1["sourceInstanceId"], source_id.as_str());

    let (mut at_deaths_door, source_id) = strike_healing_fixture();
    let strike = at_deaths_door
        .combatant_strike_stats(UnitKind::Minion, Seat::South, &source_id)
        .unwrap();
    let target_id = at_deaths_door.position.players[seat_index(Seat::North)]
        .avatar
        .card
        .instance_id
        .clone();
    let source_avatar = &mut at_deaths_door.position.players[seat_index(Seat::South)].avatar;
    source_avatar.life = 0;
    source_avatar.death_door_turn = Some(at_deaths_door.position.turn_number);
    let mut events = Vec::new();
    at_deaths_door
        .finish_ranged_damage(
            &strike,
            &UnitTarget::Avatar {
                instance_id: target_id,
                seat: Seat::North,
            },
            (Seat::South, &source_id),
            Phase::Main,
            2,
            &mut OutcomeLog::Record(&mut events),
        )
        .unwrap();
    assert_eq!(
        at_deaths_door.position.players[seat_index(Seat::South)]
            .avatar
            .life,
        0
    );
    assert!(!events.iter().any(|(kind, _)| kind == "avatar-healed"));
}

#[test]
fn silence_suppresses_printed_damage_prevention() {
    for prevention in [
        DamagePrevention::TakesLessDamage(1),
        DamagePrevention::TakesLessDamage(2),
        DamagePrevention::PreventsDamageFromUnitsWithPowerAtLeast(4),
        DamagePrevention::PreventsDamageFrom(DamageSourceFilter::RangedStrikes),
        DamagePrevention::PreventsDamageFrom(DamageSourceFilter::Magic(None)),
    ] {
        let (mut game, id) = damage_transaction_fixture(None);
        let card_id = game.position.units[0].card.card_id;
        let CardFacts::Minion(facts) = &mut Arc::get_mut(&mut game.rules)
            .expect("unshared fixture rules")
            .cards[usize::from(card_id.0)]
        .facts
        else {
            panic!("minion fixture");
        };
        facts.damage_prevention = Some(prevention);
        let origin = if prevention
            == DamagePrevention::PreventsDamageFrom(DamageSourceFilter::RangedStrikes)
        {
            DamageOrigin::RangedStrike
        } else {
            DamageOrigin::Magic(ElementSet::default())
        };
        let source = UnitDamageSource {
            card: CardId(0),
            origin,
            current_power: 4,
            lethal: false,
        };
        let mut events = Vec::new();
        game.apply_simultaneous_unit_damage(
            UnitKind::Minion,
            Seat::South,
            &id,
            &[(1, source)],
            &mut OutcomeLog::Record(&mut events),
        )
        .unwrap();
        assert_eq!(game.position.units[0].damage, 0);
        game.position.units[0].temporary_modifiers.grant(
            TemporaryModifierKind::Silence,
            1,
            id.clone(),
        );
        game.apply_simultaneous_unit_damage(
            UnitKind::Minion,
            Seat::South,
            &id,
            &[(1, source)],
            &mut OutcomeLog::Record(&mut events),
        )
        .unwrap();
        assert_eq!(game.position.units[0].damage, 1);
    }
}

#[test]
fn damage_transaction_applies_prevention_per_source_and_only_dealt_lethal_kills() {
    for prevention in [
        ("takesLessDamage", 1),
        ("preventsDamageFromUnitsWithPowerAtLeast", 4),
    ] {
        let (mut game, id) = damage_transaction_fixture(Some(prevention));
        let mut events = Vec::new();
        let result = game
            .apply_simultaneous_unit_damage(
                UnitKind::Minion,
                Seat::South,
                &id,
                &[
                    (
                        1,
                        UnitDamageSource {
                            card: CardId(0),
                            origin: DamageOrigin::Other,
                            current_power: 4,
                            lethal: true,
                        },
                    ),
                    (
                        2,
                        UnitDamageSource {
                            card: CardId(0),
                            origin: DamageOrigin::Other,
                            current_power: 3,
                            lethal: false,
                        },
                    ),
                ],
                &mut OutcomeLog::Record(&mut events),
            )
            .expect("per-source prevention");
        let expected = if prevention.0 == "takesLessDamage" {
            1
        } else {
            2
        };
        assert_eq!(game.position.units[0].damage, expected);
        assert_eq!(
            result.dealt_by_source,
            if prevention.0 == "takesLessDamage" {
                [0, 1]
            } else {
                [0, 2]
            }
        );
        assert!(
            !result.lethal_damage_dealt,
            "the only Lethal source dealt no damage"
        );
        assert_eq!(events[0].1["amount"], expected);
        assert_eq!(events[0].1["attemptedAmount"], 3);
    }
}

#[test]
fn damage_transaction_one_ward_stops_simultaneous_lethal_without_killing_wounded_unit() {
    let (mut game, id) = damage_transaction_fixture(None);
    game.position.units[0].damage = 1;
    game.position.units[0].warded = true;
    let mut events = Vec::new();
    let result = game
        .apply_simultaneous_unit_damage(
            UnitKind::Minion,
            Seat::South,
            &id,
            &[
                (
                    2,
                    UnitDamageSource {
                        card: CardId(0),
                        origin: DamageOrigin::Other,
                        current_power: 2,
                        lethal: true,
                    },
                ),
                (
                    3,
                    UnitDamageSource {
                        card: CardId(0),
                        origin: DamageOrigin::Other,
                        current_power: 3,
                        lethal: false,
                    },
                ),
            ],
            &mut OutcomeLog::Record(&mut events),
        )
        .expect("Ward protects entire group");
    assert!(!result.lethal_damage_dealt);
    assert_eq!(game.position.units[0].damage, 1);
    assert!(!game.position.units[0].warded);
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "ward-broken")
            .count(),
        1
    );
    assert_eq!(events[0].1["amount"], 0);
    assert_eq!(result.dealt_by_source, [0, 0]);
    assert_eq!(events[0].1["attemptedAmount"], 5);
    let result = game
        .apply_simple_damage(
            UnitKind::Minion,
            Seat::South,
            &id,
            1,
            UnitDamageSource {
                card: CardId(0),
                origin: DamageOrigin::Other,
                current_power: 1,
                lethal: true,
            },
            &mut OutcomeLog::Ignore,
        )
        .expect("next Lethal hit is unprotected");
    assert!(result.lethal_damage_dealt);
}

#[test]
fn damage_transaction_rejects_only_order_dependent_ward_prevention() {
    for prevention in [
        ("takesLessDamage", 1),
        ("preventsDamageFromUnitsWithPowerAtLeast", 4),
    ] {
        let (mut game, id) = damage_transaction_fixture(Some(prevention));
        game.position.units[0].warded = true;
        let before = game.position.clone();
        let mut events = Vec::new();
        let result = game.apply_simultaneous_unit_damage(
            UnitKind::Minion,
            Seat::South,
            &id,
            &[
                (
                    1,
                    UnitDamageSource {
                        card: CardId(0),
                        origin: DamageOrigin::Other,
                        current_power: 4,
                        lethal: true,
                    },
                ),
                (
                    1,
                    UnitDamageSource {
                        card: CardId(0),
                        origin: DamageOrigin::Other,
                        current_power: 5,
                        lethal: false,
                    },
                ),
            ],
            &mut OutcomeLog::Record(&mut events),
        );
        assert!(matches!(result, Err(GameError::UnsupportedMechanic(_))));
        assert_eq!(game.position, before);
        assert!(events.is_empty());

        // One unprevented contribution means either order consumes Ward and prevents all.
        let result = game
            .apply_simultaneous_unit_damage(
                UnitKind::Minion,
                Seat::South,
                &id,
                &[
                    (
                        1,
                        UnitDamageSource {
                            card: CardId(0),
                            origin: DamageOrigin::Other,
                            current_power: 4,
                            lethal: true,
                        },
                    ),
                    (
                        2,
                        UnitDamageSource {
                            card: CardId(0),
                            origin: DamageOrigin::Other,
                            current_power: 3,
                            lethal: false,
                        },
                    ),
                ],
                &mut OutcomeLog::Record(&mut events),
            )
            .expect("equivalent prevention orders remain supported");
        assert!(!result.lethal_damage_dealt);
        assert!(!game.position.units[0].warded);
        assert_eq!(game.position.units[0].damage, 0);
    }
}

#[test]
fn damage_transaction_failure_restores_public_action_costs_state_and_actions() {
    let (mut game, _) = damage_transaction_fixture(Some(("takesLessDamage", 1)));
    game.position.units[0].warded = true;
    // An untapped Avatar over the void must play a site under itself first (Codex af65379e).
    for player in &mut game.position.players {
        player.avatar.tapped = true;
    }
    let actions = game.legal_actions().expect("issued actions");
    let action = actions
        .iter()
        .find(|action| matches!(action.descriptor, ActionDescriptor::CastMagic { .. }))
        .expect("issued damaging magic with mana and discard costs");
    let before = game.position.clone();
    let hash = game.state_hash().expect("state hash");
    assert!(matches!(
        game.clone().apply_action_owned(action),
        Err(GameError::UnsupportedMechanic(_))
    ));
    assert_eq!(
        game.position, before,
        "failed owned branch leaves its root intact"
    );
    assert!(matches!(
        game.apply_action(action),
        Err(GameError::UnsupportedMechanic(_))
    ));
    assert_eq!(
        game.position, before,
        "restore paid mana, discard, pending state, and PRNG"
    );
    assert_eq!(game.state_hash().expect("restored hash"), hash);
    assert_eq!(game.legal_actions().expect("restored actions"), actions);
    assert!(matches!(
        game.apply_action_recorded(action),
        Err(GameError::UnsupportedMechanic(_))
    ));
    assert_eq!(game.position, before);
    assert_eq!(game.state_hash().expect("recorded restored hash"), hash);
    assert_eq!(
        game.legal_actions().expect("recorded restored actions"),
        actions
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one synthetic combat setup compares all three public apply modes"
)]
fn close_intercept_allocate_preflight_matches_borrowed_recorded_and_owned() {
    let manifest = crate::synthetic::selfplay_manifest_with(31, |manifest| {
        for ordinal in 1..=50 {
            manifest["cards"][format!("south-spell-{ordinal}")] = json!({
                "attack": 2,
                "cardType": "minion",
                "defense": 3,
                "manaCost": 0,
                "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
            });
        }
    });
    let mut supported = Game::from_manifest_json(&manifest).unwrap();
    let attacker_card = supported.position.players[seat_index(Seat::South)]
        .hand_spellbook
        .remove(0);
    let attacker_id = attacker_card.instance_id.clone();
    supported.position.units.push(
        SummonPlacement {
            card: attacker_card,
            controller: Seat::South,
            lance_count: 0,
            location: Cell::parse("C3").unwrap(),
            occupied_cells: None,
            region: Region::Surface,
            stealthed: false,
            warded: false,
        }
        .into_unit(),
    );
    let second_card = supported.position.players[seat_index(Seat::South)]
        .hand_spellbook
        .remove(0);
    let defender_id = second_card.instance_id.clone();
    supported.position.units.push(
        SummonPlacement {
            card: second_card,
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
    let avatar_id = supported.position.players[seat_index(Seat::North)]
        .avatar
        .card
        .instance_id
        .clone();
    let site = supported.position.players[seat_index(Seat::South)]
        .hand_atlas
        .remove(0);
    supported.position.sites[Cell::parse("C3").unwrap().index()] = Some(SitePosition {
        card: site,
        controller: Seat::South,
        last_flight_turn: None,
        warded: false,
    });
    supported.position.players[seat_index(Seat::North)]
        .avatar
        .location = Cell::parse("C3").unwrap();
    supported.position.phase = Phase::Intercept;
    supported.position.decision_seat = Seat::North;
    supported.position.pending_combat = Some(PendingCombat {
        allocations: Vec::new(),
        attacker_instance_id: attacker_id.clone(),
        attacker_kind: UnitKind::Minion,
        attacking_seat: Seat::South,
        cell: Cell::parse("C3").unwrap(),
        combatants: Vec::new(),
        defenders: vec![
            UnitTarget::Avatar {
                instance_id: avatar_id,
                seat: Seat::North,
            },
            UnitTarget::Minion {
                instance_id: defender_id,
                seat: Seat::North,
            },
        ],
        origin: FightOrigin::Attack,
        original_target: None,
        region: Region::Surface,
        struck_first: Vec::new(),
        target_removed: false,
    });
    assert!(matches!(
        supported.rules.cards[usize::from(supported.position.units[0].card.card_id.0)].facts,
        CardFacts::Minion(_)
    ));
    supported
        .combatant_strike_stats(UnitKind::Minion, Seat::South, &attacker_id)
        .expect("attacker strike before close");
    let mut unsupported = supported.clone();
    let close = |game: &Game| {
        game.legal_actions()
            .unwrap()
            .into_iter()
            .find(|action| matches!(action.descriptor, ActionDescriptor::CloseIntercept {}))
            .unwrap()
    };
    let supported_action = close(&supported);
    let mut supported_recorded = supported.clone();
    supported_recorded
        .apply_action_recorded(&supported_action)
        .unwrap();
    let supported_owned = supported
        .clone()
        .apply_action_owned(&supported_action)
        .unwrap();
    supported.apply_action(&supported_action).unwrap();
    assert_eq!(supported.position, supported_recorded.position);
    assert_eq!(supported.position, supported_owned.position);
    assert_eq!(supported.position.phase, Phase::Allocate);
    assert!(supported.legal_actions().is_ok());

    unsupported.position.units[0].carried_lance_count = 1;
    unsupported.position.units[0].temporary_modifiers.grant(
        TemporaryModifierKind::NextStrikeDouble,
        1,
        attacker_id,
    );
    let action = close(&unsupported);
    let before = unsupported.position.clone();
    let expected = "additive and doubling strike modifiers require a damage-order choice";
    let mut unsupported_recorded = unsupported.clone();
    assert!(matches!(
        unsupported.clone().apply_action_owned(&action),
        Err(GameError::UnsupportedMechanic(reason)) if reason == expected
    ));
    assert!(matches!(
        unsupported_recorded.apply_action_recorded(&action),
        Err(GameError::UnsupportedMechanic(reason)) if reason == expected
    ));
    assert_eq!(unsupported_recorded.position, before);
    assert!(matches!(
        unsupported.apply_action(&action),
        Err(GameError::UnsupportedMechanic(reason)) if reason == expected
    ));
    assert_eq!(unsupported.position, before);
}

#[test]
#[allow(clippy::too_many_lines)] // Keep the complete scenario and its transaction comparisons together.
fn mixed_unravel_terminal_deathrite_failure_rolls_back_every_execution_mode() {
    let game = mixed_unravel_terminal_rollback_fixture();
    let before = game.position.clone();
    let before_actions = game.legal_actions().expect("pre-action actions");
    let magic_id = game.position.players[seat_index(Seat::North)]
        .hand_spellbook
        .iter()
        .find(|card| {
            matches!(
                game.rules.cards[usize::from(card.card_id.0)].facts,
                CardFacts::Magic(MagicFacts {
                    rarity: None,
                    ordinary: false,
                    elements: None,
                    effect: MagicEffect::DestroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps,
                    ..
                })
            )
        })
        .expect("Unravel in North hand")
        .instance_id
        .clone();
    let artifact_id = game.position.artifacts[0].card.instance_id.clone();
    let token_id = game
        .position
        .artifacts
        .iter()
        .find(|artifact| artifact.card.source == CardSource::Token)
        .expect("token Artifact in fixture")
        .card
        .instance_id
        .clone();
    let undead_id = game.position.units[0].card.instance_id.clone();
    let action = before_actions
        .iter()
        .find(|action| {
            matches!(
                &action.descriptor,
                ActionDescriptor::CastMagic {
                    target_location: Some(Location { cell, region: Region::Surface }),
                    ..
                } if *cell == Cell::parse("C4").expect("C4")
            )
        })
        .expect("issued mixed Unravel at C4")
        .clone();
    let expected_reason = "mixed Deathrite clause at terminal damage";

    let mut diagnostic = game.clone();
    let mut diagnostic_events = Vec::new();
    let mut diagnostic_draws = Vec::new();
    assert!(matches!(
        diagnostic.apply_action_with_log(
            &action,
            &mut OutcomeLog::Record(&mut diagnostic_events),
            Some(&mut diagnostic_draws),
            None,
        ),
        Err(GameError::UnsupportedMechanic(ref reason)) if reason == expected_reason
    ));
    assert_ne!(diagnostic.position, before, "diagnostic bypasses rollback");
    let artifact_departure_positions = diagnostic_events
        .iter()
        .enumerate()
        .filter(|(_, (kind, _))| kind == "artifact-destroyed" || kind == "artifact-banished")
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    assert_eq!(artifact_departure_positions.len(), 2);
    assert_eq!(
        diagnostic_events
            .iter()
            .filter(|(kind, _)| kind == "artifact-destroyed")
            .count(),
        1
    );
    assert_eq!(
        diagnostic_events
            .iter()
            .filter(|(kind, _)| kind == "artifact-banished")
            .count(),
        1
    );
    assert_eq!(
        diagnostic_events
            .iter()
            .filter(|(kind, data)| {
                kind == "artifact-banished" && data["instanceId"] == json!(token_id)
            })
            .count(),
        1
    );
    let damage_at = diagnostic_events
        .iter()
        .position(|(kind, _)| kind == "deathrite-damage-allocated")
        .unwrap();
    assert!(
        artifact_departure_positions
            .iter()
            .all(|position| *position < damage_at),
        "{diagnostic_events:?}"
    );
    assert!(diagnostic.position.artifacts.is_empty());
    assert_eq!(
        diagnostic.position.players[seat_index(Seat::North)]
            .cemetery
            .iter()
            .filter(|card| card.instance_id == artifact_id)
            .count(),
        1
    );
    assert!(
        !diagnostic.position.players[seat_index(Seat::North)]
            .cemetery
            .iter()
            .any(|card| card.instance_id == token_id)
    );
    assert!(
        !diagnostic.position.players[seat_index(Seat::North)]
            .hand_spellbook
            .iter()
            .any(|card| card.instance_id == magic_id)
    );
    assert_eq!(diagnostic.position.players[seat_index(Seat::North)].mana, 1);
    assert!(
        diagnostic
            .position
            .units
            .iter()
            .any(|unit| { unit.card.instance_id == undead_id && unit.death_marked })
    );
    assert!(!diagnostic_events.iter().any(|(kind, _)| {
        matches!(
            kind.as_str(),
            "avatar-healed" | "magic-resolved" | "minion-died" | "game-ended"
        )
    }));
    assert_eq!(
        diagnostic.position.players[seat_index(Seat::North)]
            .avatar
            .life,
        0
    );
    assert_eq!(
        diagnostic.position.players[seat_index(Seat::South)]
            .avatar
            .life,
        0
    );
    assert_mixed_terminal_rollback_modes(&game, &action, expected_reason);

    let mut reversed_storage = game.clone();
    reversed_storage.position.artifacts.reverse();
    let reversed_actions = reversed_storage.legal_actions().unwrap();
    let reversed_action = reversed_actions
        .iter()
        .find(|candidate| candidate.descriptor == action.descriptor)
        .expect("same issued target after Artifact storage reorder")
        .clone();
    let mut reversed_diagnostic = reversed_storage.clone();
    let mut reversed_events = Vec::new();
    let mut reversed_draws = Vec::new();
    assert!(matches!(
        reversed_diagnostic.apply_action_with_log(
            &reversed_action,
            &mut OutcomeLog::Record(&mut reversed_events),
            Some(&mut reversed_draws),
            None,
        ),
        Err(GameError::UnsupportedMechanic(ref reason)) if reason == expected_reason
    ));
    assert_eq!(reversed_events, diagnostic_events);
    assert_eq!(reversed_draws, diagnostic_draws);
    assert_eq!(reversed_diagnostic.position, diagnostic.position);
    assert_mixed_terminal_rollback_modes(&reversed_storage, &reversed_action, expected_reason);

    let mut nonterminal = game.clone();
    for player in &mut nonterminal.position.players {
        player.avatar.life = 20;
        player.avatar.death_door_turn = None;
    }
    let control_before = nonterminal.position.clone();
    let control_hash = nonterminal.state_hash().unwrap();
    let control_actions = nonterminal.legal_actions().unwrap();
    let control_action = control_actions
        .iter()
        .find(|candidate| candidate.descriptor == action.descriptor)
        .expect("same issued action under identical nonterminal facts")
        .clone();
    let mut control_recorded = nonterminal.clone();
    let (control_events, _) = control_recorded
        .apply_action_recorded(&control_action)
        .expect("nonterminal mixed Deathrite succeeds");
    let mut control_ignored = nonterminal.clone();
    control_ignored
        .apply_action(&control_action)
        .expect("ignored nonterminal mixed Deathrite succeeds");
    let control_owned_root = nonterminal.clone();
    let control_owned = nonterminal
        .clone()
        .apply_action_owned(&control_action)
        .expect("owned nonterminal mixed Deathrite succeeds");
    assert_eq!(control_recorded.position, control_ignored.position);
    assert_eq!(control_recorded.position, control_owned.position);
    assert_eq!(
        control_recorded.state_hash().unwrap(),
        control_ignored.state_hash().unwrap()
    );
    assert_eq!(
        control_recorded.state_hash().unwrap(),
        control_owned.state_hash().unwrap()
    );
    assert_eq!(
        control_recorded.position.players[seat_index(Seat::North)].mana,
        1
    );
    assert_eq!(
        control_recorded.position.players[seat_index(Seat::South)]
            .avatar
            .life,
        20
    );
    assert!(control_recorded.position.units.is_empty());
    assert_eq!(
        control_recorded.position.players[seat_index(Seat::North)]
            .cemetery
            .iter()
            .filter(|card| card.instance_id == artifact_id)
            .count(),
        1
    );
    assert_eq!(
        control_recorded.position.players[seat_index(Seat::South)]
            .cemetery
            .iter()
            .filter(|card| card.instance_id == undead_id)
            .count(),
        1
    );
    assert!(
        !control_recorded.position.players[seat_index(Seat::North)]
            .cemetery
            .iter()
            .any(|card| card.instance_id == token_id)
    );
    assert_eq!(
        control_events
            .iter()
            .filter(|(kind, _)| kind == "artifact-destroyed")
            .count(),
        1
    );
    assert_eq!(
        control_events
            .iter()
            .filter(|(kind, data)| {
                kind == "artifact-banished" && data["instanceId"] == json!(token_id)
            })
            .count(),
        1
    );
    assert!(
        control_recorded.position.players[seat_index(Seat::North)]
            .cemetery
            .iter()
            .any(|card| card.instance_id == magic_id)
    );
    assert_eq!(
        control_events
            .iter()
            .filter(|(kind, _)| kind == "magic-resolved")
            .count(),
        1
    );
    let control_artifact_departures = control_events
        .iter()
        .enumerate()
        .filter(|(_, (kind, _))| kind == "artifact-destroyed" || kind == "artifact-banished")
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let control_damage = control_events
        .iter()
        .position(|(kind, _)| kind == "avatar-life-lost")
        .expect("successful Deathrite damage event");
    let control_south_heal = control_events
        .iter()
        .position(|(kind, payload)| {
            kind == "avatar-healed" && payload["seat"] == json!(Seat::South)
        })
        .expect("successful South Deathrite heal");
    let control_body_departure = control_events
        .iter()
        .position(|(kind, payload)| {
            kind == "minion-died" && payload["instanceId"] == json!(undead_id)
        })
        .expect("destroyed Deathrite body departure");
    let control_magic_completion = control_events
        .iter()
        .position(|(kind, payload)| {
            kind == "magic-resolved" && payload["instanceId"] == json!(magic_id)
        })
        .expect("successful Magic completion");
    assert_eq!(control_artifact_departures.len(), 2);
    assert!(
        control_artifact_departures
            .iter()
            .all(|index| *index < control_damage)
    );
    assert!(control_damage < control_south_heal);
    assert!(control_south_heal < control_body_departure);
    assert!(control_body_departure < control_magic_completion);
    assert!(control_recorded.position.pending_deathrites.is_none());
    assert!(control_recorded.position.pending_trigger_order.is_none());
    let control_recorded_actions = control_recorded.legal_actions().unwrap();
    assert_eq!(
        control_recorded_actions,
        control_ignored.legal_actions().unwrap()
    );
    assert_eq!(
        control_recorded_actions,
        control_owned.legal_actions().unwrap()
    );
    assert_eq!(control_owned_root.position, control_before);
    assert_eq!(control_owned_root.state_hash().unwrap(), control_hash);
    assert_eq!(control_owned_root.legal_actions().unwrap(), control_actions);
    assert_eq!(
        control_owned_root.public_view(Seat::North).unwrap(),
        nonterminal.public_view(Seat::North).unwrap()
    );
    assert_eq!(
        control_owned_root.public_view(Seat::South).unwrap(),
        nonterminal.public_view(Seat::South).unwrap()
    );
}

fn split_power_damage_fixture(
    attack: u8,
    defense: u8,
    immunity: u8,
) -> (Game, IdentityHash, IdentityHash) {
    let manifest = crate::synthetic::selfplay_manifest_with(31, |manifest| {
        for ordinal in 1..=50 {
            let source = &mut manifest["cards"][format!("north-spell-{ordinal}")];
            source["attack"] = json!(attack);
            source["defense"] = json!(defense);
            source["deathriteDamageEachUnitHere"] = json!(2);
            source["genesisMayDamageTargetAdjacentUnit"] = json!(2);
            source["tapToDamageEachUnitAtAdjacentLocation"] = json!(2);
            let target = &mut manifest["cards"][format!("south-spell-{ordinal}")];
            target["attack"] = json!(8);
            target["defense"] = json!(8);
            target["preventsDamageFromUnitsWithPowerAtLeast"] = json!(immunity);
        }
    });
    let mut game = Game::from_manifest_json(&manifest).expect("split-power fixture");
    for controller in [Seat::North, Seat::South] {
        let card = game.position.players[seat_index(controller)]
            .hand_spellbook
            .remove(0);
        let mut unit = SummonPlacement {
            card,
            controller,
            lance_count: 0,
            location: Cell::parse("C3").expect("cell"),
            occupied_cells: None,
            region: Region::Surface,
            stealthed: false,
            warded: false,
        }
        .into_unit();
        unit.summoning_sickness = false;
        game.position.units.push(unit);
    }
    game.position.phase = Phase::Main;
    game.position.players[seat_index(Seat::North)].domain_established = true;
    let source = game.position.units[0].card.instance_id.clone();
    let target = game.position.units[1].card.instance_id.clone();
    (game, source, target)
}

#[test]
fn damage_source_split_power_keeps_attack_separate_and_rounds_generic_power_down() {
    for (attack, defense, immunity, power, dealt) in [(3, 5, 4, 4, 0), (3, 2, 3, 2, 3)] {
        let (mut game, source, target) = split_power_damage_fixture(attack, defense, immunity);
        let strike = game
            .combatant_strike_stats(UnitKind::Minion, Seat::North, &source)
            .expect("strike stats");
        assert_eq!(strike.amount, 3, "strike amount uses attack");
        assert_eq!(
            strike.current_power, power,
            "immunity compares averaged power"
        );
        game.apply_simple_damage(
            UnitKind::Minion,
            Seat::South,
            &target,
            strike.amount,
            UnitDamageSource {
                card: CardId(0),
                origin: DamageOrigin::Other,
                current_power: strike.current_power,
                lethal: strike.lethal,
            },
            &mut OutcomeLog::Ignore,
        )
        .expect("split-power strike damage");
        assert_eq!(game.position.units[1].damage, dealt);
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one scenario proves cohort filters, canonical allocation, protection, and deferred deaths"
)]
fn area_cohort_counts_oversized_units_once_and_keeps_canonical_simultaneous_order() {
    let (mut game, source, target) = split_power_damage_fixture(3, 5, 4);
    let cells = ["C2", "C3", "D2", "D3"].map(|cell| Cell::parse(cell).expect("cell"));
    game.position.units[0].occupied_cells = Some(cells);
    game.position.units[0].damage = 4;
    game.position.units[1].warded = true;
    game.position.units[1].stealthed = true;
    game.position.players[seat_index(Seat::North)]
        .avatar
        .location = Cell::parse("A1").expect("outside");
    game.position.players[seat_index(Seat::South)]
        .avatar
        .location = cells[1];
    let avatar = game.position.players[seat_index(Seat::South)]
        .avatar
        .card
        .instance_id
        .clone();
    let mut buried = game.position.units[1].clone();
    buried.card = game.position.players[seat_index(Seat::South)]
        .spellbook
        .remove(0);
    buried.region = Region::Underground;
    let buried_id = buried.card.instance_id.clone();
    game.position.units.push(buried);
    // Selection order must not depend on position storage or query-cell order.
    game.position.units.reverse();
    let query_cells = [cells[3], cells[1], cells[1], cells[0]];
    let query = UnitQuery {
        region: Some(Region::Surface),
        cells: Some(&query_cells),
        kind: None,
        controller: None,
        exclude: None,
    };
    let targets = game.query_units(query);
    let mut expected = vec![
        (source.clone(), UnitKind::Minion, Seat::North),
        (target.clone(), UnitKind::Minion, Seat::South),
        (avatar.clone(), UnitKind::Avatar, Seat::South),
    ];
    expected.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    assert_eq!(
        targets, expected,
        "Ward and Stealth do not hide area recipients"
    );
    assert_eq!(
        game.query_units(UnitQuery {
            region: Some(Region::Underground),
            cells: Some(&query_cells),
            kind: Some(UnitKind::Minion),
            controller: Some(Seat::South),
            exclude: None,
        }),
        vec![(buried_id.clone(), UnitKind::Minion, Seat::South)]
    );
    let source_unit = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == source)
        .expect("source");
    assert_eq!(
        game.units_sharing_footprint(source_unit, true),
        expected
            .iter()
            .filter(|(_, _, seat)| *seat == Seat::South)
            .cloned()
            .collect::<Vec<_>>()
    );
    assert_eq!(
        game.query_units(UnitQuery {
            region: Some(Region::Surface),
            cells: None,
            kind: Some(UnitKind::Minion),
            controller: None,
            exclude: Some(&source),
        }),
        vec![(target.clone(), UnitKind::Minion, Seat::South)]
    );

    let mut events = Vec::new();
    let casualties = game
        .apply_area_damage(
            targets,
            1,
            UnitDamageSource {
                card: CardId(0),
                origin: DamageOrigin::Other,
                current_power: 0,
                lethal: false,
            },
            ("magic-damage-allocated", &source),
            &mut OutcomeLog::Record(&mut events),
        )
        .expect("area damage");
    let casualties = game
        .finish_damage_group(
            casualties.minions,
            casualties.avatars,
            &mut OutcomeLog::Record(&mut events),
        )
        .expect("closed group");
    assert_eq!(casualties.minions, std::slice::from_ref(&source));
    assert!(casualties.avatars.is_empty());
    for (event, (id, _, _)) in events[..expected.len()].iter().zip(&expected) {
        assert_eq!(
            event.0, "magic-damage-allocated",
            "all allocations precede damage"
        );
        assert_eq!(event.1["targetInstanceId"], json!(id));
    }
    let dealt: Vec<_> = events
        .iter()
        .filter(|(kind, _)| kind == "damage-dealt")
        .map(|(_, payload)| payload["instanceId"].clone())
        .collect();
    assert_eq!(
        dealt,
        expected
            .iter()
            .map(|(id, _, _)| json!(id))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        game.position.units.len(),
        3,
        "caller settles deaths after the whole cohort"
    );
    for unit in &game.position.units {
        assert_eq!(
            unit.damage,
            if unit.card.instance_id == source {
                5
            } else {
                0
            }
        );
        if unit.card.instance_id == target {
            assert!(!unit.warded, "Ward prevented the area's damage");
        }
    }
}

#[test]
fn damage_source_split_power_is_shared_by_genesis_activation_and_deathrite_snapshots() {
    let (mut game, source, target) = split_power_damage_fixture(3, 5, 4);
    let target_ref = UnitTarget::Minion {
        instance_id: target.clone(),
        seat: Seat::South,
    };
    let card_id = game.position.units[0].card.card_id;
    game.apply_minion_genesis(Seat::North, &source, card_id, &mut OutcomeLog::Ignore)
        .expect("Genesis declaration");
    game.apply_ability_choice_action(
        Seat::North,
        &source,
        Some(&target_ref),
        &mut OutcomeLog::Ignore,
        None,
    )
    .expect("targeted Genesis");
    game.apply_genesis_here_damage(&source, false, &mut OutcomeLog::Ignore)
        .expect("area Genesis");
    assert_eq!(
        game.position.units[1].damage, 0,
        "both Genesis origins compare power four"
    );
    let mut strike_events = Vec::new();
    game.apply_genesis_here_damage(&source, true, &mut OutcomeLog::Record(&mut strike_events))
        .expect("Genesis strike keeps attack amount");
    assert!(
        strike_events
            .iter()
            .any(|(kind, payload)| { kind == "strike-damage-allocated" && payload["amount"] == 3 })
    );
    assert_eq!(game.position.units[1].damage, 0);

    let c2 = Cell::parse("C2").expect("adjacent site");
    for cell in [c2, Cell::parse("C3").expect("source site")] {
        let site_card = game.position.players[seat_index(Seat::North)]
            .hand_atlas
            .remove(0);
        game.position.sites[cell.index()] = Some(SitePosition {
            card: site_card,
            controller: Seat::North,
            last_flight_turn: None,
            warded: false,
        });
    }
    game.position.units[1].location = c2;
    // An untapped Avatar over the void must play a site under itself first (Codex af65379e).
    for player in &mut game.position.players {
        player.avatar.tapped = true;
    }
    let action = game
        .legal_actions()
        .expect("actions")
        .into_iter()
        .find(|action| {
            matches!(&action.descriptor, ActionDescriptor::ActivateAreaDamage {
                source_instance_id, target_location,
            } if *source_instance_id == source && target_location.cell == c2)
        })
        .expect("issued area activation");
    game.apply_action(&action)
        .expect("activation uses averaged source power");
    assert_eq!(game.position.units[1].damage, 0);
    game.position.units[1].location = Cell::parse("C3").expect("source location");

    let source_unit = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == source)
        .expect("Deathrite source before ordinary lethal resolution");
    let (_, deathrite_source) = game
        .minion_damage_stats(source_unit)
        .expect("generic Deathrite power snapshot");
    assert_eq!(deathrite_source.current_power, 4);
    game.begin_minion_deaths(
        std::slice::from_ref(&source),
        &[],
        Phase::Main,
        Seat::North,
        &mut OutcomeLog::Ignore,
    )
    .expect("death and its damage resolve");
    let survivor = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == target)
        .expect("immune target survives Deathrite");
    assert_eq!(
        survivor.damage, 0,
        "Deathrite uses captured generic power four"
    );
}

#[test]
fn supported_magic_effects_should_be_selfplay_supported() {
    catalog_proofs::rule_catalog_0736_supported_magic_effects_should_cover_every_admitted_variant();
}

#[test]
fn beacon_genesis_counts_nearby_enemy_sites_once() {
    catalog_proofs::rule_catalog_0737_beacon_counts_nearby_enemy_sites_once();
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "keeps the selector boundary proof and controls together"
)]
fn collector_marked_minions_are_not_kill_or_sacrifice_candidates() {
    let manifest = crate::synthetic::selfplay_manifest_with(67, |manifest| {
        manifest["cards"]["north-spell-1"] = json!({
            "cardType": "magic",
            "killTargetMinion": true,
            "manaCost": 0,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
        manifest["cards"]["north-spell-2"] = json!({
            "cardType": "magic",
            "killTargetWoundedMinion": true,
            "manaCost": 0,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
        manifest["cards"]["north-spell-3"] = json!({
            "attack": 1,
            "cardType": "minion",
            "deathriteDrawSite": true,
            "defense": 4,
            "manaCost": 0,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
        for ordinal in [4, 5] {
            manifest["cards"][format!("north-spell-{ordinal}")] = json!({
                "attack": 1,
                "cardType": "minion",
                "defense": 4,
                "manaCost": 0,
                "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
            });
        }
    });
    let mut game = Game::from_manifest_json(&manifest).expect("marked selector fixture");
    let card_id = |name: &str| {
        CardId(
            u16::try_from(
                game.rules
                    .cards
                    .iter()
                    .position(|card| card.id == name)
                    .expect("fixture card definition"),
            )
            .expect("fixture card index"),
        )
    };
    let kill_card_id = card_id("north-spell-1");
    let wounded_kill_card_id = card_id("north-spell-2");
    let cell = Cell::parse("C3").expect("shared location");
    let instance_id = |label: &str| {
        identity_hash(&json!({ "marked-selector-test": label })).expect("unit identity")
    };
    let deathrite_id = instance_id("deathrite");
    let marked_id = instance_id("marked-victim");
    let control_id = instance_id("wounded-control");
    let unit = |name: &str, id: IdentityHash| {
        let mut unit = SummonPlacement {
            card: CardInstance {
                realm_entry: 0,
                card_id: card_id(name),
                instance_id: id,
                owner: Seat::North,
                source: CardSource::Spellbook,
            },
            controller: Seat::North,
            lance_count: 0,
            location: cell,
            occupied_cells: None,
            region: Region::Surface,
            stealthed: false,
            warded: false,
        }
        .into_unit();
        unit.card.enter_realm().expect("unit enters realm");
        unit
    };
    game.position.units = vec![
        unit("north-spell-3", deathrite_id.clone()),
        unit("north-spell-4", marked_id.clone()),
        unit("north-spell-5", control_id.clone()),
    ];
    game.position.units[1].damage = 1;
    game.position.units[2].damage = 1;
    let caster_id = game.position.players[seat_index(Seat::North)]
        .avatar
        .card
        .instance_id
        .clone();
    let query_cells = [cell];

    let (sources, marked) = game
        .collect_minion_deaths(&[deathrite_id.clone(), marked_id.clone()])
        .expect("death collector marks the cohort");
    assert_eq!(sources.len(), 1, "the marked Deathrite retains its source");
    assert_eq!(marked.len(), 2);
    assert!(game.position.units[0].death_marked);
    assert!(game.position.units[1].death_marked);
    let kill_choices = game
        .magic_choices(Seat::North, &caster_id, kill_card_id)
        .expect("kill-target choices");
    let wounded_choices = game
        .magic_choices(Seat::North, &caster_id, wounded_kill_card_id)
        .expect("wounded-kill choices");

    let selected = |choices: &[MagicChoice], id: &IdentityHash| {
        choices.iter().any(|choice| {
            choice
                .target
                .as_ref()
                .is_some_and(|target| target.instance_id() == id)
        })
    };
    for marked in [&deathrite_id, &marked_id] {
        assert!(!selected(&kill_choices, marked));
        assert!(!selected(&wounded_choices, marked));
    }
    assert!(selected(&kill_choices, &control_id));
    assert!(selected(&wounded_choices, &control_id));

    assert_eq!(
        game.sacrifice_minions_at_summoning_location(Seat::North, cell, None),
        vec![control_id.clone()],
        "the collector-marked realm bodies are not sacrifice candidates"
    );
    let mut area_recipients = game
        .query_units(UnitQuery {
            region: Some(Region::Surface),
            cells: Some(&query_cells),
            kind: Some(UnitKind::Minion),
            controller: Some(Seat::North),
            exclude: None,
        })
        .into_iter()
        .map(|(id, _, _)| id)
        .collect::<Vec<_>>();
    let mut expected_recipients = vec![deathrite_id, marked_id, control_id];
    area_recipients.sort_unstable();
    expected_recipients.sort_unstable();
    assert_eq!(
        area_recipients, expected_recipients,
        "ordinary area queries continue to include marked realm bodies"
    );
    let mut damage_recipients = game.units_at_location(Location {
        cell,
        region: Region::Surface,
    });
    damage_recipients.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    assert_eq!(
        damage_recipients
            .into_iter()
            .map(|(id, _, _)| id)
            .collect::<Vec<_>>(),
        expected_recipients,
        "ordinary location-damage queries continue to include marked bodies"
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "keeps the shared marked-lifecycle fixture explicit"
)]
fn marked_lifecycle_fixture(
    damage_deathrites: bool,
    south_owned_first: bool,
) -> (Game, [IdentityHash; 2]) {
    let manifest = crate::synthetic::selfplay_manifest_with(9401, |manifest| {
        let minion = |deathrite: &str, token: bool, defense: u16| {
            let mut facts = json!({
                "attack": 1,
                "cardType": "minion",
                "defense": defense,
                "manaCost": 0,
                "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
            });
            if deathrite == "damage" {
                facts["deathriteDamageEachUnitHere"] = json!(1);
            } else if deathrite == "draw" {
                facts["deathriteDrawSite"] = json!(true);
            }
            if token {
                facts["token"] = json!(true);
            }
            facts
        };
        for ordinal in 1..=49 {
            let deathrite = if damage_deathrites { "damage" } else { "draw" };
            manifest["cards"][format!("north-spell-{ordinal}")] = minion(deathrite, false, 4);
            manifest["cards"][format!("south-spell-{ordinal}")] =
                minion(if south_owned_first { "draw" } else { "none" }, false, 40);
        }
        manifest["cards"]["north-token"] = json!({
            "attack": 1,
            "cardType": "minion",
            "defense": 4,
            "manaCost": null,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
            "token": true,
        });
        manifest["cards"]["north-site-30"]["genesisPayOneManaToSummonToken"] = json!("north-token");
        manifest["cards"]["north-spell-50"] = json!({
            "cardType": "magic",
            "manaCost": 0,
            "returnTargetMinionToOwnerHand": true,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
        manifest["cards"]["south-spell-50"] = json!({
            "cardType": "artifact",
            "grantsBearerPower": 2,
            "manaCost": 0,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
    });
    let mut game = Game::from_manifest_json(&manifest).expect("marked lifecycle fixture");
    let cell = Cell::parse("C3").expect("fixture site");
    let site_card = {
        let north = &mut game.position.players[seat_index(Seat::North)];
        north
            .hand_atlas
            .pop()
            .or_else(|| north.atlas.pop())
            .expect("North Atlas site")
    };
    let mut site_card = site_card;
    site_card.enter_realm().expect("site enters realm");
    game.position.sites[cell.index()] = Some(SitePosition {
        card: site_card,
        controller: Seat::North,
        last_flight_turn: None,
        warded: false,
    });
    for seat in [Seat::North, Seat::South] {
        let player = &mut game.position.players[seat_index(seat)];
        player.domain_established = true;
        player.mana = 20;
    }
    game.position.phase = Phase::Main;
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.turn_controller = Some(Seat::North);

    let take_spell = |game: &mut Game, seat: Seat, name: &str| {
        let player = &mut game.position.players[seat_index(seat)];
        let take = |cards: &mut Vec<CardInstance>| {
            cards
                .iter()
                .position(|card| game.rules.cards[usize::from(card.card_id.0)].id == name)
                .map(|index| cards.remove(index))
        };
        take(&mut player.hand_spellbook)
            .or_else(|| take(&mut player.spellbook))
            .expect("fixture spell card")
    };
    let first_owner = if south_owned_first {
        Seat::South
    } else {
        Seat::North
    };
    let first_name = if south_owned_first {
        "south-spell-1"
    } else {
        "north-spell-1"
    };
    let second_name = "north-spell-2";
    let first_card = take_spell(&mut game, first_owner, first_name);
    let second_card = take_spell(&mut game, Seat::North, second_name);
    let mut ids = Vec::new();
    for (card, controller) in [(first_card, first_owner), (second_card, Seat::North)] {
        let mut unit = SummonPlacement {
            card,
            controller,
            lance_count: 0,
            location: cell,
            occupied_cells: None,
            region: Region::Surface,
            stealthed: false,
            warded: false,
        }
        .into_unit();
        unit.card.enter_realm().expect("minion enters realm");
        unit.damage = 4;
        ids.push(unit.card.instance_id.clone());
        game.position.units.push(unit);
    }
    let ids: [IdentityHash; 2] = ids.try_into().expect("two fixture sources");

    if damage_deathrites {
        let target_card = take_spell(&mut game, Seat::South, "south-spell-3");
        let mut target = SummonPlacement {
            card: target_card,
            controller: Seat::South,
            lance_count: 0,
            location: cell,
            occupied_cells: None,
            region: Region::Surface,
            stealthed: false,
            warded: false,
        }
        .into_unit();
        target
            .card
            .enter_realm()
            .expect("healthy target enters realm");
        game.position.units.push(target);
    }

    // Keep the actual return Magic in North's hand for the dedicated internal guard proof.
    let return_magic = take_spell(&mut game, Seat::North, "north-spell-50");
    game.position.players[seat_index(Seat::North)]
        .hand_spellbook
        .push(return_magic);
    (game, ids)
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "keeps the accepted healing and restoration proof together"
)]
fn marked_cohort_remains_irreversible_after_healing_and_power_restoration() {
    let (mut game, ids) = marked_lifecycle_fixture(false, false);
    game.begin_minion_deaths(&ids, &[], Phase::Main, Seat::North, &mut OutcomeLog::Ignore)
        .expect("marked order pause");
    assert_eq!(game.position.phase, Phase::TriggerOrder);
    assert_eq!(game.legal_actions().unwrap().len(), 2);
    let captured = game
        .position
        .pending_deathrites
        .as_ref()
        .unwrap()
        .marked
        .clone();
    assert_eq!(captured.len(), 2);
    for id in &ids {
        assert!(
            game.position
                .units
                .iter()
                .any(|unit| unit.card.instance_id == *id && unit.death_marked)
        );
    }
    game.apply_heal_target_minion(&ids[0], Seat::North, 4, &ids[1], &mut OutcomeLog::Ignore)
        .expect("internal healing probe");
    game.grant_unit_modifier(
        (ids[1].clone(), UnitKind::Minion, Seat::North),
        TemporaryModifierKind::Power,
        20,
        &ids[0],
        None,
        &mut OutcomeLog::Ignore,
    )
    .expect("internal power probe");
    assert_eq!(game.position.units[0].damage, 0);
    assert!(game.position.units.iter().all(|unit| unit.death_marked));
    let restored = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == ids[1])
        .unwrap();
    let (_, restored_defense, _) = game.minion_current_stats(restored).unwrap();
    assert!(restored_defense > restored.damage);
    assert!(
        game.position
            .players
            .iter()
            .all(|player| player.cemetery.is_empty())
    );
    let (sources, remarked) = game
        .collect_minion_deaths(&ids)
        .expect("repeated collection");
    assert!(sources.is_empty());
    assert!(remarked.is_empty());

    let mut expected_source_ids = ids.to_vec();
    expected_source_ids.sort_unstable();
    for first_source_id in expected_source_ids {
        let mut record = game.clone();
        let mut ignore = game.clone();
        let owned = game.clone();
        let mut recorded = Vec::new();
        let action = record
                .legal_actions()
                .unwrap()
                .into_iter()
                .find(|action| matches!(&action.descriptor, ActionDescriptor::OrderTriggers { source_instance_id, .. } if *source_instance_id == first_source_id))
                .expect("issued order for source");
        let ignored_action = ignore
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|candidate| candidate.descriptor == action.descriptor)
            .expect("matching ignore order");
        let owned_action = owned
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|candidate| candidate.descriptor == action.descriptor)
            .expect("matching owned order");
        let (events, _) = record
            .apply_action_recorded(&action)
            .expect("recorded order");
        recorded.extend(events);
        ignore.apply_action(&ignored_action).expect("ignored order");
        let owned = owned
            .apply_action_owned(&owned_action)
            .expect("owned order");
        assert_eq!(record.position, ignore.position);
        assert_eq!(record.position, owned.position);
        assert_eq!(record.state_hash().unwrap(), ignore.state_hash().unwrap());
        assert_eq!(record.state_hash().unwrap(), owned.state_hash().unwrap());
        assert_eq!(
            record.legal_actions().unwrap(),
            ignore.legal_actions().unwrap()
        );
        assert_eq!(
            record.legal_actions().unwrap(),
            owned.legal_actions().unwrap()
        );
        assert!(record.position.pending_deathrites.is_none());
        assert!(record.position.units.is_empty());
        for id in &ids {
            assert_eq!(
                record.position.players[seat_index(Seat::North)]
                    .cemetery
                    .iter()
                    .filter(|card| card.instance_id == *id)
                    .count(),
                1
            );
            assert_eq!(
                recorded
                    .iter()
                    .filter(|(kind, payload)| kind == "minion-died"
                        && payload["instanceId"] == json!(id))
                    .count(),
                1
            );
        }
        assert_eq!(
            recorded
                .iter()
                .filter(|(kind, _)| kind == "site-drawn")
                .count(),
            2
        );
        assert_eq!(
            recorded
                .iter()
                .find(|(kind, _)| kind == "site-drawn")
                .unwrap()
                .1["sourceInstanceId"],
            json!(first_source_id)
        );
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "keeps the accepted custody and source-control proof together"
)]
fn start_turn_aura_destruction_keeps_custody_and_source_control_until_actual_exit() {
    let (mut game, ids) = marked_lifecycle_fixture(false, true);
    let source_id = ids[0].clone();
    let companion_id = ids[1].clone();
    let cell = Cell::parse("C3").unwrap();
    for id in &ids {
        game.position
            .units
            .iter_mut()
            .find(|unit| unit.card.instance_id == *id)
            .unwrap()
            .damage = 0;
    }
    game.apply_minion_control_change(
        Some(&UnitTarget::Minion {
            instance_id: source_id.clone(),
            seat: Seat::South,
        }),
        Seat::North,
        &companion_id,
        None,
        false,
        &mut OutcomeLog::Ignore,
    )
    .expect("North takes control of South-owned source");
    let survivor_cell = Cell::parse("A1").unwrap();
    let mut survivor_site = game.position.players[seat_index(Seat::North)]
        .atlas
        .pop()
        .expect("North survivor Site");
    survivor_site
        .enter_realm()
        .expect("survivor Site enters realm");
    game.position.sites[survivor_cell.index()] = Some(SitePosition {
        card: survivor_site,
        controller: Seat::North,
        last_flight_turn: None,
        warded: false,
    });
    let mut survivor = game
        .create_token_unit(
            Seat::South,
            "north-token",
            &source_id,
            Location {
                cell: Cell::parse("A1").unwrap(),
                region: Region::Surface,
            },
            0,
            game.position.state_version,
        )
        .expect("genuine non-Deathrite survivor token");
    survivor.card.enter_realm().expect("survivor enters realm");
    let survivor_id = survivor.card.instance_id.clone();
    game.position.units.push(survivor);
    let survivor_definition = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == survivor_id)
        .unwrap()
        .card
        .card_id;
    let CardFacts::Minion(facts) = &mut Arc::get_mut(&mut game.rules)
        .expect("unshared fixture rules")
        .cards[usize::from(survivor_definition.0)]
    .facts
    else {
        panic!("surviving token remains a minion")
    };
    facts.at_start_of_controller_turn_controller_gains_life = Some(1);
    game.apply_minion_control_change(
        Some(&UnitTarget::Minion {
            instance_id: survivor_id.clone(),
            seat: Seat::South,
        }),
        Seat::North,
        &source_id,
        Some(TemporaryControlExpiry::UntilSourceLeaves),
        false,
        &mut OutcomeLog::Ignore,
    )
    .expect("source-bound control");
    let artifact_card = {
        let player = &mut game.position.players[seat_index(Seat::South)];
        player
            .spellbook
            .iter()
            .position(|card| game.rules.cards[usize::from(card.card_id.0)].id == "south-spell-50")
            .map(|index| player.spellbook.remove(index))
            .expect("South artifact card")
    };
    let mut artifact_card = artifact_card;
    artifact_card.enter_realm().expect("artifact enters realm");
    let artifact_id = artifact_card.instance_id.clone();
    game.position.artifacts.push(ArtifactPosition {
        card: artifact_card,
        placement: ArtifactPlacement::Carried {
            bearer: UnitTarget::Minion {
                instance_id: source_id.clone(),
                seat: Seat::North,
            },
            cell: Some(cell),
        },
    });
    let aura_definition = game
        .rules
        .cards
        .binary_search_by(|definition| definition.id.as_str().cmp("north-spell-50"))
        .expect("synthetic Aura identity");
    Arc::get_mut(&mut game.rules)
        .expect("unshared fixture rules")
        .cards[aura_definition]
        .facts = CardFacts::Aura(AuraFacts {
        lent: None,
        moment: None,
        rarity: None,
        static_program: None,
        ordinary: false,
        elements: None,
        effect: AuraEffect::AtStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf,
        mana_cost: 0,
        thresholds: Thresholds::default(),
    });
    let aura_card_index = game.position.players[seat_index(Seat::North)]
        .hand_spellbook
        .iter()
        .position(|card| usize::from(card.card_id.0) == aura_definition)
        .expect("actual Aura card in North hand");
    let mut aura_card = game.position.players[seat_index(Seat::North)]
        .hand_spellbook
        .remove(aura_card_index);
    aura_card.enter_realm().expect("Aura enters realm");
    let aura_id = aura_card.instance_id.clone();
    game.position.auras.push(AuraPosition {
        card: aura_card,
        cells: vec![cell],
        controller: Seat::North,
        turn_counters: 0,
        visited_cells: BTreeSet::new(),
    });
    game.position.phase = Phase::StartTurn;
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.turn_controller = Some(Seat::North);
    game.position.pending_start_turn = Some(PendingStartTurn {
        remaining_trigger_instance_ids: vec![aura_id.clone(), survivor_id.clone()],
        seat: Seat::North,
    });
    let unprotected_position = game.position.clone();
    let site_definition = game.position.sites[cell.index()]
        .as_ref()
        .expect("occupied protected Site")
        .card
        .card_id;
    let CardFacts::Site(site_facts) = &mut Arc::get_mut(&mut game.rules)
        .expect("unshared Site rules")
        .cards[usize::from(site_definition.0)]
    .facts
    else {
        panic!("occupied Site keeps Site facts")
    };
    site_facts.cannot_be_moved_destroyed_or_modified = true;
    let protected_action = game
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| {
            matches!(
                &action.descriptor,
                ActionDescriptor::ResolveStartTurnTrigger { source_instance_id, .. }
                    if source_instance_id == &aura_id
            )
        })
        .expect("issued Aura trigger over protected Site");
    let (protected_events, _) = game
        .apply_action_recorded(&protected_action)
        .expect("Aura clauses resolve independently of Site protection");
    assert!(
        protected_events
            .iter()
            .any(|(kind, _)| kind == "aura-dispelled")
    );
    assert!(
        !protected_events
            .iter()
            .any(|(kind, _)| kind == "site-destroyed" || kind == "rubble-created")
    );
    assert!(ids.iter().all(|id| {
        game.position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == *id && unit.death_marked)
    }));
    assert!(game.position.sites[cell.index()].is_some());
    game.position = unprotected_position;
    let CardFacts::Site(site_facts) = &mut Arc::get_mut(&mut game.rules)
        .expect("unshared Site rules")
        .cards[usize::from(site_definition.0)]
    .facts
    else {
        panic!("occupied Site keeps Site facts")
    };
    site_facts.cannot_be_moved_destroyed_or_modified = false;
    let aura_action = game
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| {
            matches!(
                &action.descriptor,
                ActionDescriptor::ResolveStartTurnTrigger { source_instance_id, .. }
                    if source_instance_id == &aura_id
            )
        })
        .expect("issued Aura start-turn trigger");
    let (aura_events, _) = game
        .apply_action_recorded(&aura_action)
        .expect("Aura marks complete custody cohort");
    assert!(aura_events.iter().any(|(kind, _)| kind == "site-destroyed"));
    assert!(aura_events.iter().any(|(kind, _)| kind == "rubble-created"));
    assert!(aura_events.iter().any(|(kind, _)| kind == "aura-dispelled"));
    assert_eq!(game.position.phase, Phase::TriggerOrder);
    let pause_actions = game.legal_actions().unwrap();
    assert_eq!(pause_actions.len(), 2);
    assert!(
        pause_actions
            .iter()
            .all(|action| { matches!(action.descriptor, ActionDescriptor::OrderTriggers { .. }) })
    );
    for id in &ids {
        assert!(
            game.position
                .units
                .iter()
                .any(|unit| unit.card.instance_id == *id && unit.death_marked)
        );
        assert!(
            game.position
                .players
                .iter()
                .all(|player| { player.cemetery.iter().all(|card| card.instance_id != *id) })
        );
    }
    let source = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == source_id)
        .unwrap();
    assert!(source.death_marked);
    assert_eq!(source.card.owner, Seat::South);
    assert_eq!(source.controller, Seat::North);
    assert!(game.position.players.iter().all(|player| {
        player
            .cemetery
            .iter()
            .all(|card| card.instance_id != source_id && card.instance_id != artifact_id)
    }));
    assert!(
        matches!(&game.position.artifacts[0].placement, ArtifactPlacement::Carried { bearer: UnitTarget::Minion { instance_id, seat: Seat::North }, cell: Some(c) } if *instance_id == source_id && *c == cell)
    );
    assert_eq!(
        game.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == survivor_id)
            .unwrap()
            .controller,
        Seat::North
    );
    assert_eq!(game.position.temporary_controls.len(), 1);
    assert!(matches!(
        game.position
            .pending_deathrites
            .as_ref()
            .unwrap()
            .continuation,
        Some(ResolutionContinuation::StartTurnTriggerComplete {
            ref source_instance_id
        }) if source_instance_id == &aura_id
    ));
    assert_eq!(
        game.position
            .pending_start_turn
            .as_ref()
            .unwrap()
            .remaining_trigger_instance_ids,
        [aura_id.clone(), survivor_id.clone()]
    );
    let mut keep_live = Vec::new();
    game.revert_source_bound_controls(&mut OutcomeLog::Record(&mut keep_live))
        .unwrap();
    assert!(keep_live.is_empty());
    assert_eq!(
        game.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == survivor_id)
            .unwrap()
            .controller,
        Seat::North
    );

    for first_source in &ids {
        let mut record = game.clone();
        let mut ignore = game.clone();
        let owned = game.clone();
        let mut recorded = Vec::new();
        let action = record.legal_actions().unwrap().into_iter().find(|action| matches!(&action.descriptor, ActionDescriptor::OrderTriggers { source_instance_id, .. } if source_instance_id == first_source)).expect("issued source order");
        let ignored_action = ignore
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|candidate| candidate.descriptor == action.descriptor)
            .unwrap();
        let owned_action = owned
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|candidate| candidate.descriptor == action.descriptor)
            .unwrap();
        let (events, _) = record
            .apply_action_recorded(&action)
            .expect("recorded source");
        recorded.extend(events);
        ignore
            .apply_action(&ignored_action)
            .expect("ignored source");
        let owned = owned
            .apply_action_owned(&owned_action)
            .expect("owned source");
        assert_eq!(record.position, ignore.position);
        assert_eq!(record.position, owned.position);
        assert_eq!(record.state_hash().unwrap(), ignore.state_hash().unwrap());
        assert_eq!(record.state_hash().unwrap(), owned.state_hash().unwrap());
        assert_eq!(
            record.legal_actions().unwrap(),
            ignore.legal_actions().unwrap()
        );
        assert_eq!(
            record.legal_actions().unwrap(),
            owned.legal_actions().unwrap()
        );
        assert_eq!(
            recorded
                .iter()
                .find(|(kind, _)| kind == "site-drawn")
                .unwrap()
                .1["sourceInstanceId"],
            json!(first_source)
        );
        let artifact = record
            .position
            .artifacts
            .iter()
            .find(|artifact| artifact.card.instance_id == artifact_id)
            .unwrap();
        assert!(
            matches!(artifact.placement, ArtifactPlacement::Loose { location, region: Region::Surface } if location == cell)
        );
        assert_eq!(
            recorded
                .iter()
                .filter(|(kind, payload)| kind == "artifact-dropped"
                    && payload["bearerInstanceId"] == json!(source_id)
                    && payload["instanceId"] == json!(artifact_id)
                    && payload["owner"] == "south"
                    && payload["cell"] == "C3"
                    && payload["region"] == "surface")
                .count(),
            1
        );
        assert!(record.position.players.iter().all(|player| {
            player
                .cemetery
                .iter()
                .all(|card| card.instance_id != artifact_id)
        }));
        let survivor = record
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == survivor_id)
            .unwrap_or_else(|| panic!("survivor departed unexpectedly; events={recorded:?}"));
        assert_eq!(survivor.controller, Seat::South);
        assert!(record.position.temporary_controls.is_empty());
        let exit_index = recorded
            .iter()
            .position(|(kind, payload)| {
                kind == "minion-died" && payload["instanceId"] == json!(source_id)
            })
            .unwrap();
        let reverts: Vec<_> = recorded
            .iter()
            .enumerate()
            .filter(|(_, (kind, payload))| {
                kind == "minion-control-changed"
                    && payload["instanceId"] == json!(survivor_id)
                    && payload["seat"] == "south"
            })
            .collect();
        assert_eq!(reverts.len(), 1);
        assert!(exit_index < reverts[0].0);
        assert_eq!(
            record.position.players[seat_index(Seat::South)]
                .cemetery
                .iter()
                .filter(|card| card.instance_id == source_id)
                .count(),
            1
        );
        assert_eq!(
            record.position.players[seat_index(Seat::North)]
                .cemetery
                .iter()
                .filter(|card| card.instance_id == source_id)
                .count(),
            0
        );
        assert_eq!(
            record.position.players[seat_index(Seat::North)]
                .cemetery
                .iter()
                .filter(|card| card.instance_id == companion_id)
                .count(),
            1
        );
        assert_eq!(record.position.pending_deathrites, None);
        assert!(record.position.units.iter().all(|unit| !unit.death_marked));
        assert_eq!(record.position.pending_start_turn, None);
        assert_eq!(record.position.phase, Phase::Draw);
        assert!(record.legal_actions().unwrap().iter().any(|action| {
            matches!(
                action.descriptor,
                ActionDescriptor::Draw {
                    zone: DeckZone::Atlas,
                    ..
                }
            )
        }));
        assert!(
            !recorded.iter().any(|(kind, payload)| {
                kind == "avatar-life-gained" && payload["seat"] == "north"
            }),
            "surviving source changes controller before the continuation refilters it"
        );
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "keeps the accepted token-exit proof and assertions together"
)]
fn marked_token_uses_existing_exit_replacement_once() {
    let (mut game, ids) = marked_lifecycle_fixture(false, false);
    let token_card = game
        .create_token_unit(
            Seat::North,
            "north-token",
            &ids[0],
            Location {
                cell: Cell::parse("C3").unwrap(),
                region: Region::Surface,
            },
            0,
            game.position.state_version,
        )
        .expect("genuine token fixture");
    let mut token = token_card;
    token.card.enter_realm().unwrap();
    let token_id = token.card.instance_id.clone();
    game.position.units.push(token);
    let mut marked_ids = ids.to_vec();
    marked_ids.push(token_id.clone());
    game.begin_minion_deaths(
        &marked_ids,
        &[],
        Phase::Main,
        Seat::North,
        &mut OutcomeLog::Ignore,
    )
    .expect("token and spell minions are marked");
    assert_eq!(game.legal_actions().unwrap().len(), 2);
    assert!(game.position.players.iter().all(|player| {
        player
            .cemetery
            .iter()
            .all(|card| card.instance_id != token_id)
    }));
    assert!(
        game.position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == token_id && unit.death_marked)
    );
    let mut order_ids = ids.to_vec();
    order_ids.sort_unstable();
    for first_source in order_ids {
        let mut record = game.clone();
        let mut ignore = game.clone();
        let owned = game.clone();
        let mut recorded = Vec::new();
        let action = record.legal_actions().unwrap().into_iter().find(|action| matches!(&action.descriptor, ActionDescriptor::OrderTriggers { source_instance_id, .. } if *source_instance_id == first_source)).expect("issued source order");
        let ignored_action = ignore
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|candidate| candidate.descriptor == action.descriptor)
            .unwrap();
        let owned_action = owned
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|candidate| candidate.descriptor == action.descriptor)
            .unwrap();
        let (events, _) = record
            .apply_action_recorded(&action)
            .expect("recorded order");
        recorded.extend(events);
        ignore.apply_action(&ignored_action).expect("ignored order");
        let owned = owned
            .apply_action_owned(&owned_action)
            .expect("owned order");
        assert_eq!(record.position, ignore.position);
        assert_eq!(record.position, owned.position);
        assert_eq!(record.state_hash().unwrap(), ignore.state_hash().unwrap());
        assert_eq!(record.state_hash().unwrap(), owned.state_hash().unwrap());
        assert_eq!(
            record.legal_actions().unwrap(),
            ignore.legal_actions().unwrap()
        );
        assert_eq!(
            record.legal_actions().unwrap(),
            owned.legal_actions().unwrap()
        );
        assert_eq!(
            recorded
                .iter()
                .find(|(kind, _)| kind == "site-drawn")
                .unwrap()
                .1["sourceInstanceId"],
            json!(first_source)
        );
        assert!(
            !record
                .position
                .units
                .iter()
                .any(|unit| unit.card.instance_id == token_id)
        );
        assert!(record.position.players.iter().all(|player| {
            player
                .cemetery
                .iter()
                .all(|card| card.instance_id != token_id)
        }));
        assert_eq!(
            recorded
                .iter()
                .filter(|(kind, payload)| kind == "minion-died"
                    && payload["instanceId"] == json!(token_id))
                .count(),
            1
        );
        assert_eq!(
            recorded
                .iter()
                .filter(|(kind, payload)| kind == "minion-banished"
                    && payload["instanceId"] == json!(token_id))
                .count(),
            1
        );
        assert!(ids.iter().all(|id| {
            record.position.players[seat_index(Seat::North)]
                .cemetery
                .iter()
                .filter(|card| card.instance_id == *id)
                .count()
                == 1
        }));
        assert!(record.position.pending_deathrites.is_none());
        assert!(record.position.units.is_empty());
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "keeps the accepted operand-mutation cases and parity checks together"
)]
fn changed_deathrite_operands_fail_closed_without_losing_the_owned_wave() {
    let (mut base, ids) = marked_lifecycle_fixture(true, false);
    let healthy_target_id = base
        .position
        .units
        .iter()
        .find(|unit| !ids.contains(&unit.card.instance_id))
        .expect("separate healthy damage target")
        .card
        .instance_id
        .clone();
    base.begin_minion_deaths(&ids, &[], Phase::Main, Seat::North, &mut OutcomeLog::Ignore)
        .expect("damage Deathrite order pause");
    let cases = [
        (
            "Deathrite source controller or ability status changed before resolution",
            0,
        ),
        (
            "Deathrite source controller or ability status changed before resolution",
            1,
        ),
        ("Deathrite source footprint changed before resolution", 2),
        ("Deathrite damage operands changed before resolution", 3),
        ("Deathrite damage operands changed before resolution", 4),
    ];
    for (expected, mutation) in cases {
        let mut mutated = base.clone();
        match mutation {
            0 => {
                mutated
                    .position
                    .units
                    .iter_mut()
                    .find(|unit| unit.card.instance_id == ids[0])
                    .unwrap()
                    .controller = Seat::South;
            }
            1 => mutated
                .grant_unit_modifier(
                    (ids[0].clone(), UnitKind::Minion, Seat::North),
                    TemporaryModifierKind::Silence,
                    1,
                    &ids[1],
                    None,
                    &mut OutcomeLog::Ignore,
                )
                .unwrap(),
            2 => {
                mutated
                    .position
                    .units
                    .iter_mut()
                    .find(|unit| unit.card.instance_id == ids[0])
                    .unwrap()
                    .location = Cell::parse("D3").unwrap();
            }
            3 => mutated
                .grant_unit_modifier(
                    (ids[0].clone(), UnitKind::Minion, Seat::North),
                    TemporaryModifierKind::Power,
                    20,
                    &ids[1],
                    None,
                    &mut OutcomeLog::Ignore,
                )
                .unwrap(),
            4 => mutated
                .grant_unit_modifier(
                    (ids[0].clone(), UnitKind::Minion, Seat::North),
                    TemporaryModifierKind::Lethal,
                    1,
                    &ids[1],
                    None,
                    &mut OutcomeLog::Ignore,
                )
                .unwrap(),
            _ => unreachable!(),
        }
        let chosen = ids[0].clone();
        let action = mutated.legal_actions().unwrap().into_iter().find(|action| matches!(&action.descriptor, ActionDescriptor::OrderTriggers { source_instance_id, .. } if *source_instance_id == chosen)).expect("issued action after internal probe");
        let before_position = mutated.position.clone();
        let before_hash = mutated.state_hash().unwrap();
        let before_actions = mutated.legal_actions().unwrap();
        let mut record = mutated.clone();
        let mut ignore = mutated.clone();
        let owned = mutated.clone();
        let owned_root = owned.clone();
        let record_action = record
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|candidate| candidate.descriptor == action.descriptor)
            .unwrap();
        let ignore_action = ignore
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|candidate| candidate.descriptor == action.descriptor)
            .unwrap();
        let owned_action = owned
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|candidate| candidate.descriptor == action.descriptor)
            .unwrap();
        let record_error = record.apply_action_recorded(&record_action).unwrap_err();
        let ignore_error = ignore.apply_action(&ignore_action).unwrap_err();
        let owned_error = owned.apply_action_owned(&owned_action).unwrap_err();
        let reason = |error| match error {
            GameError::UnsupportedMechanic(reason) => reason,
            other => panic!("expected UnsupportedMechanic, got {other:?}"),
        };
        assert_eq!(reason(record_error), expected);
        assert_eq!(reason(ignore_error), expected);
        assert_eq!(reason(owned_error), expected);
        assert_eq!(record.position, before_position);
        assert_eq!(ignore.position, before_position);
        assert_eq!(record.state_hash().unwrap(), before_hash);
        assert_eq!(ignore.state_hash().unwrap(), before_hash);
        assert_eq!(record.legal_actions().unwrap(), before_actions);
        assert_eq!(ignore.legal_actions().unwrap(), before_actions);
        assert_eq!(owned_root.position, before_position);
    }

    for tap_or_damage in [false, true] {
        for first_source in &ids {
            let mut unchanged = base.clone();
            if tap_or_damage {
                let source = unchanged
                    .position
                    .units
                    .iter_mut()
                    .find(|unit| unit.card.instance_id == ids[0])
                    .unwrap();
                source.damage += 1;
                source.tapped = true;
            }
            let mut record = unchanged.clone();
            let mut ignore = unchanged.clone();
            let owned = unchanged;
            let mut events = Vec::new();
            let source = first_source.clone();
            let action = record.legal_actions().unwrap().into_iter().find(|action| matches!(&action.descriptor, ActionDescriptor::OrderTriggers { source_instance_id, .. } if *source_instance_id == source)).expect("unchanged issued source");
            let ignored_action = ignore
                .legal_actions()
                .unwrap()
                .into_iter()
                .find(|candidate| candidate.descriptor == action.descriptor)
                .unwrap();
            let owned_action = owned
                .legal_actions()
                .unwrap()
                .into_iter()
                .find(|candidate| candidate.descriptor == action.descriptor)
                .unwrap();
            let (receipt, _) = record
                .apply_action_recorded(&action)
                .expect("unchanged record");
            events.extend(receipt);
            ignore
                .apply_action(&ignored_action)
                .expect("unchanged ignore");
            let owned = owned
                .apply_action_owned(&owned_action)
                .expect("unchanged owned");
            assert_eq!(record.position, ignore.position);
            assert_eq!(record.position, owned.position);
            assert_eq!(record.state_hash().unwrap(), ignore.state_hash().unwrap());
            assert_eq!(record.state_hash().unwrap(), owned.state_hash().unwrap());
            assert_eq!(
                record.legal_actions().unwrap(),
                ignore.legal_actions().unwrap()
            );
            assert_eq!(
                record.legal_actions().unwrap(),
                owned.legal_actions().unwrap()
            );
            assert_eq!(
                events
                    .iter()
                    .filter(|(kind, _)| kind == "deathrite-damage-allocated")
                    .count(),
                4
            );
            assert_eq!(
                events
                    .iter()
                    .find(|(kind, _)| kind == "deathrite-damage-allocated")
                    .unwrap()
                    .1["sourceInstanceId"],
                json!(source)
            );
            assert_eq!(
                events
                    .iter()
                    .filter(|(kind, _)| kind == "minion-died")
                    .count(),
                2
            );
            assert!(record.position.pending_deathrites.is_none());
            assert!(ids.iter().all(|id| {
                !record
                    .position
                    .units
                    .iter()
                    .any(|unit| unit.card.instance_id == *id)
            }));
            let target = record
                .position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == healthy_target_id)
                .unwrap();
            assert_eq!(target.damage, 2);
            assert!(!target.death_marked);
        }
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "keeps the accepted post-mark exit-guard cases together"
)]
fn post_mark_zone_exit_guards_preserve_the_live_occurrence() {
    let (mut marked, ids) = marked_lifecycle_fixture(false, false);
    let (local_sources, local_marks) = marked
        .collect_minion_deaths(&ids[..1])
        .expect("single marked occurrence");
    assert_eq!(local_sources.len(), 1);
    assert_eq!(local_marks.len(), 1);
    assert!(marked.position.pending_deathrites.is_none());
    let before = marked.position.clone();
    let before_hash = marked.state_hash().unwrap();
    let mut events = Vec::new();
    assert!(matches!(
        marked.banish_units(&ids[..1], &mut OutcomeLog::Record(&mut events)),
        Err(GameError::UnsupportedMechanic(reason))
            if reason == "banishment would move a death-marked minion"
    ));
    assert_eq!(marked.position, before);
    assert_eq!(marked.state_hash().unwrap(), before_hash);
    assert!(events.is_empty());
    assert!(
        marked
            .position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == ids[0] && unit.death_marked)
    );
    let (mut unmarked, unmarked_ids) = marked_lifecycle_fixture(false, false);
    let mut banish_events = Vec::new();
    unmarked
        .banish_units(
            &unmarked_ids[..1],
            &mut OutcomeLog::Record(&mut banish_events),
        )
        .expect("unmarked banishment control");
    assert!(
        !unmarked
            .position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == unmarked_ids[0])
    );
    assert_eq!(
        banish_events
            .iter()
            .filter(|(kind, payload)| kind == "minion-banished"
                && payload["instanceId"] == json!(unmarked_ids[0]))
            .count(),
        1
    );

    let (mut game, magic_ids) = marked_lifecycle_fixture(false, false);
    let target_id = magic_ids[0].clone();
    // An untapped Avatar over the void must play a site under itself first (Codex af65379e).
    for player in &mut game.position.players {
        player.avatar.tapped = true;
    }
    let cast = game.legal_actions().unwrap().into_iter().find(|action| matches!(&action.descriptor, ActionDescriptor::CastMagic { target: Some(UnitTarget::Minion { instance_id, .. }), card_id, .. } if *instance_id == target_id && card_id == "north-spell-50")).expect("valid return Magic descriptor before mark");
    let (local_sources, local_marks) = game
        .collect_minion_deaths(&magic_ids[..1])
        .expect("target marked while keeping local captured Deathrite owner");
    assert_eq!(local_sources.len(), 1);
    assert_eq!(local_marks.len(), 1);
    assert!(game.position.pending_deathrites.is_none());
    let before_position = game.position.clone();
    let before_hash = game.state_hash().unwrap();
    let before_actions = game.legal_actions().unwrap();
    let mut record = game.clone();
    let mut ignore = game.clone();
    let owned = game.clone();
    let owned_root = owned.clone();
    let record_action = record
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|candidate| candidate.descriptor == cast.descriptor)
        .expect("same internal descriptor");
    let ignore_action = ignore
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|candidate| candidate.descriptor == cast.descriptor)
        .expect("same ignore descriptor");
    let owned_action = owned
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|candidate| candidate.descriptor == cast.descriptor)
        .expect("same owned descriptor");
    let error = record.apply_action_recorded(&record_action).unwrap_err();
    let reason = match error {
        GameError::UnsupportedMechanic(reason) => reason,
        other => panic!("expected UnsupportedMechanic, got {other:?}"),
    };
    assert_eq!(reason, "return would move a death-marked minion");
    assert!(matches!(
        ignore.apply_action(&ignore_action),
        Err(GameError::UnsupportedMechanic(reason))
            if reason == "return would move a death-marked minion"
    ));
    assert!(matches!(
        owned.apply_action_owned(&owned_action),
        Err(GameError::UnsupportedMechanic(reason))
            if reason == "return would move a death-marked minion"
    ));
    assert_eq!(record.position, before_position);
    assert_eq!(ignore.position, before_position);
    assert_eq!(owned_root.position, before_position);
    assert_eq!(record.state_hash().unwrap(), before_hash);
    assert_eq!(ignore.state_hash().unwrap(), before_hash);
    assert_eq!(record.legal_actions().unwrap(), before_actions);
    assert_eq!(ignore.legal_actions().unwrap(), before_actions);

    let (mut control, control_ids) = marked_lifecycle_fixture(false, false);
    let control_id = control_ids[0].clone();
    for player in &mut control.position.players {
        player.avatar.tapped = true;
    }
    let control_cast = control.legal_actions().unwrap().into_iter().find(|action| matches!(&action.descriptor, ActionDescriptor::CastMagic { target: Some(UnitTarget::Minion { instance_id, .. }), card_id, .. } if *instance_id == control_id && card_id == "north-spell-50")).expect("unmarked return control descriptor");
    let (receipt, _) = control
        .apply_action_recorded(&control_cast)
        .expect("unmarked return control");
    assert_eq!(
        receipt
            .iter()
            .filter(|(kind, payload)| kind == "minion-returned-to-hand"
                && payload["instanceId"] == json!(control_id))
            .count(),
        1
    );
    assert!(
        !control
            .position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == control_id)
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "proves nested Site/Aura terminal failure rollback in all execution modes"
)]
#[expect(
    clippy::items_after_statements,
    reason = "keeps private fixture builders scoped to the terminal rollback proof"
)]
fn site_aura_terminal_mixed_deathrite_rolls_back_all_execution_modes() {
    use crate::synthetic::selfplay_manifest_with;

    let encoded = selfplay_manifest_with(9402, |manifest| {
        let zero = json!({"air":0,"earth":0,"fire":0,"water":0});
        manifest["cards"] = json!({
            "avatar": {"attack":1,"cardType":"avatar","defense":1,"drawSpell":false,"life":20},
            "site": {"cardType":"site","elements":["earth"]},
            "aura": {
                "atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf": true,
                "cardType":"aura","manaCost":0,"thresholds":zero,
            },
            "deathrite": {
                "attack":1,"cardType":"minion","deathriteDamageEachUnitHere":1,
                "deathriteHeal":1,"defense":2,"manaCost":0,"thresholds":zero,
            },
        });
        manifest["decks"] = json!({
            "north":{"avatar":"avatar","atlas":vec!["site";6],"spellbook":vec!["aura";6]},
            "south":{"avatar":"avatar","atlas":vec!["site";6],"spellbook":vec!["deathrite";6]},
        });
    });
    fn take_card(game: &mut Game, seat: Seat, card_id: &str, atlas: bool) -> CardInstance {
        let player = &mut game.position.players[seat_index(seat)];
        let (hand, deck) = if atlas {
            (&mut player.hand_atlas, &mut player.atlas)
        } else {
            (&mut player.hand_spellbook, &mut player.spellbook)
        };
        let take = |cards: &mut Vec<CardInstance>| {
            cards
                .iter()
                .position(|card| game.rules.cards[usize::from(card.card_id.0)].id == card_id)
                .map(|index| cards.remove(index))
        };
        take(hand).or_else(|| take(deck)).expect("fixture card")
    }
    fn fixture(life: u16, encoded: &str) -> Game {
        let mut game = Game::from_manifest_json(encoded).expect("nested Site/Aura fixture");
        let cell = Cell::parse("C3").expect("fixture cell");
        let mut site = take_card(&mut game, Seat::North, "site", true);
        site.enter_realm().expect("Site enters realm");
        game.position.sites[cell.index()] = Some(SitePosition {
            card: site,
            controller: Seat::North,
            last_flight_turn: None,
            warded: false,
        });
        let mut aura = take_card(&mut game, Seat::North, "aura", false);
        aura.enter_realm().expect("Aura enters realm");
        let aura_id = aura.instance_id.clone();
        game.position.auras.push(AuraPosition {
            card: aura,
            cells: vec![cell],
            controller: Seat::North,
            turn_counters: 0,
            visited_cells: BTreeSet::new(),
        });
        let mut minion = take_card(&mut game, Seat::South, "deathrite", false);
        minion.enter_realm().expect("Deathrite enters realm");
        game.position.units.push(
            SummonPlacement {
                card: minion,
                controller: Seat::South,
                lance_count: 0,
                location: cell,
                occupied_cells: None,
                region: Region::Surface,
                stealthed: false,
                warded: false,
            }
            .into_unit(),
        );
        for seat in [Seat::North, Seat::South] {
            let avatar = &mut game.position.players[seat_index(seat)].avatar;
            avatar.location = cell;
            avatar.life = life;
            avatar.death_door_turn = (life == 0).then_some(0);
        }
        game.position.turn_number = 1;
        game.position.phase = Phase::StartTurn;
        game.position.active_seat = Seat::North;
        game.position.decision_seat = Seat::North;
        game.position.turn_controller = Some(Seat::North);
        game.position.pending_start_turn = Some(PendingStartTurn {
            remaining_trigger_instance_ids: vec![aura_id],
            seat: Seat::North,
        });
        game
    }

    let game = fixture(0, &encoded);
    let before_position = game.position.clone();
    let before_hash = game.state_hash().expect("before hash");
    let before_actions = game.legal_actions().expect("issued start-turn action");
    let trigger = before_actions
        .iter()
        .find(|action| {
            matches!(
                action.descriptor,
                ActionDescriptor::ResolveStartTurnTrigger { .. }
            )
        })
        .expect("issued Aura start-turn trigger")
        .clone();
    let expected = "mixed Deathrite clause at terminal damage";
    let mut diagnostic = game.clone();
    let mut diagnostic_events = Vec::new();
    let mut diagnostic_draws = Vec::new();
    assert!(matches!(
        diagnostic.apply_action_with_log(
            &trigger,
            &mut OutcomeLog::Record(&mut diagnostic_events),
            Some(&mut diagnostic_draws),
            None,
        ),
        Err(GameError::UnsupportedMechanic(ref reason)) if reason == expected
    ));
    let destroyed_at = diagnostic_events
        .iter()
        .position(|(kind, _)| kind == "site-destroyed")
        .expect("Site mutation precedes nested unsupported effect");
    let rubble_at = diagnostic_events
        .iter()
        .position(|(kind, _)| kind == "rubble-created")
        .expect("Rubble is created before nested unsupported effect");
    let allocation_at = diagnostic_events
        .iter()
        .position(|(kind, _)| kind == "deathrite-damage-allocated")
        .expect("Deathrite damage begins after Site/Aura mutation");
    assert!(destroyed_at < rubble_at && rubble_at < allocation_at);
    assert!(!diagnostic_events.iter().any(|(kind, _)| {
        matches!(
            kind.as_str(),
            "avatar-healed" | "game-ended" | "minion-died"
        )
    }));
    assert!(diagnostic.position.auras.is_empty());
    assert!(diagnostic.position.sites[Cell::parse("C3").unwrap().index()].is_none());
    assert!(
        diagnostic
            .position
            .units
            .iter()
            .any(|unit| unit.death_marked)
    );
    assert!(diagnostic_draws.is_empty());

    let mut record = game.clone();
    let mut ignore = game.clone();
    let owned_root = game.clone();
    let record_action = record
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == trigger.descriptor)
        .unwrap();
    let ignore_action = ignore
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == trigger.descriptor)
        .unwrap();
    let owned_action = owned_root
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == trigger.descriptor)
        .unwrap();
    let record_result = record.apply_action_recorded(&record_action);
    assert!(
        matches!(record_result, Err(GameError::UnsupportedMechanic(ref reason)) if reason == expected),
        "unexpected nested result: {record_result:?}"
    );
    assert!(matches!(ignore.apply_action(&ignore_action),
            Err(GameError::UnsupportedMechanic(reason)) if reason == expected));
    assert!(
        matches!(owned_root.clone().apply_action_owned(&owned_action),
            Err(GameError::UnsupportedMechanic(reason)) if reason == expected)
    );
    assert_eq!(record.position, before_position);
    assert_eq!(ignore.position, before_position);
    assert_eq!(owned_root.position, before_position);
    assert_eq!(record.state_hash().unwrap(), before_hash);
    assert_eq!(ignore.state_hash().unwrap(), before_hash);
    assert_eq!(record.legal_actions().unwrap(), before_actions);
    assert_eq!(ignore.legal_actions().unwrap(), before_actions);

    let nonterminal = fixture(20, &encoded);
    let mut nonterminal_record = nonterminal.clone();
    let action = nonterminal_record
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| {
            matches!(
                action.descriptor,
                ActionDescriptor::ResolveStartTurnTrigger { .. }
            )
        })
        .expect("nonterminal issued Aura trigger");
    nonterminal_record
        .apply_action_recorded(&action)
        .expect("nonterminal nested effect");
    let mut nonterminal_ignore = nonterminal.clone();
    let ignore_action = nonterminal_ignore
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|candidate| candidate.descriptor == action.descriptor)
        .unwrap();
    nonterminal_ignore
        .apply_action(&ignore_action)
        .expect("nonterminal ignored effect");
    let owned_action = nonterminal
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|candidate| candidate.descriptor == action.descriptor)
        .unwrap();
    let nonterminal_owned = nonterminal
        .clone()
        .apply_action_owned(&owned_action)
        .expect("nonterminal owned effect");
    assert_eq!(nonterminal_record.position, nonterminal_ignore.position);
    assert_eq!(nonterminal_record.position, nonterminal_owned.position);
    assert_eq!(
        nonterminal_record.legal_actions().unwrap(),
        nonterminal_ignore.legal_actions().unwrap()
    );
    assert_eq!(
        nonterminal_record.legal_actions().unwrap(),
        nonterminal_owned.legal_actions().unwrap()
    );
    assert!(nonterminal_record.position.pending_deathrites.is_none());
    assert!(nonterminal_record.position.auras.is_empty());
    assert!(nonterminal_record.position.sites[Cell::parse("C3").unwrap().index()].is_none());
    assert!(
        nonterminal_record.position.players[seat_index(Seat::South)]
            .cemetery
            .iter()
            .any(|card| game.rules.cards[usize::from(card.card_id.0)].id == "deathrite")
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "proves Crater finishes its entire same-event grid before terminal Deathrites"
)]
fn crater_double_avatar_terminal_completes_grid_before_deathrite() {
    use crate::synthetic::selfplay_manifest_with;

    let encoded = selfplay_manifest_with(9403, |manifest| {
        let zero = json!({"air":0,"earth":0,"fire":0,"water":0});
        manifest["cards"] = json!({
            "avatar":{"attack":1,"cardType":"avatar","defense":1,"drawSpell":false,"life":20},
            "site":{"cardType":"site","elements":["earth"]},
            "crater":{
                "cardType":"magic","damageUnitsAboveAndBelowTargetSiteByManhattanDistance":[1,1,1,1,1],
                "destroyTargetSite":true,"discardSiteAsAdditionalCost":true,"manaCost":0,"thresholds":zero,
            },
            "deathrite":{
                "attack":1,"cardType":"minion","deathriteDamageEachUnitHere":1,
                "deathriteDrawSite":true,"defense":1,
                "manaCost":0,"thresholds":zero,
            },
        });
        manifest["decks"] = json!({
            "north":{"avatar":"avatar","atlas":vec!["site";6],"spellbook":vec!["crater";6]},
            "south":{"avatar":"avatar","atlas":vec!["site";6],"spellbook":vec!["deathrite";6]},
        });
    });
    let mut game = Game::from_manifest_json(&encoded).expect("terminal Crater fixture");
    let cell = Cell::parse("C3").expect("target Site");
    let take = |game: &mut Game, seat: Seat, card_id: &str, atlas: bool| {
        let player = &mut game.position.players[seat_index(seat)];
        let (hand, deck) = if atlas {
            (&mut player.hand_atlas, &mut player.atlas)
        } else {
            (&mut player.hand_spellbook, &mut player.spellbook)
        };
        let take_from = |cards: &mut Vec<CardInstance>| {
            cards
                .iter()
                .position(|card| game.rules.cards[usize::from(card.card_id.0)].id == card_id)
                .map(|index| cards.remove(index))
        };
        take_from(hand)
            .or_else(|| take_from(deck))
            .expect("fixture card")
    };
    let mut site = take(&mut game, Seat::South, "site", true);
    site.enter_realm().expect("Site enters realm");
    game.position.sites[cell.index()] = Some(SitePosition {
        card: site,
        controller: Seat::South,
        last_flight_turn: None,
        warded: false,
    });
    let mut deathrite = take(&mut game, Seat::South, "deathrite", false);
    deathrite.enter_realm().expect("Deathrite enters realm");
    let deathrite_id = deathrite.instance_id.clone();
    game.position.units.push(
        SummonPlacement {
            card: deathrite,
            controller: Seat::South,
            lance_count: 0,
            location: cell,
            occupied_cells: None,
            region: Region::Surface,
            stealthed: false,
            warded: false,
        }
        .into_unit(),
    );
    for seat in [Seat::North, Seat::South] {
        let player = &mut game.position.players[seat_index(seat)];
        player.avatar.location = cell;
        player.avatar.life = 0;
        player.avatar.death_door_turn = Some(0);
        player.domain_established = true;
        player.mana = 20;
    }
    game.position.turn_number = 1;
    game.position.phase = Phase::Main;
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.turn_controller = Some(Seat::North);
    let action = game
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| {
            matches!(&action.descriptor, ActionDescriptor::CastMagic {
                card_id, target_location: Some(location), ..
            } if card_id == "crater" && location.cell == cell)
        })
        .expect("issued Crater at the occupied Site");
    let (events, _) = game
        .apply_action_recorded(&action)
        .expect("terminal Crater resolves");
    assert!(game.position.terminal.is_some());
    assert_eq!(
        game.position
            .players
            .iter()
            .map(|player| player.avatar.life)
            .collect::<Vec<_>>(),
        [0, 0]
    );
    for avatar in [Seat::North, Seat::South] {
        assert!(
            events.iter().any(|(kind, payload)| {
                kind == "death-blow" && payload["seat"] == json!(avatar)
            }),
            "both terminal avatars are hit: {events:?}"
        );
    }
    let damage_allocations = events
        .iter()
        .filter(|(kind, _)| kind == "magic-damage-allocated")
        .count();
    assert_eq!(
        damage_allocations, 3,
        "grid includes both avatars and the Deathrite: {events:?}"
    );
    let terminal_at = events
        .iter()
        .position(|(kind, _)| kind == "game-ended")
        .unwrap();
    assert!(
        events
            .iter()
            .enumerate()
            .filter(|(_, (kind, _))| kind == "magic-damage-allocated")
            .all(|(index, _)| index < terminal_at)
    );
    assert!(events.iter().any(|(kind, _)| kind == "rubble-created"));
    assert!(!events.iter().any(|(kind, payload)| {
        kind == "site-drawn" && payload["sourceInstanceId"] == json!(deathrite_id)
    }));
    assert!(
        !events
            .iter()
            .any(|(kind, _)| kind == "deathrite-damage-allocated")
    );
    assert!(
        game.position
            .units
            .iter()
            .any(|unit| { unit.card.instance_id == deathrite_id && unit.death_marked }),
        "the actual harmful Damage 1 Deathrite remains marked but inert after terminal grid resolution"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "proves terminal Site/Aura draw failure stops all remaining owned work"
)]
fn site_aura_failed_draw_stops_remaining_deathrite_and_parent_work() {
    let (mut game, sources) = marked_lifecycle_fixture(false, false);
    let aura_definition = game
        .rules
        .cards
        .binary_search_by(|definition| definition.id.as_str().cmp("north-spell-50"))
        .expect("reserved synthetic Aura definition");
    Arc::get_mut(&mut game.rules)
        .expect("unshared fixture rules")
        .cards[aura_definition]
        .facts = CardFacts::Aura(AuraFacts {
        lent: None,
        moment: None,
        rarity: None,
        static_program: None,
        ordinary: false,
        elements: None,
        effect: AuraEffect::AtStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf,
        mana_cost: 0,
        thresholds: Thresholds::default(),
    });
    let aura_card_index = game.position.players[seat_index(Seat::North)]
        .hand_spellbook
        .iter()
        .position(|card| {
            card.card_id.0
                == u16::try_from(aura_definition).expect("fixture definition fits CardId")
        })
        .expect("actual Aura card in North hand");
    let mut aura_card = game.position.players[seat_index(Seat::North)]
        .hand_spellbook
        .remove(aura_card_index);
    aura_card.enter_realm().expect("Aura enters realm");
    let aura_id = aura_card.instance_id.clone();
    let cell = Cell::parse("C3").unwrap();
    game.position.auras.push(AuraPosition {
        card: aura_card,
        cells: vec![cell],
        controller: Seat::North,
        turn_counters: 0,
        visited_cells: BTreeSet::new(),
    });
    game.position.players[seat_index(Seat::North)].atlas.clear();
    game.position.phase = Phase::StartTurn;
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.turn_controller = Some(Seat::North);
    game.position.pending_start_turn = Some(PendingStartTurn {
        remaining_trigger_instance_ids: vec![aura_id.clone()],
        seat: Seat::North,
    });
    let trigger = game.legal_actions().unwrap().into_iter().find(|action| {
            matches!(&action.descriptor, ActionDescriptor::ResolveStartTurnTrigger { source_instance_id, .. }
                if source_instance_id == &aura_id)
        }).expect("issued Aura start-turn trigger");
    let (trigger_events, _) = game
        .apply_action_recorded(&trigger)
        .expect("Aura makes full destination before pause");
    assert!(
        trigger_events
            .iter()
            .any(|(kind, _)| kind == "aura-dispelled")
    );
    assert!(
        trigger_events
            .iter()
            .any(|(kind, _)| kind == "site-destroyed")
    );
    assert!(
        trigger_events
            .iter()
            .any(|(kind, _)| kind == "rubble-created")
    );
    for id in &sources {
        assert!(
            game.position
                .units
                .iter()
                .any(|unit| unit.card.instance_id == *id && unit.death_marked)
        );
    }
    let pending = game
        .position
        .pending_deathrites
        .as_ref()
        .expect("ordered DrawSite cohort");
    let initial_sources = pending.batches[0]
        .active_remaining
        .iter()
        .map(|source| source.instance_id.clone())
        .collect::<Vec<_>>();
    assert_eq!(initial_sources.len(), 2);
    let first_action = game
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| {
            matches!(&action.descriptor, ActionDescriptor::OrderTriggers { source_instance_id, .. }
                if source_instance_id == &initial_sources[0])
        })
        .expect("first actual source-order choice");
    let (events, _) = game
        .apply_action_recorded(&first_action)
        .expect("first failed Atlas draw terminates");
    assert!(game.position.terminal.is_some());
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "site-drawn")
            .count(),
        0
    );
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "deathrite-draw-site")
            .count(),
        0
    );
    assert_eq!(game.position.auras.len(), 0);
    assert!(game.position.sites[cell.index()].is_none());
    assert!(
        game.position.pending_deathrites.is_some(),
        "remaining marked work stays inert after terminal draw failure"
    );
    let pending = game.position.pending_deathrites.as_ref().unwrap();
    assert!(matches!(pending.continuation,
            Some(ResolutionContinuation::StartTurnTriggerComplete { ref source_instance_id })
                if source_instance_id == &aura_id));
    assert_eq!(
        pending.batches[0].resolving.len(),
        1,
        "the second source does not run after terminal draw failure"
    );
    assert!(sources.iter().all(|id| {
        game.position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == *id && unit.death_marked)
    }));
    assert!(
        game.position.players[seat_index(Seat::North)]
            .cemetery
            .iter()
            .any(|card| card.instance_id == aura_id)
    );
    assert!(
        sources
            .iter()
            .all(|id| !game.position.players[seat_index(Seat::North)]
                .cemetery
                .iter()
                .any(|card| card.instance_id == *id)),
        "neither source departs after the terminal draw interruption"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "keeps the full terminal Crater continuation proof together"
)]
fn crater_terminal_draw_failure_keeps_the_held_magic_and_remaining_source_inert() {
    let (mut game, sources) = marked_lifecycle_fixture(false, false);
    let cell = Cell::parse("C3").unwrap();
    let magic_definition = game
        .rules
        .cards
        .binary_search_by(|definition| definition.id.as_str().cmp("north-spell-50"))
        .expect("reserved synthetic Crater definition");
    Arc::get_mut(&mut game.rules)
        .expect("unshared fixture rules")
        .cards[magic_definition]
        .facts = CardFacts::Magic(MagicFacts {
        rarity: None,
        ordinary: false,
        also_cast_by: Vec::new(),
        cast_from_cemetery_then_banished: false,
        elements: None,
        discard_card_as_additional_cost: true,
        effect: MagicEffect::DestroyTargetSiteWithDamageGrid([0; 5]),
        mana_cost: 0,
        pay_life_as_additional_cost: None,
        thresholds: Thresholds::default(),
    });
    let north = &mut game.position.players[seat_index(Seat::North)];
    north.atlas.clear();
    north.hand_atlas.truncate(1);
    let magic_id = north
        .hand_spellbook
        .iter()
        .find(|card| game.rules.cards[usize::from(card.card_id.0)].id == "north-spell-50")
        .expect("actual held Crater")
        .instance_id
        .clone();
    let atlas_cost_id = north.hand_atlas[0].instance_id.clone();
    let site_id = game.position.sites[cell.index()]
        .as_ref()
        .unwrap()
        .card
        .instance_id
        .clone();
    // An untapped Avatar over the void must play a site under itself first (Codex af65379e).
    for player in &mut game.position.players {
        player.avatar.tapped = true;
    }
    let cast = game
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| {
            matches!(&action.descriptor, ActionDescriptor::CastMagic {
                card_instance_id, card_id, target_site_instance_id: Some(target),
                discard_site_instance_id: Some(discard), ..
            } if card_instance_id == &magic_id && card_id == "north-spell-50"
                && target == &site_id && discard == &atlas_cost_id)
        })
        .expect("issued Crater with an actual Atlas discard cost");
    let (cast_events, _) = game
        .apply_action_recorded(&cast)
        .expect("Crater casts and pauses");
    assert!(
        cast_events
            .iter()
            .any(|(kind, payload)| kind == "card-discarded"
                && payload["instanceId"] == json!(atlas_cost_id))
    );
    assert!(cast_events.iter().any(|(kind, _)| kind == "site-destroyed"));
    assert!(cast_events.iter().any(|(kind, _)| kind == "rubble-created"));
    assert_eq!(game.position.sites[cell.index()], None);
    assert_eq!(
        game.position.players[seat_index(Seat::North)].atlas.len(),
        0
    );
    assert!(sources.iter().all(|id| {
        game.position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == *id && unit.death_marked)
    }));
    assert!(
        matches!(game.position.pending_deathrites.as_ref().unwrap().continuation,
            Some(ResolutionContinuation::MagicResolved { ref resolution, .. })
                if resolution.instance_id == magic_id)
    );
    let first_source = game.position.pending_deathrites.as_ref().unwrap().batches[0]
        .active_remaining[0]
        .instance_id
        .clone();
    let order = game
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| {
            matches!(&action.descriptor, ActionDescriptor::OrderTriggers { source_instance_id, .. }
                if source_instance_id == &first_source)
        })
        .expect("issued first Crater cohort order");
    let (draw_events, _) = game
        .apply_action_recorded(&order)
        .expect("empty actual Atlas draw reaches the terminal rule");
    assert!(game.position.terminal.is_some());
    assert!(!draw_events.iter().any(|(kind, _)| kind == "site-drawn"));
    assert!(!draw_events.iter().any(|(kind, _)| kind == "magic-resolved"));
    assert_eq!(game.position.auras.len(), 0);
    assert!(sources.iter().all(|id| {
        game.position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == *id && unit.death_marked)
    }));
    let pending = game.position.pending_deathrites.as_ref().unwrap();
    assert!(matches!(pending.continuation,
            Some(ResolutionContinuation::MagicResolved { ref resolution, .. })
                if resolution.instance_id == magic_id));
    assert_eq!(
        pending.batches[0].resolving.len(),
        1,
        "the second Crater-created Deathrite remains unexecuted"
    );
    assert!(
        !game.position.players[seat_index(Seat::North)]
            .cemetery
            .iter()
            .any(|card| card.instance_id == magic_id),
        "the held Crater is not finalized after nested terminal failure"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "proves Crater's nested Damage 1 plus Heal 1 terminal rollback"
)]
fn crater_terminal_mixed_deathrite_rolls_back_all_execution_modes() {
    fn fixture(terminal: bool) -> (Game, [IdentityHash; 2]) {
        let (mut game, sources) = marked_lifecycle_fixture(false, false);
        let cell = Cell::parse("C3").unwrap();
        let site_id = game.position.sites[cell.index()]
            .as_ref()
            .unwrap()
            .card
            .card_id;
        let CardFacts::Site(site) =
            &mut Arc::get_mut(&mut game.rules).unwrap().cards[usize::from(site_id.0)].facts
        else {
            panic!("target Site")
        };
        site.elements = ElementSet::empty().with(Element::Earth);
        for source_id in &sources {
            let card_id = game
                .position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == *source_id)
                .unwrap()
                .card
                .card_id;
            let CardFacts::Minion(facts) =
                &mut Arc::get_mut(&mut game.rules).unwrap().cards[usize::from(card_id.0)].facts
            else {
                panic!("Deathrite")
            };
            facts.attack = 1;
            facts.defense = 1;
            facts.waterbound = false;
            facts.submerge = false;
            facts.deathrite_damage_each_unit_here = Some(1);
            facts.deathrite_draw_site = false;
            facts.deathrite_heal = Some(1);
            game.recompile_deathrites();
            let unit = game
                .position
                .units
                .iter_mut()
                .find(|unit| unit.card.instance_id == *source_id)
                .unwrap();
            unit.damage = 1;
            unit.region = Region::Surface;
        }
        let north = &mut game.position.players[seat_index(Seat::North)];
        north.atlas.clear();
        north.hand_atlas.truncate(1);
        for player in &mut game.position.players {
            player.domain_established = true;
            player.mana = 20;
            player.avatar.location = cell;
            player.avatar.life = if terminal { 0 } else { 20 };
            player.avatar.death_door_turn = terminal.then_some(1);
        }
        let crater_index = game
            .rules
            .cards
            .binary_search_by(|definition| definition.id.as_str().cmp("north-spell-50"))
            .unwrap();
        Arc::get_mut(&mut game.rules).unwrap().cards[crater_index].facts =
            CardFacts::Magic(MagicFacts {
                rarity: None,
                ordinary: false,
                also_cast_by: Vec::new(),
                cast_from_cemetery_then_banished: false,
                elements: None,
                discard_card_as_additional_cost: true,
                effect: MagicEffect::DestroyTargetSiteWithDamageGrid([0; 5]),
                mana_cost: 0,
                pay_life_as_additional_cost: None,
                thresholds: Thresholds::default(),
            });
        game.position.turn_number = 2;
        game.position.phase = Phase::Main;
        game.position.active_seat = Seat::North;
        game.position.decision_seat = Seat::North;
        game.position.turn_controller = Some(Seat::North);
        let _ = game.legal_actions().unwrap();
        (game, sources)
    }
    fn cast_and_pause(game: &Game) -> (Game, IdentityHash, Vec<(String, Value)>) {
        let mut pause = game.clone();
        let cast = pause
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|action| {
                matches!(
                    &action.descriptor,
                    ActionDescriptor::CastMagic { card_id, target_site_instance_id: Some(_),
                        discard_site_instance_id: Some(_), .. } if card_id == "north-spell-50"
                )
            })
            .expect("issued Crater after the Site, sources and Atlas are ready");
        let (events, _) = pause
            .apply_action_recorded(&cast)
            .expect("Crater creates Rubble and death order");
        let source = pause.position.pending_deathrites.as_ref().unwrap().batches[0]
            .active_remaining[0]
            .instance_id
            .clone();
        (pause, source, events)
    }
    fn complete(pause: &Game, first_source: &IdentityHash) -> Game {
        let mut branch = pause.clone();
        while branch.position.phase == Phase::TriggerOrder {
            let action = branch.legal_actions().unwrap().into_iter().find(|action| matches!(
                    &action.descriptor, ActionDescriptor::OrderTriggers { source_instance_id, .. }
                        if branch.position.pending_deathrites.as_ref().unwrap().batches[0].resolving.is_empty()
                            && source_instance_id == first_source
                        || !branch.position.pending_deathrites.as_ref().unwrap().batches[0].resolving.is_empty()
                )).unwrap();
            branch
                .apply_action(&action)
                .expect("nonterminal Crater cohort completes");
        }
        branch
    }
    fn complete_recorded(
        pause: &Game,
        first_source: &IdentityHash,
    ) -> (Game, Vec<(String, Value)>) {
        let mut branch = pause.clone();
        let mut first = true;
        let mut events = Vec::new();
        while branch.position.phase == Phase::TriggerOrder {
            let action = branch.legal_actions().unwrap().into_iter().find(|action| matches!(
                    &action.descriptor, ActionDescriptor::OrderTriggers { source_instance_id, .. }
                        if !first || source_instance_id == first_source
                )).unwrap();
            events.extend(
                branch
                    .apply_action_recorded(&action)
                    .expect("recorded Crater source completes")
                    .0,
            );
            first = false;
        }
        (branch, events)
    }
    fn complete_owned(pause: &Game, first_source: &IdentityHash) -> Game {
        let mut branch = pause.clone();
        let mut first = true;
        while branch.position.phase == Phase::TriggerOrder {
            let action = branch.legal_actions().unwrap().into_iter().find(|action| matches!(
                    &action.descriptor, ActionDescriptor::OrderTriggers { source_instance_id, .. }
                        if !first || source_instance_id == first_source
                )).unwrap();
            branch = branch
                .apply_action_owned(&action)
                .expect("owned Crater source completes");
            first = false;
        }
        branch
    }

    // A single mixed Deathrite resolves inside the issued Crater action itself;
    // the two-source ordering rollback below remains a separate compatibility proof.
    let (mut same_cast_terminal, same_cast_sources) = fixture(true);
    let source_id = same_cast_sources[0].clone();
    let quiet_id = same_cast_sources[1].clone();
    let quiet_definition = same_cast_terminal
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == quiet_id)
        .expect("second marked body")
        .card
        .card_id;
    let CardFacts::Minion(quiet_facts) = &mut Arc::get_mut(&mut same_cast_terminal.rules)
        .expect("unshared rules")
        .cards[usize::from(quiet_definition.0)]
    .facts
    else {
        panic!("second marked body is a Minion")
    };
    quiet_facts.deathrite_damage_each_unit_here = None;
    quiet_facts.deathrite_heal = None;
    same_cast_terminal.recompile_deathrites();
    let quiet = same_cast_terminal
        .position
        .units
        .iter_mut()
        .find(|unit| unit.card.instance_id == quiet_id)
        .unwrap();
    quiet.damage = 0;
    quiet.location = Cell::parse("D4").unwrap();
    let cast = same_cast_terminal
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|action| matches!(
                &action.descriptor,
                ActionDescriptor::CastMagic {
                    card_id,
                    target_site_instance_id: Some(target),
                    discard_site_instance_id: Some(_),
                    ..
                } if card_id == "north-spell-50"
                    && target == &same_cast_terminal.position.sites[Cell::parse("C3").unwrap().index()]
                        .as_ref().unwrap().card.instance_id
            ))
            .expect("issued cost-bearing Crater for one mixed Deathrite");
    let ActionDescriptor::CastMagic {
        card_instance_id: cast_id,
        discard_site_instance_id: Some(cost_site_id),
        ..
    } = &cast.descriptor
    else {
        unreachable!("selected descriptor is a paid Crater cast")
    };
    let parent_position = same_cast_terminal.position.clone();
    let parent_hash = same_cast_terminal.state_hash().unwrap();
    let parent_actions = same_cast_terminal.legal_actions().unwrap();
    let mut diagnostic = same_cast_terminal.clone();
    let mut diagnostic_events = Vec::new();
    let diagnostic_result = diagnostic.apply_action_with_log(
        &cast,
        &mut OutcomeLog::Record(&mut diagnostic_events),
        None,
        None,
    );
    let expected = "mixed Deathrite clause at terminal damage";
    assert!(
        matches!(diagnostic_result,
            Err(GameError::UnsupportedMechanic(ref reason)) if reason == expected),
        "same-action Crater result={diagnostic_result:?}; events={diagnostic_events:?}"
    );
    let cost_discarded_at = diagnostic_events
        .iter()
        .position(|(kind, payload)| {
            kind == "card-discarded" && payload["instanceId"] == json!(cost_site_id)
        })
        .expect("the real additional cost was paid before nested failure");
    let site_destroyed_at = diagnostic_events
        .iter()
        .position(|(kind, payload)| {
            kind == "site-destroyed"
                && payload["instanceId"]
                    == json!(
                        same_cast_terminal.position.sites[Cell::parse("C3").unwrap().index()]
                            .as_ref()
                            .unwrap()
                            .card
                            .instance_id
                    )
        })
        .expect("the target Site was destroyed before nested failure");
    let rubble_created_at = diagnostic_events
        .iter()
        .position(|(kind, _)| kind == "rubble-created")
        .expect("the target was replaced by Rubble before nested failure");
    let damage_at = diagnostic_events
        .iter()
        .position(|(kind, payload)| {
            kind == "deathrite-damage-allocated" && payload["sourceInstanceId"] == json!(source_id)
        })
        .expect("the one mixed Deathrite reached its damage clause");
    assert!(cost_discarded_at < site_destroyed_at);
    assert!(site_destroyed_at < rubble_created_at && rubble_created_at < damage_at);
    let damage_sources: Vec<_> = diagnostic_events
        .iter()
        .filter(|(kind, _)| kind == "deathrite-damage-allocated")
        .map(|(_, payload)| payload["sourceInstanceId"].as_str().unwrap())
        .collect();
    assert!(!damage_sources.is_empty());
    assert!(
        damage_sources
            .iter()
            .all(|actual| *actual == source_id.to_string()),
        "only the selected mixed source executes in this transaction: {diagnostic_events:?}"
    );
    assert!(
        !diagnostic_events
            .iter()
            .any(|(kind, _)| kind == "avatar-healed")
    );
    assert!(diagnostic.position.sites[Cell::parse("C3").unwrap().index()].is_none());
    assert!(diagnostic.position.rubble[Cell::parse("C3").unwrap().index()].is_some());
    assert!(
        diagnostic.position.players[seat_index(Seat::North)]
            .cemetery
            .iter()
            .any(|card| card.instance_id == *cost_site_id)
    );
    for (name, mut failed) in [
        ("Record", same_cast_terminal.clone()),
        ("Ignore", same_cast_terminal.clone()),
        ("owned", same_cast_terminal.clone()),
    ] {
        let action = failed
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|candidate| candidate.descriptor == cast.descriptor)
            .expect("the same issued Crater remains available");
        let result = match name {
            "Record" => failed.apply_action_recorded(&action).map(|_| ()),
            "Ignore" => failed.apply_action(&action),
            _ => failed.clone().apply_action_owned(&action).map(|_| ()),
        };
        assert!(
            matches!(result,
                Err(GameError::UnsupportedMechanic(ref reason)) if reason == expected),
            "{name} Crater result={result:?}"
        );
        assert_eq!(failed.position, parent_position, "{name} restores Position");
        assert_eq!(
            failed.state_hash().unwrap(),
            parent_hash,
            "{name} restores hash"
        );
        assert_eq!(
            failed.legal_actions().unwrap(),
            parent_actions,
            "{name} restores frontier"
        );
    }
    let mut same_facts_control = same_cast_terminal.clone();
    for player in &mut same_facts_control.position.players {
        player.avatar.life = 20;
        player.avatar.death_door_turn = None;
    }
    let control_cast = same_facts_control
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == cast.descriptor)
        .expect("same-facts life-20 Crater control");
    let control_parent = same_facts_control.clone();
    let control_parent_position = control_parent.position.clone();
    let control_parent_hash = control_parent.state_hash().unwrap();
    let control_parent_actions = control_parent.legal_actions().unwrap();
    let (control_events, _) = same_facts_control
        .apply_action_recorded(&control_cast)
        .expect("same facts complete when neither Avatar is at Death's Door");
    assert!(control_events.iter().any(|(kind, payload)| {
        kind == "deathrite-damage-allocated" && payload["sourceInstanceId"] == json!(source_id)
    }));
    assert!(control_events.iter().any(|(kind, payload)| {
        kind == "avatar-healed" && payload["sourceInstanceId"] == json!(source_id)
    }));
    assert_eq!(
        control_events
            .iter()
            .filter(|(kind, payload)| {
                kind == "magic-resolved" && payload["instanceId"] == json!(cast_id)
            })
            .count(),
        1
    );
    assert!(same_facts_control.position.rubble[Cell::parse("C3").unwrap().index()].is_some());
    assert!(same_facts_control.position.pending_deathrites.is_none());
    assert!(
        same_facts_control.position.players[seat_index(Seat::North)]
            .cemetery
            .iter()
            .any(|card| card.instance_id == *cast_id)
    );
    assert!(
        same_facts_control.position.players[seat_index(Seat::North)]
            .cemetery
            .iter()
            .any(|card| card.instance_id == *cost_site_id)
    );
    assert!(
        !same_facts_control
            .position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == quiet_id)
    );
    assert!(
        same_facts_control.position.players[seat_index(Seat::North)]
            .cemetery
            .iter()
            .any(|card| card.instance_id == quiet_id)
    );
    assert!(
        !same_facts_control
            .position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == source_id)
    );
    assert_ne!(same_facts_control.position, control_parent.position);
    let control_result_position = same_facts_control.position.clone();
    let control_result_hash = same_facts_control.state_hash().unwrap();
    let control_result_actions = same_facts_control.legal_actions().unwrap();

    let mut ignored_control = control_parent.clone();
    let ignored_cast = ignored_control
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == cast.descriptor)
        .expect("same-facts Ignore Crater control");
    ignored_control
        .apply_action(&ignored_cast)
        .expect("same-facts Ignore Crater completes");
    let owned_control_parent = control_parent.clone();
    let owned_cast = owned_control_parent
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == cast.descriptor)
        .expect("same-facts owned Crater control");
    let owned_control = owned_control_parent
        .apply_action_owned(&owned_cast)
        .expect("same-facts owned Crater completes");
    for (name, result) in [("Ignore", &ignored_control), ("owned", &owned_control)] {
        assert_eq!(
            result.position, control_result_position,
            "same-facts {name} Position matches Record, including PRNG"
        );
        assert_eq!(
            result.state_hash().unwrap(),
            control_result_hash,
            "same-facts {name} hash matches Record"
        );
        assert_eq!(
            result.legal_actions().unwrap(),
            control_result_actions,
            "same-facts {name} frontier matches Record"
        );
    }
    assert_eq!(control_parent.position, control_parent_position);
    assert_eq!(control_parent.state_hash().unwrap(), control_parent_hash);
    assert_eq!(
        control_parent.legal_actions().unwrap(),
        control_parent_actions
    );

    let (terminal, sources) = fixture(true);
    let (pause, first_source, cast_events) = cast_and_pause(&terminal);
    assert!(sources.iter().all(|id| {
        pause
            .position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == *id && unit.death_marked)
    }));
    assert!(pause.position.rubble[Cell::parse("C3").unwrap().index()].is_some());
    let site_destroyed = cast_events
        .iter()
        .position(|(kind, _)| kind == "site-destroyed")
        .unwrap();
    let rubble_created = cast_events
        .iter()
        .position(|(kind, _)| kind == "rubble-created")
        .unwrap();
    assert!(site_destroyed < rubble_created);
    assert!(
        !cast_events
            .iter()
            .any(|(kind, _)| kind == "magic-damage-allocated"),
        "the zero grid leaves terminal damage for the actual Deathrite"
    );
    let order = pause
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| {
            matches!(
                &action.descriptor, ActionDescriptor::OrderTriggers { source_instance_id, .. }
                    if source_instance_id == &first_source
            )
        })
        .unwrap();
    let expected = "mixed Deathrite clause at terminal damage";
    let mut diagnostic = pause.clone();
    let mut diagnostic_events = Vec::new();
    let diagnostic_result = diagnostic.apply_action_with_log(
        &order,
        &mut OutcomeLog::Record(&mut diagnostic_events),
        None,
        None,
    );
    assert!(
        matches!(diagnostic_result,
            Err(GameError::UnsupportedMechanic(ref reason)) if reason == expected),
        "Crater nested terminal result={diagnostic_result:?}; events={diagnostic_events:?}"
    );
    assert!(
        pause.position.rubble[Cell::parse("C3").unwrap().index()].is_some(),
        "the issued Crater completed Site replacement before nested resolution"
    );
    assert!(
        diagnostic_events
            .iter()
            .any(|(kind, _)| kind == "deathrite-damage-allocated")
    );
    assert!(
        !diagnostic_events
            .iter()
            .any(|(kind, _)| kind == "avatar-healed")
    );
    let parent_position = pause.position.clone();
    let parent_hash = pause.state_hash().unwrap();
    let parent_actions = pause.legal_actions().unwrap();
    let mut record = pause.clone();
    let mut ignore = pause.clone();
    let owned = pause.clone();
    let record_action = record
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == order.descriptor)
        .unwrap();
    let ignore_action = ignore
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == order.descriptor)
        .unwrap();
    let owned_action = owned
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == order.descriptor)
        .unwrap();
    assert!(matches!(record.apply_action_recorded(&record_action),
            Err(GameError::UnsupportedMechanic(ref reason)) if reason == expected));
    assert!(matches!(ignore.apply_action(&ignore_action),
            Err(GameError::UnsupportedMechanic(reason)) if reason == expected));
    assert!(matches!(owned.clone().apply_action_owned(&owned_action),
            Err(GameError::UnsupportedMechanic(reason)) if reason == expected));
    for failed in [&record, &ignore, &owned] {
        assert_eq!(failed.position, parent_position);
        assert_eq!(failed.state_hash().unwrap(), parent_hash);
        assert_eq!(failed.legal_actions().unwrap(), parent_actions);
    }

    let (nonterminal, sources) = fixture(false);
    let (pause, first_source, _) = cast_and_pause(&nonterminal);
    let (record, recorded_events) = complete_recorded(&pause, &first_source);
    let ignore = complete(&pause, &first_source);
    let owned = complete_owned(&pause, &first_source);
    assert_eq!(record.position, ignore.position);
    assert_eq!(record.position, owned.position);
    assert!(record.position.rubble[Cell::parse("C3").unwrap().index()].is_some());
    assert!(record.position.pending_deathrites.is_none());
    assert!(record.position.terminal.is_none());
    assert!(record.position.players[seat_index(Seat::North)].avatar.life > 0);
    assert!(sources.iter().all(|id| {
        record.position.players[seat_index(Seat::North)]
            .cemetery
            .iter()
            .any(|card| card.instance_id == *id)
    }));
    assert!(
        recorded_events
            .iter()
            .any(|(kind, _)| kind == "deathrite-damage-allocated")
    );
    assert!(
        recorded_events
            .iter()
            .any(|(kind, _)| kind == "avatar-healed")
    );
    assert_eq!(
        recorded_events
            .iter()
            .filter(|(kind, _)| kind == "magic-resolved")
            .count(),
        1
    );
    assert_eq!(record.state_hash().unwrap(), ignore.state_hash().unwrap());
    assert_eq!(record.state_hash().unwrap(), owned.state_hash().unwrap());
    assert_eq!(
        record.legal_actions().unwrap(),
        ignore.legal_actions().unwrap()
    );
    assert_eq!(
        record.legal_actions().unwrap(),
        owned.legal_actions().unwrap()
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "proves nested terminal rollback after Disable removes a stolen power source"
)]
fn disable_control_power_loss_propagates_nested_unsupported() {
    let (mut game, ids) = marked_lifecycle_fixture(true, false);
    let source_id = ids[0].clone();
    let provider_id = game
        .position
        .units
        .iter()
        .find(|unit| !ids.contains(&unit.card.instance_id))
        .expect("separate control provider")
        .card
        .instance_id
        .clone();
    for id in ids.iter().skip(1) {
        game.position
            .units
            .iter_mut()
            .find(|unit| unit.card.instance_id == *id)
            .unwrap()
            .damage = 0;
    }
    let provider_definition = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == provider_id)
        .unwrap()
        .card
        .card_id;
    let CardFacts::Minion(provider_facts) = &mut Arc::get_mut(&mut game.rules)
        .expect("unshared rules")
        .cards[usize::from(provider_definition.0)]
    .facts
    else {
        panic!("provider is a Minion")
    };
    provider_facts.other_nearby_allies_power_bonus = true;
    game.position
        .units
        .iter_mut()
        .find(|unit| unit.card.instance_id == provider_id)
        .unwrap()
        .stealthed = true;
    game.apply_minion_control_change(
        Some(&UnitTarget::Minion {
            instance_id: provider_id.clone(),
            seat: Seat::South,
        }),
        Seat::North,
        &ids[1],
        Some(TemporaryControlExpiry::UntilStealthLost),
        false,
        &mut OutcomeLog::Ignore,
    )
    .expect("source-bound provider control");
    game.position
        .units
        .iter_mut()
        .find(|unit| unit.card.instance_id == source_id)
        .unwrap()
        .damage = 1;
    let source_definition = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == source_id)
        .unwrap()
        .card
        .card_id;
    let CardFacts::Minion(source_facts) = &mut Arc::get_mut(&mut game.rules)
        .expect("unshared rules")
        .cards[usize::from(source_definition.0)]
    .facts
    else {
        panic!("Deathrite is a Minion")
    };
    source_facts.attack = 1;
    source_facts.defense = 1;
    source_facts.deathrite_damage_each_unit_here = Some(1);
    source_facts.deathrite_heal = Some(1);
    game.recompile_deathrites();
    assert_eq!(
        game.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == source_id)
            .unwrap()
            .damage,
        1,
        "wounded Deathrite before issued Disable"
    );

    let disable_definition = game
        .rules
        .cards
        .binary_search_by(|definition| definition.id.as_str().cmp("north-spell-50"))
        .unwrap();
    Arc::get_mut(&mut game.rules).expect("unshared rules").cards[disable_definition].facts =
        CardFacts::Magic(MagicFacts {
            rarity: None,
            ordinary: false,
            also_cast_by: Vec::new(),
            cast_from_cemetery_then_banished: false,
            elements: None,
            discard_card_as_additional_cost: false,
            effect: MagicEffect::DisableTargetMinionWithinTwoStepsUntilDamaged,
            mana_cost: 0,
            pay_life_as_additional_cost: None,
            thresholds: Thresholds::default(),
        });
    let artifact_card = {
        let player = &mut game.position.players[seat_index(Seat::South)];
        player
            .spellbook
            .iter()
            .position(|card| game.rules.cards[usize::from(card.card_id.0)].id == "south-spell-50")
            .map(|index| player.spellbook.remove(index))
            .expect("South passive Artifact")
    };
    let mut artifact = artifact_card;
    artifact.enter_realm().expect("Artifact enters realm");
    let artifact_id = artifact.instance_id.clone();
    let provider_cell = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == provider_id)
        .unwrap()
        .location;
    let source = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == source_id)
        .unwrap();
    let provider = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == provider_id)
        .unwrap();
    assert_eq!(source.location, provider.location);
    assert_eq!(source.region, provider.region);
    assert_eq!(source.controller, Seat::North);
    assert_eq!(source.damage, 1);
    assert!(source.temporary_modifiers.is_empty());
    assert!(!game.minion_atop_tower(source));
    assert!(!game.position.artifacts.iter().any(|artifact| matches!(
        &artifact.placement,
        ArtifactPlacement::Carried { bearer: UnitTarget::Minion { instance_id, .. }, .. }
            if instance_id == &source_id
    )));
    assert_eq!(game.minion_current_stats(source).unwrap(), (2, 2, false));
    let CardFacts::Minion(source_facts) =
        &game.rules.cards[usize::from(source.card.card_id.0)].facts
    else {
        panic!("Deathrite is a Minion")
    };
    assert_eq!(source_facts.defense, 1);
    assert_eq!(source_facts.deathrite_damage_each_unit_here, Some(1));
    assert!(game.static_power_death_ids().unwrap().is_empty());
    game.position.artifacts.push(ArtifactPosition {
        card: artifact,
        placement: ArtifactPlacement::Carried {
            bearer: UnitTarget::Minion {
                instance_id: provider_id.clone(),
                seat: Seat::North,
            },
            cell: Some(provider_cell),
        },
    });
    let previous_turn = game.position.turn_number;
    game.position.turn_number += 1;
    for seat in [Seat::North, Seat::South] {
        let avatar = &mut game.position.players[seat_index(seat)].avatar;
        avatar.location = provider_cell;
        avatar.life = 0;
        avatar.death_door_turn = Some(previous_turn);
    }
    let disable = game
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| {
            matches!(&action.descriptor, ActionDescriptor::CastMagic {
                card_id, target: Some(UnitTarget::Minion { instance_id, .. }), ..
            } if card_id == "north-spell-50" && instance_id == &provider_id)
        })
        .expect("issued Disable against the stolen power source");
    let before = game.position.clone();
    let before_hash = game.state_hash().unwrap();
    let before_actions = game.legal_actions().unwrap();
    let mut diagnostic = game.clone();
    let mut events = Vec::new();
    let result = diagnostic.apply_action_with_log(
        &disable,
        &mut OutcomeLog::Record(&mut events),
        None,
        None,
    );
    assert!(
        matches!(result,
            Err(GameError::UnsupportedMechanic(ref reason))
                if reason == "mixed Deathrite clause at terminal damage"),
        "nested Disable outcome: {result:?}; events={events:?}"
    );
    let source_after_reversion = diagnostic
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == source_id)
        .expect("nested error retains diagnostic intermediate state");
    assert_eq!(source_after_reversion.damage, 1);
    assert_eq!(
        diagnostic
            .minion_current_stats(source_after_reversion)
            .unwrap(),
        (1, 1, false)
    );
    let control_at = events
        .iter()
        .position(|(kind, _)| kind == "minion-control-changed")
        .unwrap();
    let damage_at = events
        .iter()
        .position(|(kind, _)| kind == "deathrite-damage-allocated")
        .unwrap();
    assert!(control_at < damage_at);
    assert!(events.iter().any(|(kind, payload)| {
        kind == "stealth-lost" && payload["instanceId"] == json!(provider_id)
    }));
    assert!(matches!(
        &diagnostic.position.artifacts[0].placement,
        ArtifactPlacement::Carried {
            bearer: UnitTarget::Minion { instance_id, seat: Seat::South }, ..
        } if *instance_id == provider_id
    ));
    for execution in 0..3 {
        let mut branch = game.clone();
        let action = branch
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|candidate| candidate.descriptor == disable.descriptor)
            .unwrap();
        let error = match execution {
            0 => branch.apply_action_recorded(&action).unwrap_err(),
            1 => branch.apply_action(&action).unwrap_err(),
            _ => branch.clone().apply_action_owned(&action).unwrap_err(),
        };
        assert!(matches!(error, GameError::UnsupportedMechanic(reason)
                if reason == "mixed Deathrite clause at terminal damage"));
        assert_eq!(branch.position, before);
        assert_eq!(branch.state_hash().unwrap(), before_hash);
        assert_eq!(branch.legal_actions().unwrap(), before_actions);
    }

    let mut nonterminal = game.clone();
    for player in &mut nonterminal.position.players {
        player.avatar.life = 20;
        player.avatar.death_door_turn = None;
    }
    let action = nonterminal
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|candidate| candidate.descriptor == disable.descriptor)
        .unwrap();
    let mut nonterminal_recorded = nonterminal.clone();
    let mut nonterminal_ignored = nonterminal.clone();
    let nonterminal_owned = nonterminal.clone();
    let recorded_action = nonterminal_recorded
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|candidate| candidate.descriptor == action.descriptor)
        .unwrap();
    let ignored_action = nonterminal_ignored
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|candidate| candidate.descriptor == action.descriptor)
        .unwrap();
    let owned_action = nonterminal_owned
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|candidate| candidate.descriptor == action.descriptor)
        .unwrap();
    let (recorded_events, _) = nonterminal_recorded
        .apply_action_recorded(&recorded_action)
        .expect("nonterminal recorded Disable power-loss route succeeds");
    nonterminal_ignored
        .apply_action(&ignored_action)
        .expect("nonterminal ignored Disable power-loss route succeeds");
    let nonterminal_owned = nonterminal_owned
        .apply_action_owned(&owned_action)
        .expect("nonterminal owned Disable power-loss route succeeds");
    assert_eq!(nonterminal_recorded.position, nonterminal_ignored.position);
    assert_eq!(nonterminal_recorded.position, nonterminal_owned.position);
    assert_eq!(
        nonterminal_recorded.state_hash().unwrap(),
        nonterminal_ignored.state_hash().unwrap()
    );
    assert_eq!(
        nonterminal_recorded.state_hash().unwrap(),
        nonterminal_owned.state_hash().unwrap()
    );
    assert_eq!(
        nonterminal_recorded.legal_actions().unwrap(),
        nonterminal_ignored.legal_actions().unwrap()
    );
    assert_eq!(
        nonterminal_recorded.legal_actions().unwrap(),
        nonterminal_owned.legal_actions().unwrap()
    );
    assert!(recorded_events.iter().any(|(kind, payload)| {
        kind == "deathrite-damage-allocated" && payload["sourceInstanceId"] == json!(source_id)
    }));
    assert!(recorded_events.iter().any(|(kind, payload)| {
        kind == "avatar-healed" && payload["sourceInstanceId"] == json!(source_id)
    }));
    assert!(
        nonterminal_recorded.position.players[seat_index(Seat::North)]
            .cemetery
            .iter()
            .any(|card| card.instance_id == source_id)
    );
    assert!(
        !nonterminal_recorded
            .position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == source_id)
    );
    assert_eq!(
        nonterminal_recorded.position.players[seat_index(Seat::North)]
            .avatar
            .life,
        20
    );
    assert_eq!(
        nonterminal_recorded.position.players[seat_index(Seat::South)]
            .avatar
            .life,
        19
    );
    assert_eq!(
        nonterminal_recorded
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == provider_id)
            .unwrap()
            .damage,
        1,
        "Deathrite Damage1 reaches the returned provider"
    );
    let provider = nonterminal_recorded
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == provider_id)
        .unwrap();
    assert_eq!(provider.controller, Seat::South);
    assert!(!provider.stealthed);
    assert_eq!(
        nonterminal_recorded.position.artifacts[0].card.instance_id,
        artifact_id
    );
    assert!(matches!(
        &nonterminal_recorded.position.artifacts[0].placement,
        ArtifactPlacement::Carried {
            bearer: UnitTarget::Minion { instance_id, seat: Seat::South }, ..
        } if *instance_id == provider_id
    ));
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "proves issued Hound movement propagates nearby stealth-loss control deaths"
)]
fn nearby_stealth_loss_control_power_loss_propagates_nested_unsupported() {
    let (mut game, ids) = marked_lifecycle_fixture(true, false);
    let source_id = ids[0].clone();
    let control_source_id = ids[1].clone();
    let provider_index = game
        .position
        .units
        .iter()
        .position(|unit| !ids.contains(&unit.card.instance_id))
        .expect("provider minion");
    let provider_id = game.position.units[provider_index].card.instance_id.clone();
    let provider_definition = game.position.units[provider_index].card.card_id;
    let CardFacts::Minion(provider_facts) = &mut Arc::get_mut(&mut game.rules)
        .expect("unshared rules")
        .cards[usize::from(provider_definition.0)]
    .facts
    else {
        panic!("provider is a Minion")
    };
    provider_facts.other_nearby_allies_power_bonus = true;
    let source_definition = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == source_id)
        .unwrap()
        .card
        .card_id;
    let CardFacts::Minion(source_facts) = &mut Arc::get_mut(&mut game.rules)
        .expect("unshared rules")
        .cards[usize::from(source_definition.0)]
    .facts
    else {
        panic!("Deathrite is a Minion")
    };
    source_facts.attack = 1;
    source_facts.defense = 1;
    source_facts.deathrite_damage_each_unit_here = Some(1);
    source_facts.deathrite_heal = Some(1);
    game.recompile_deathrites();
    game.position
        .units
        .iter_mut()
        .find(|unit| unit.card.instance_id == source_id)
        .unwrap()
        .damage = 0;

    let target_cell = Cell::parse("C2").unwrap();
    let hound_cell = Cell::parse("A2").unwrap();
    let hound_destination = Cell::parse("B2").unwrap();
    {
        let provider = &mut game.position.units[provider_index];
        provider.location = target_cell;
        provider.stealthed = true;
    }
    game.position
        .units
        .iter_mut()
        .find(|unit| unit.card.instance_id == source_id)
        .unwrap()
        .location = target_cell;
    game.position
        .units
        .iter_mut()
        .find(|unit| unit.card.instance_id == control_source_id)
        .unwrap()
        .damage = 0;
    game.apply_minion_control_change(
        Some(&UnitTarget::Minion {
            instance_id: provider_id.clone(),
            seat: Seat::South,
        }),
        Seat::North,
        &control_source_id,
        Some(TemporaryControlExpiry::UntilStealthLost),
        false,
        &mut OutcomeLog::Ignore,
    )
    .expect("provider is stolen before the Hound approaches");
    game.position
        .units
        .iter_mut()
        .find(|unit| unit.card.instance_id == source_id)
        .unwrap()
        .damage = 1;

    let hound_card = {
        let south = &mut game.position.players[seat_index(Seat::South)];
        let index = south
            .spellbook
            .iter()
            .position(|card| game.rules.cards[usize::from(card.card_id.0)].id == "south-spell-4")
            .expect("South Hound card");
        south.spellbook.remove(index)
    };
    let hound_definition = hound_card.card_id;
    let CardFacts::Minion(hound_facts) = &mut Arc::get_mut(&mut game.rules)
        .expect("unshared rules")
        .cards[usize::from(hound_definition.0)]
    .facts
    else {
        panic!("Hound is a Minion")
    };
    hound_facts.attack = 1;
    hound_facts.defense = 10;
    hound_facts.nearby_enemies_permanently_lose_stealth = true;
    let mut hound = SummonPlacement {
        card: hound_card,
        controller: Seat::South,
        lance_count: 0,
        location: hound_cell,
        occupied_cells: None,
        region: Region::Surface,
        stealthed: false,
        warded: false,
    }
    .into_unit();
    hound.card.enter_realm().unwrap();
    hound.summoning_sickness = false;
    let hound_id = hound.card.instance_id.clone();
    game.position.units.push(hound);

    let attack_target_card = {
        let north = &mut game.position.players[seat_index(Seat::North)];
        let index = north
            .spellbook
            .iter()
            .position(|card| game.rules.cards[usize::from(card.card_id.0)].id == "north-spell-3")
            .expect("North ordinary attack target");
        north.spellbook.remove(index)
    };
    let mut attack_target = SummonPlacement {
        card: attack_target_card,
        controller: Seat::North,
        lance_count: 0,
        location: Cell::parse("B3").unwrap(),
        occupied_cells: None,
        region: Region::Surface,
        stealthed: false,
        warded: false,
    }
    .into_unit();
    attack_target.card.enter_realm().unwrap();
    attack_target.summoning_sickness = false;
    game.position.units.push(attack_target);

    let artifact_card = {
        let south = &mut game.position.players[seat_index(Seat::South)];
        let index = south
            .spellbook
            .iter()
            .position(|card| game.rules.cards[usize::from(card.card_id.0)].id == "south-spell-50")
            .expect("South passive Artifact");
        south.spellbook.remove(index)
    };
    let mut artifact = artifact_card;
    artifact.enter_realm().unwrap();
    let artifact_id = artifact.instance_id.clone();
    game.position.artifacts.push(ArtifactPosition {
        card: artifact,
        placement: ArtifactPlacement::Carried {
            bearer: UnitTarget::Minion {
                instance_id: provider_id.clone(),
                seat: Seat::North,
            },
            cell: Some(target_cell),
        },
    });

    for cell in ["A2", "B2", "C2", "B3"].map(|value| Cell::parse(value).unwrap()) {
        let card = game.position.players[seat_index(Seat::North)]
            .atlas
            .pop()
            .expect("site for issued movement path");
        let mut card = card;
        card.enter_realm().unwrap();
        game.position.sites[cell.index()] = Some(SitePosition {
            card,
            controller: Seat::North,
            last_flight_turn: None,
            warded: false,
        });
    }

    game.position.phase = Phase::Main;
    game.position.active_seat = Seat::South;
    game.position.decision_seat = Seat::South;
    game.position.turn_controller = Some(Seat::South);
    let previous_turn = game.position.turn_number;
    game.position.turn_number += 1;
    for player in &mut game.position.players {
        player.avatar.location = target_cell;
        player.avatar.life = 0;
        player.avatar.death_door_turn = Some(previous_turn);
    }
    let source = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == source_id)
        .unwrap();
    let provider = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == provider_id)
        .unwrap();
    assert_eq!(source.controller, Seat::North);
    assert_eq!(source.location, target_cell);
    assert_eq!(source.damage, 1);
    assert_eq!(provider.location, target_cell);
    assert_eq!(game.minion_current_stats(source).unwrap(), (2, 2, false));
    assert!(game.static_power_death_ids().unwrap().is_empty());
    assert_eq!(
        game.position.artifacts[0].card.instance_id, artifact_id,
        "the provider carries the ordinary Artifact before stealth loss"
    );
    assert!(matches!(
        &game.position.artifacts[0].placement,
        ArtifactPlacement::Carried {
            bearer: UnitTarget::Minion { instance_id, seat: Seat::North }, ..
        } if *instance_id == provider_id
    ));
    let move_action = game
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|action| {
                matches!(
                    &action.descriptor,
                    ActionDescriptor::MoveAndAttack { unit_instance_id, from, path, to }
                        if unit_instance_id == &hound_id
                            && from.cell == hound_cell
                            && to.cell == hound_destination
                            && path.iter().any(|location| location.cell == hound_destination)
                )
            })
            .unwrap_or_else(|| panic!("issued Hound MoveAndAttack into provider Nearby range; hound actions: {:?}", game.legal_actions().unwrap().into_iter().filter(|action| matches!(&action.descriptor, ActionDescriptor::MoveAndAttack { unit_instance_id, .. } if unit_instance_id == &hound_id)).map(|action| action.descriptor).collect::<Vec<_>>()));
    let mut diagnostic = game.clone();
    let mut events = Vec::new();
    let result = diagnostic.apply_action_with_log(
        &move_action,
        &mut OutcomeLog::Record(&mut events),
        None,
        None,
    );
    assert!(
        matches!(result, Err(GameError::UnsupportedMechanic(ref reason))
                if reason == "mixed Deathrite clause at terminal damage"),
        "Hound approach nested outcome: {result:?}; events={events:?}"
    );
    assert!(events.iter().any(|(kind, payload)| {
        kind == "stealth-lost" && payload["instanceId"] == json!(provider_id)
    }));
    assert!(events.iter().any(|(kind, payload)| {
        kind == "minion-control-changed"
            && payload["instanceId"] == json!(provider_id)
            && payload["fromSeat"] == json!(Seat::North)
            && payload["seat"] == json!(Seat::South)
    }));
    let reverted_source = diagnostic
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == source_id)
        .unwrap();
    assert_eq!(
        diagnostic.minion_current_stats(reverted_source).unwrap(),
        (1, 1, false)
    );
    assert!(matches!(
        &diagnostic.position.artifacts[0].placement,
        ArtifactPlacement::Carried {
            bearer: UnitTarget::Minion { instance_id, seat: Seat::South }, ..
        } if *instance_id == provider_id
    ));

    let parent_position = game.position.clone();
    let parent_hash = game.state_hash().unwrap();
    let parent_actions = game.legal_actions().unwrap();
    let mut terminal_record = game.clone();
    let mut terminal_ignore = game.clone();
    let terminal_owned = game.clone();
    let record_action = terminal_record
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == move_action.descriptor)
        .unwrap();
    let ignore_action = terminal_ignore
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == move_action.descriptor)
        .unwrap();
    let owned_action = terminal_owned
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == move_action.descriptor)
        .unwrap();
    assert!(
        matches!(terminal_record.apply_action_recorded(&record_action),
            Err(GameError::UnsupportedMechanic(ref reason))
                if reason == "mixed Deathrite clause at terminal damage")
    );
    assert!(matches!(terminal_ignore.apply_action(&ignore_action),
            Err(GameError::UnsupportedMechanic(reason))
                if reason == "mixed Deathrite clause at terminal damage"));
    assert!(
        matches!(terminal_owned.clone().apply_action_owned(&owned_action),
            Err(GameError::UnsupportedMechanic(reason))
                if reason == "mixed Deathrite clause at terminal damage")
    );
    for failed in [&terminal_record, &terminal_ignore, &terminal_owned] {
        assert_eq!(failed.position, parent_position);
        assert_eq!(failed.state_hash().unwrap(), parent_hash);
        assert_eq!(failed.legal_actions().unwrap(), parent_actions);
    }
    assert_eq!(game.position, parent_position);
    assert_eq!(game.state_hash().unwrap(), parent_hash);
    assert_eq!(game.legal_actions().unwrap(), parent_actions);

    let mut nonterminal = game.clone();
    for player in &mut nonterminal.position.players {
        player.avatar.life = 20;
        player.avatar.death_door_turn = None;
    }
    let mut record = nonterminal.clone();
    let mut ignore = nonterminal.clone();
    let owned = nonterminal.clone();
    let record_action = record
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == move_action.descriptor)
        .unwrap();
    let ignore_action = ignore
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == move_action.descriptor)
        .unwrap();
    let owned_action = owned
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == move_action.descriptor)
        .unwrap();
    let (recorded_events, _) = record
        .apply_action_recorded(&record_action)
        .expect("recorded nearby-loss route");
    ignore
        .apply_action(&ignore_action)
        .expect("ignored nearby-loss route");
    let owned = owned
        .apply_action_owned(&owned_action)
        .expect("owned nearby-loss route");
    assert_eq!(record.position, ignore.position);
    assert_eq!(record.position, owned.position);
    assert_eq!(record.state_hash().unwrap(), ignore.state_hash().unwrap());
    assert_eq!(record.state_hash().unwrap(), owned.state_hash().unwrap());
    assert_eq!(
        record.legal_actions().unwrap(),
        ignore.legal_actions().unwrap()
    );
    assert_eq!(
        record.legal_actions().unwrap(),
        owned.legal_actions().unwrap()
    );
    assert!(recorded_events.iter().any(|(kind, payload)| {
        kind == "deathrite-damage-allocated" && payload["sourceInstanceId"] == json!(source_id)
    }));
    assert!(recorded_events.iter().any(|(kind, payload)| {
        kind == "avatar-healed" && payload["sourceInstanceId"] == json!(source_id)
    }));
    assert!(
        record.position.players[seat_index(Seat::North)]
            .cemetery
            .iter()
            .any(|card| card.instance_id == source_id)
    );
    assert_eq!(
        record.position.players[seat_index(Seat::North)].avatar.life,
        20
    );
    assert_eq!(
        record.position.players[seat_index(Seat::South)].avatar.life,
        19
    );
    let provider = record
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == provider_id)
        .unwrap();
    assert_eq!(provider.controller, Seat::South);
    assert!(!provider.stealthed);
    assert_eq!(record.position.artifacts[0].card.instance_id, artifact_id);
    assert!(matches!(
        &record.position.artifacts[0].placement,
        ArtifactPlacement::Carried {
            bearer: UnitTarget::Minion { instance_id, seat: Seat::South }, ..
        } if *instance_id == provider_id
    ));
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "proves Crater completion waits for site-loss control and power deaths"
)]
fn crater_site_power_loss_reversion_precedes_combined_deathrite_capture() {
    fn complete_order_ignore(pause: &Game, first_source: &IdentityHash) -> Game {
        let mut branch = pause.clone();
        let mut first = true;
        while branch.position.phase == Phase::TriggerOrder {
            let action = branch
                .legal_actions()
                .unwrap()
                .into_iter()
                .find(|action| {
                    matches!(
                        &action.descriptor,
                        ActionDescriptor::OrderTriggers { source_instance_id, .. }
                            if !first || source_instance_id == first_source
                    )
                })
                .expect("issued ordered source action");
            branch
                .apply_action(&action)
                .expect("Ignore path completes held Crater");
            first = false;
        }
        branch
    }

    fn complete_order_owned(pause: &Game, first_source: &IdentityHash) -> Game {
        let mut branch = pause.clone();
        let mut first = true;
        while branch.position.phase == Phase::TriggerOrder {
            let action = branch
                .legal_actions()
                .unwrap()
                .into_iter()
                .find(|action| {
                    matches!(
                        &action.descriptor,
                        ActionDescriptor::OrderTriggers { source_instance_id, .. }
                            if !first || source_instance_id == first_source
                    )
                })
                .expect("issued owned ordered source action");
            branch = branch
                .apply_action_owned(&action)
                .expect("owned path completes held Crater");
            first = false;
        }
        branch
    }

    let assert_draw_source_seats = |events: &[(String, Value)],
                                    sources: &[IdentityHash],
                                    first_source: &IdentityHash,
                                    seat: Seat| {
        let first = first_source.to_string();
        let second = sources
            .iter()
            .find(|source| **source != *first_source)
            .expect("the other retained DrawSite source")
            .to_string();
        let seat = match seat {
            Seat::North => "north",
            Seat::South => "south",
        };
        let actual: Vec<_> = events
            .iter()
            .filter(|(kind, _)| kind == "site-drawn")
            .map(|(_, payload)| {
                (
                    payload["sourceInstanceId"].as_str().unwrap().to_owned(),
                    payload["seat"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(
            actual,
            [(first, seat.to_owned()), (second, seat.to_owned())]
        );
    };

    let (mut game, sources) = marked_lifecycle_fixture(true, false);
    let provider_id = game
        .position
        .units
        .iter()
        .find(|unit| !sources.contains(&unit.card.instance_id))
        .expect("provider Minion")
        .card
        .instance_id
        .clone();
    let provider_definition = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == provider_id)
        .unwrap()
        .card
        .card_id;
    let CardFacts::Minion(provider_facts) = &mut Arc::get_mut(&mut game.rules)
        .expect("unshared rules")
        .cards[usize::from(provider_definition.0)]
    .facts
    else {
        panic!("provider is a Minion")
    };
    provider_facts.attack = 1;
    provider_facts.waterbound = true;
    provider_facts.other_nearby_allies_power_bonus = true;
    provider_facts.damage_prevention = Some(DamagePrevention::TakesLessDamage(1));

    for (index, source_id) in sources.iter().enumerate() {
        let definition = game
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *source_id)
            .unwrap()
            .card
            .card_id;
        let CardFacts::Minion(facts) = &mut Arc::get_mut(&mut game.rules)
            .expect("unshared rules")
            .cards[usize::from(definition.0)]
        .facts
        else {
            panic!("DrawSite source is a Minion")
        };
        facts.attack = 1;
        facts.defense = 1;
        facts.deathrite_damage_each_unit_here = None;
        facts.deathrite_draw_site = true;
        facts.deathrite_heal = None;
        facts.damage_prevention = Some(DamagePrevention::TakesLessDamage(1));
        game.recompile_deathrites();
        let source = game
            .position
            .units
            .iter_mut()
            .find(|unit| unit.card.instance_id == *source_id)
            .unwrap();
        source.damage = 0;
        source.location = if index == 0 {
            Cell::parse("C3").unwrap()
        } else {
            Cell::parse("D4").unwrap()
        };
    }

    let provider_cell = Cell::parse("C4").unwrap();
    let provider = game
        .position
        .units
        .iter_mut()
        .find(|unit| unit.card.instance_id == provider_id)
        .unwrap();
    provider.location = provider_cell;
    provider.stealthed = true;
    let source_control_id = sources[0].clone();
    game.apply_minion_control_change(
        Some(&UnitTarget::Minion {
            instance_id: provider_id.clone(),
            seat: Seat::South,
        }),
        Seat::North,
        &source_control_id,
        Some(TemporaryControlExpiry::UntilStealthLost),
        false,
        &mut OutcomeLog::Ignore,
    )
    .expect("stolen Waterbound provider control");
    for source_id in &sources {
        game.position
            .units
            .iter_mut()
            .find(|unit| unit.card.instance_id == *source_id)
            .unwrap()
            .damage = 1;
    }

    let site_card = game.position.players[seat_index(Seat::North)]
        .atlas
        .pop()
        .expect("Water site for Crater");
    let site_id = site_card.instance_id.clone();
    let site_definition = site_card.card_id;
    let CardFacts::Site(site_facts) = &mut Arc::get_mut(&mut game.rules)
        .expect("unshared rules")
        .cards[usize::from(site_definition.0)]
    .facts
    else {
        panic!("Crater target is a Site")
    };
    site_facts.elements = ElementSet::empty().with(Element::Water);
    let mut site_card = site_card;
    site_card.enter_realm().unwrap();
    game.position.sites[provider_cell.index()] = Some(SitePosition {
        card: site_card,
        controller: Seat::North,
        last_flight_turn: None,
        warded: false,
    });
    let draw_cell = Cell::parse("D4").unwrap();
    let draw_site = game.position.players[seat_index(Seat::North)]
        .atlas
        .pop()
        .expect("site under second recipient");
    let mut draw_site = draw_site;
    draw_site.enter_realm().unwrap();
    game.position.sites[draw_cell.index()] = Some(SitePosition {
        card: draw_site,
        controller: Seat::North,
        last_flight_turn: None,
        warded: false,
    });

    let artifact_card = {
        let south = &mut game.position.players[seat_index(Seat::South)];
        let index = south
            .spellbook
            .iter()
            .position(|card| game.rules.cards[usize::from(card.card_id.0)].id == "south-spell-50")
            .unwrap();
        south.spellbook.remove(index)
    };
    let mut artifact = artifact_card;
    artifact.enter_realm().unwrap();
    let artifact_id = artifact.instance_id.clone();
    game.position.artifacts.push(ArtifactPosition {
        card: artifact,
        placement: ArtifactPlacement::Carried {
            bearer: UnitTarget::Minion {
                instance_id: provider_id.clone(),
                seat: Seat::North,
            },
            cell: Some(provider_cell),
        },
    });

    let crater_definition = game
        .rules
        .cards
        .binary_search_by(|definition| definition.id.as_str().cmp("north-spell-50"))
        .unwrap();
    Arc::get_mut(&mut game.rules).expect("unshared rules").cards[crater_definition].facts =
        CardFacts::Magic(MagicFacts {
            rarity: None,
            ordinary: false,
            also_cast_by: Vec::new(),
            cast_from_cemetery_then_banished: false,
            elements: None,
            discard_card_as_additional_cost: false,
            effect: MagicEffect::DestroyTargetSiteWithDamageGrid([1; 5]),
            mana_cost: 0,
            pay_life_as_additional_cost: None,
            thresholds: Thresholds::default(),
        });
    game.position.players[seat_index(Seat::North)].domain_established = true;
    game.position.players[seat_index(Seat::North)].mana = 20;
    game.position.players[seat_index(Seat::South)].domain_established = true;
    game.position.players[seat_index(Seat::South)].mana = 20;
    game.position.players[seat_index(Seat::North)]
        .avatar
        .location = Cell::parse("C3").unwrap();
    game.position.phase = Phase::Main;
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.turn_controller = Some(Seat::North);

    let mut source_order = sources.to_vec();
    source_order.sort_unstable();
    let provider = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == provider_id)
        .unwrap();
    assert_eq!(provider.controller, Seat::North);
    assert_eq!(
        game.minion_current_stats(
            game.position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == sources[0])
                .unwrap()
        )
        .unwrap(),
        (2, 2, false)
    );
    assert_eq!(
        game.minion_current_stats(
            game.position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == sources[1])
                .unwrap()
        )
        .unwrap(),
        (2, 2, false)
    );
    assert!(game.static_power_death_ids().unwrap().is_empty());

    let cast = game
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|action| matches!(
                &action.descriptor,
                ActionDescriptor::CastMagic { card_id, target_site_instance_id: Some(target), discard_site_instance_id: Some(_), .. }
                    if card_id == "north-spell-50" && target == &site_id
            ))
            .expect("actual issued Crater with grid 1 and Atlas discard");
    let mut paused = game.clone();
    let mut events = Vec::new();
    paused
        .apply_action_with_log(&cast, &mut OutcomeLog::Record(&mut events), None, None)
        .expect("Crater site loss and ordered Deathrites pause");
    assert_eq!(paused.position.phase, Phase::TriggerOrder);
    let rubble_id = paused.position.rubble[provider_cell.index()]
        .as_ref()
        .expect("Crater creates rubble")
        .clone();
    assert_ne!(rubble_id, site_id, "Rubble owns its own identity");
    assert!(paused.position.sites[provider_cell.index()].is_none());
    assert!(
        paused.position.players[seat_index(Seat::North)]
            .cemetery
            .iter()
            .any(|card| card.instance_id == site_id)
    );
    assert!(sources.iter().all(|id| {
        paused
            .position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == *id && unit.death_marked)
    }));
    assert!(sources.iter().all(|id| {
        !paused.position.players[seat_index(Seat::North)]
            .cemetery
            .iter()
            .any(|card| card.instance_id == *id)
    }));
    assert!(
        paused.position.players[seat_index(Seat::South)]
            .cemetery
            .iter()
            .all(|card| card.instance_id != site_id)
    );
    let provider = paused
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == provider_id)
        .unwrap();
    assert_eq!(provider.controller, Seat::South);
    assert!(!provider.stealthed);
    assert_eq!(paused.position.artifacts[0].card.instance_id, artifact_id);
    assert!(matches!(
        &paused.position.artifacts[0].placement,
        ArtifactPlacement::Carried {
            bearer: UnitTarget::Minion { instance_id, seat: Seat::South }, ..
        } if *instance_id == provider_id
    ));
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "magic-damage-allocated")
            .count(),
        4
    );
    let site_destroyed_at = events
        .iter()
        .position(|(kind, payload)| {
            kind == "site-destroyed" && payload["instanceId"] == json!(site_id)
        })
        .unwrap();
    let damage_allocation_positions: Vec<_> = events
        .iter()
        .enumerate()
        .filter_map(|(index, (kind, _))| (kind == "magic-damage-allocated").then_some(index))
        .collect();
    let rubble_created_at = events
        .iter()
        .position(|(kind, payload)| {
            kind == "rubble-created" && payload["instanceId"] == json!(rubble_id)
        })
        .unwrap();
    let stealth_lost_at = events
        .iter()
        .position(|(kind, payload)| {
            kind == "stealth-lost" && payload["instanceId"] == json!(provider_id)
        })
        .unwrap();
    let control_reverted_at = events
        .iter()
        .position(|(kind, payload)| {
            kind == "minion-control-changed"
                && payload["instanceId"] == json!(provider_id)
                && payload["fromSeat"] == json!(Seat::North)
                && payload["seat"] == json!(Seat::South)
        })
        .unwrap();
    assert!(site_destroyed_at < damage_allocation_positions[0]);
    assert!(
        damage_allocation_positions
            .iter()
            .all(|index| *index < rubble_created_at)
    );
    assert!(rubble_created_at < stealth_lost_at && stealth_lost_at < control_reverted_at);
    assert!(
        events
            .iter()
            .filter(|(kind, _)| kind == "damage-dealt")
            .count()
            >= 3
    );
    let pending = paused.position.pending_deathrites.as_ref().unwrap();
    let Some(ResolutionContinuation::MagicResolved {
        resolution,
        held_card: Some(held),
    }) = &pending.continuation
    else {
        panic!("actual Crater remains held once in MagicResolved continuation")
    };
    let ActionDescriptor::CastMagic {
        card_instance_id, ..
    } = &cast.descriptor
    else {
        unreachable!("Crater fixture selected a cast")
    };
    assert_eq!(resolution.instance_id, *card_instance_id);
    assert_eq!(held.instance_id, resolution.instance_id);
    let order_sources: Vec<_> = paused
        .legal_actions()
        .unwrap()
        .into_iter()
        .filter_map(|action| match action.descriptor {
            ActionDescriptor::OrderTriggers {
                source_instance_id, ..
            } => Some(source_instance_id),
            _ => None,
        })
        .collect();
    assert_eq!(order_sources.len(), 2);
    assert_eq!(order_sources, source_order);
    let original_parent_position = game.position.clone();
    let original_parent_hash = game.state_hash().unwrap();
    let original_parent_actions = game.legal_actions().unwrap();
    let mut ignored = game.clone();
    let ignored_cast = ignored
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == cast.descriptor)
        .unwrap();
    ignored
        .apply_action(&ignored_cast)
        .expect("Crater Ignore path reaches ordered pause");
    let owned_cast = game
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == cast.descriptor)
        .unwrap();
    let owned_pause = game
        .clone()
        .apply_action_owned(&owned_cast)
        .expect("Crater owned path reaches ordered pause");
    assert_eq!(ignored.position, paused.position);
    assert_eq!(owned_pause.position, paused.position);
    assert_eq!(ignored.state_hash().unwrap(), paused.state_hash().unwrap());
    assert_eq!(
        owned_pause.state_hash().unwrap(),
        paused.state_hash().unwrap()
    );
    assert_eq!(
        ignored.legal_actions().unwrap(),
        paused.legal_actions().unwrap()
    );
    assert_eq!(
        owned_pause.legal_actions().unwrap(),
        paused.legal_actions().unwrap()
    );
    assert_eq!(game.position, original_parent_position);
    assert_eq!(game.state_hash().unwrap(), original_parent_hash);
    assert_eq!(game.legal_actions().unwrap(), original_parent_actions);
    for first_source in source_order {
        let mut branch = paused.clone();
        let first = branch.legal_actions().unwrap().into_iter().find(|action| matches!(
                &action.descriptor,
                ActionDescriptor::OrderTriggers { source_instance_id, .. } if source_instance_id == &first_source
            )).unwrap();
        let (ordered_events, _) = branch
            .apply_action_recorded(&first)
            .expect("chosen source order completes Crater chain");
        let drawn_sources: Vec<_> = ordered_events
            .iter()
            .filter(|(kind, _)| kind == "site-drawn")
            .map(|(_, payload)| payload["sourceInstanceId"].as_str().unwrap().to_owned())
            .collect();
        let expected_draw_order = [
            first_source.to_string(),
            sources
                .iter()
                .find(|source| **source != first_source)
                .unwrap()
                .to_string(),
        ];
        assert_eq!(drawn_sources, expected_draw_order);
        assert_draw_source_seats(&ordered_events, &sources, &first_source, Seat::North);
        assert!(branch.position.pending_deathrites.is_none());
        assert_eq!(branch.position.phase, Phase::Main);
        assert!(sources.iter().all(|id| {
            branch.position.players[seat_index(Seat::North)]
                .cemetery
                .iter()
                .any(|card| card.instance_id == *id)
        }));
        assert!(
            branch.position.players[seat_index(Seat::North)]
                .cemetery
                .iter()
                .any(|card| card.instance_id == resolution.instance_id)
        );
        assert_eq!(
            ordered_events
                .iter()
                .filter(|(kind, _)| kind == "magic-resolved")
                .count(),
            1
        );
        assert!(
            branch
                .position
                .units
                .iter()
                .all(|unit| !sources.contains(&unit.card.instance_id))
        );
        assert_eq!(
            branch.position.players[seat_index(Seat::South)].avatar.life,
            20
        );
        let retained_parent_position = paused.position.clone();
        let parent_hash = paused.state_hash().unwrap();
        let parent_actions = paused.legal_actions().unwrap();
        let ignored_complete = complete_order_ignore(&paused, &first_source);
        let owned_complete = complete_order_owned(&paused, &first_source);
        assert_eq!(ignored_complete.position, branch.position);
        assert_eq!(owned_complete.position, branch.position);
        assert_eq!(
            ignored_complete.state_hash().unwrap(),
            branch.state_hash().unwrap()
        );
        assert_eq!(
            owned_complete.state_hash().unwrap(),
            branch.state_hash().unwrap()
        );
        assert_eq!(
            ignored_complete.legal_actions().unwrap(),
            branch.legal_actions().unwrap()
        );
        assert_eq!(
            owned_complete.legal_actions().unwrap(),
            branch.legal_actions().unwrap()
        );
        assert_eq!(paused.position, retained_parent_position);
        assert_eq!(paused.state_hash().unwrap(), parent_hash);
        assert_eq!(paused.legal_actions().unwrap(), parent_actions);
    }

    let mut mirrored = game.clone();
    swap_game_seats_for_mirrored_rule_proof(&mut mirrored);
    assert_eq!(mirrored.position.active_seat, Seat::South);
    let mirrored_cast = mirrored
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|action| matches!(
                &action.descriptor,
                ActionDescriptor::CastMagic { card_id, target_site_instance_id: Some(target), discard_site_instance_id: Some(_), .. }
                    if card_id == "north-spell-50" && target == &site_id
            ))
            .expect("mirrored South issued Crater");
    let ActionDescriptor::CastMagic {
        card_instance_id: mirrored_crater_id,
        ..
    } = &mirrored_cast.descriptor
    else {
        unreachable!("mirrored Crater selection returns a cast")
    };
    let mut mirrored_pause = mirrored.clone();
    let mut mirrored_events = Vec::new();
    mirrored_pause
        .apply_action_with_log(
            &mirrored_cast,
            &mut OutcomeLog::Record(&mut mirrored_events),
            None,
            None,
        )
        .expect("mirrored Crater pauses after all transitions");
    assert_eq!(mirrored_pause.position.phase, Phase::TriggerOrder);
    let mirrored_provider = mirrored_pause
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == provider_id)
        .unwrap();
    assert_eq!(mirrored_provider.controller, Seat::North);
    assert!(!mirrored_provider.stealthed);
    assert!(matches!(
        &mirrored_pause.position.artifacts[0].placement,
        ArtifactPlacement::Carried {
            bearer: UnitTarget::Minion { instance_id, seat: Seat::North }, ..
        } if *instance_id == provider_id
    ));
    assert!(sources.iter().all(|id| {
        mirrored_pause
            .position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == *id && unit.death_marked)
    }));
    let mut mirrored_source_order: Vec<_> = mirrored_pause
        .legal_actions()
        .unwrap()
        .into_iter()
        .filter_map(|action| match action.descriptor {
            ActionDescriptor::OrderTriggers {
                source_instance_id, ..
            } => Some(source_instance_id),
            _ => None,
        })
        .collect();
    mirrored_source_order.sort_unstable();
    let mut expected_mirrored_source_order = sources.to_vec();
    expected_mirrored_source_order.sort_unstable();
    assert_eq!(mirrored_source_order, expected_mirrored_source_order);
    let mirrored_parent_position = mirrored.position.clone();
    let mirrored_parent_hash = mirrored.state_hash().unwrap();
    let mirrored_parent_actions = mirrored.legal_actions().unwrap();
    let mut mirrored_ignore = mirrored.clone();
    let mirrored_ignore_cast = mirrored_ignore
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == mirrored_cast.descriptor)
        .unwrap();
    mirrored_ignore
        .apply_action(&mirrored_ignore_cast)
        .expect("mirrored Crater Ignore path reaches ordered pause");
    let mirrored_owned_cast = mirrored
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == mirrored_cast.descriptor)
        .unwrap();
    let mirrored_owned_pause = mirrored
        .clone()
        .apply_action_owned(&mirrored_owned_cast)
        .expect("mirrored Crater owned path reaches ordered pause");
    assert_eq!(mirrored_ignore.position, mirrored_pause.position);
    assert_eq!(mirrored_owned_pause.position, mirrored_pause.position);
    assert_eq!(
        mirrored_ignore.state_hash().unwrap(),
        mirrored_pause.state_hash().unwrap()
    );
    assert_eq!(
        mirrored_owned_pause.state_hash().unwrap(),
        mirrored_pause.state_hash().unwrap()
    );
    assert_eq!(
        mirrored_ignore.legal_actions().unwrap(),
        mirrored_pause.legal_actions().unwrap()
    );
    assert_eq!(
        mirrored_owned_pause.legal_actions().unwrap(),
        mirrored_pause.legal_actions().unwrap()
    );
    assert_eq!(mirrored.position, mirrored_parent_position);
    assert_eq!(mirrored.state_hash().unwrap(), mirrored_parent_hash);
    assert_eq!(mirrored.legal_actions().unwrap(), mirrored_parent_actions);
    for first_source in mirrored_source_order {
        let mut branch = mirrored_pause.clone();
        let first = branch
                .legal_actions()
                .unwrap()
                .into_iter()
                .find(|action| matches!(
                    &action.descriptor,
                    ActionDescriptor::OrderTriggers { source_instance_id, .. } if source_instance_id == &first_source
                ))
                .unwrap();
        let (ordered_events, _) = branch
            .apply_action_recorded(&first)
            .expect("mirrored chosen source order completes Crater chain");
        let drawn_seats: Vec<_> = ordered_events
            .iter()
            .filter(|(kind, _)| kind == "site-drawn")
            .map(|(_, payload)| payload["seat"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(drawn_seats, ["south", "south"]);
        assert_draw_source_seats(&ordered_events, &sources, &first_source, Seat::South);
        assert!(sources.iter().all(|id| {
            branch.position.players[seat_index(Seat::South)]
                .cemetery
                .iter()
                .any(|card| card.instance_id == *id)
        }));
        assert!(
            branch.position.players[seat_index(Seat::South)]
                .cemetery
                .iter()
                .any(|card| card.instance_id == *mirrored_crater_id)
        );
        assert_eq!(branch.position.phase, Phase::Main);
        assert!(branch.position.pending_deathrites.is_none());
        let retained_parent_position = mirrored_pause.position.clone();
        let parent_hash = mirrored_pause.state_hash().unwrap();
        let parent_actions = mirrored_pause.legal_actions().unwrap();
        let ignored_complete = complete_order_ignore(&mirrored_pause, &first_source);
        let owned_complete = complete_order_owned(&mirrored_pause, &first_source);
        assert_eq!(ignored_complete.position, branch.position);
        assert_eq!(owned_complete.position, branch.position);
        assert_eq!(
            ignored_complete.state_hash().unwrap(),
            branch.state_hash().unwrap()
        );
        assert_eq!(
            owned_complete.state_hash().unwrap(),
            branch.state_hash().unwrap()
        );
        assert_eq!(
            ignored_complete.legal_actions().unwrap(),
            branch.legal_actions().unwrap()
        );
        assert_eq!(
            owned_complete.legal_actions().unwrap(),
            branch.legal_actions().unwrap()
        );
        assert_eq!(mirrored_pause.position, retained_parent_position);
        assert_eq!(mirrored_pause.state_hash().unwrap(), parent_hash);
        assert_eq!(mirrored_pause.legal_actions().unwrap(), parent_actions);
    }

    drop(ignored);
    drop(owned_pause);
    drop(paused);
    drop(mirrored_ignore);
    drop(mirrored_owned_pause);
    drop(mirrored_pause);
    drop(mirrored);
    let mut rubble_land_variant = game;
    let provider_definition = rubble_land_variant
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == provider_id)
        .unwrap()
        .card
        .card_id;
    let CardFacts::Minion(provider_facts) = &mut Arc::get_mut(&mut rubble_land_variant.rules)
        .expect("unshared Rubble-variant rules")
        .cards[usize::from(provider_definition.0)]
    .facts
    else {
        panic!("provider is a Minion")
    };
    provider_facts.waterbound = false;
    let ordinary_provider_cell = Cell::parse("C3").unwrap();
    let provider = rubble_land_variant
        .position
        .units
        .iter_mut()
        .find(|unit| unit.card.instance_id == provider_id)
        .unwrap();
    provider.location = ordinary_provider_cell;
    for artifact in &mut rubble_land_variant.position.artifacts {
        if let ArtifactPlacement::Carried { cell, .. } = &mut artifact.placement {
            *cell = Some(ordinary_provider_cell);
        }
    }
    let hound_card = {
        let south = &mut rubble_land_variant.position.players[seat_index(Seat::South)];
        let index = south
            .spellbook
            .iter()
            .position(|card| {
                rubble_land_variant.rules.cards[usize::from(card.card_id.0)].id == "south-spell-4"
            })
            .expect("Landbound nearby-Stealth-loss source");
        south.spellbook.remove(index)
    };
    let hound_definition = hound_card.card_id;
    let CardFacts::Minion(hound_facts) = &mut Arc::get_mut(&mut rubble_land_variant.rules)
        .expect("unshared Rubble-variant rules")
        .cards[usize::from(hound_definition.0)]
    .facts
    else {
        panic!("Landbound source is a Minion")
    };
    hound_facts.defense = 2;
    hound_facts.landbound = true;
    hound_facts.nearby_enemies_permanently_lose_stealth = true;
    let mut hound = SummonPlacement {
        card: hound_card,
        controller: Seat::South,
        lance_count: 0,
        location: provider_cell,
        occupied_cells: None,
        region: Region::Surface,
        stealthed: false,
        warded: false,
    }
    .into_unit();
    hound.card.enter_realm().unwrap();
    let hound_id = hound.card.instance_id.clone();
    rubble_land_variant.position.units.push(hound);
    assert!(
        rubble_land_variant.minion_is_disabled(
            rubble_land_variant
                .position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == hound_id)
                .unwrap()
        )
    );
    assert_eq!(
        rubble_land_variant
            .minion_current_stats(
                rubble_land_variant
                    .position
                    .units
                    .iter()
                    .find(|unit| unit.card.instance_id == sources[0])
                    .unwrap()
            )
            .unwrap(),
        (2, 2, false)
    );
    assert!(
        rubble_land_variant
            .static_power_death_ids()
            .unwrap()
            .is_empty()
    );
    let rubble_variant_cast = rubble_land_variant
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|action| matches!(
                &action.descriptor,
                ActionDescriptor::CastMagic { card_id, target_site_instance_id: Some(target), discard_site_instance_id: Some(_), .. }
                    if card_id == "north-spell-50" && target == &site_id
            ))
            .expect("Rubble-land variant issued Crater");
    let variant_parent_position = rubble_land_variant.position.clone();
    let mut rubble_variant_result = rubble_land_variant.clone();
    let mut rubble_variant_events = Vec::new();
    rubble_variant_result
        .apply_action_with_log(
            &rubble_variant_cast,
            &mut OutcomeLog::Record(&mut rubble_variant_events),
            None,
            None,
        )
        .expect("Rubble-land variant Crater executes");
    let variant_parent_hash = rubble_land_variant.state_hash().unwrap();
    let variant_parent_actions = rubble_land_variant.legal_actions().unwrap();
    let variant_result_hash = rubble_variant_result.state_hash().unwrap();
    let variant_result_actions = rubble_variant_result.legal_actions().unwrap();
    let mut rubble_variant_ignore = rubble_land_variant.clone();
    let ignored_cast = rubble_variant_ignore
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == rubble_variant_cast.descriptor)
        .unwrap();
    rubble_variant_ignore
        .apply_action(&ignored_cast)
        .expect("Rubble-land Ignore variant Crater executes");
    let owned_cast = rubble_land_variant
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == rubble_variant_cast.descriptor)
        .unwrap();
    let rubble_variant_owned = rubble_land_variant
        .clone()
        .apply_action_owned(&owned_cast)
        .expect("Rubble-land owned variant Crater executes");
    assert_eq!(
        rubble_variant_ignore.position,
        rubble_variant_result.position
    );
    assert_eq!(
        rubble_variant_owned.position,
        rubble_variant_result.position
    );
    assert_eq!(
        rubble_variant_ignore.state_hash().unwrap(),
        variant_result_hash
    );
    assert_eq!(
        rubble_variant_owned.state_hash().unwrap(),
        variant_result_hash
    );
    assert_eq!(
        rubble_variant_ignore.legal_actions().unwrap(),
        variant_result_actions
    );
    assert_eq!(
        rubble_variant_owned.legal_actions().unwrap(),
        variant_result_actions
    );
    assert_eq!(
        rubble_land_variant.state_hash().unwrap(),
        variant_parent_hash
    );
    assert_eq!(rubble_land_variant.position, variant_parent_position);
    assert_eq!(
        rubble_land_variant.legal_actions().unwrap(),
        variant_parent_actions
    );
    assert_eq!(
        rubble_variant_result.position.phase,
        Phase::TriggerOrder,
        "Rubble becomes Land, enabling the Landbound stealth-loss source; events={rubble_variant_events:?}"
    );
    assert!(sources.iter().all(|id| {
        rubble_variant_result
            .position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == *id && unit.death_marked)
    }));
    let reverted_provider = rubble_variant_result
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == provider_id)
        .unwrap();
    assert_eq!(reverted_provider.controller, Seat::South);
    assert!(!reverted_provider.stealthed);
    assert!(matches!(
        &rubble_variant_result.position.artifacts[0].placement,
        ArtifactPlacement::Carried {
            bearer: UnitTarget::Minion { instance_id, seat: Seat::South }, ..
        } if *instance_id == provider_id
    ));
    let mut north_rubble_orders: Vec<_> = rubble_variant_result
        .legal_actions()
        .unwrap()
        .into_iter()
        .filter_map(|action| match action.descriptor {
            ActionDescriptor::OrderTriggers {
                source_instance_id, ..
            } => Some(source_instance_id),
            _ => None,
        })
        .collect();
    north_rubble_orders.sort_unstable();
    let mut expected_north_orders = sources.to_vec();
    expected_north_orders.sort_unstable();
    assert_eq!(north_rubble_orders, expected_north_orders);
    for first_source in north_rubble_orders {
        let mut branch = rubble_variant_result.clone();
        let first = branch
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|action| {
                matches!(
                    &action.descriptor,
                    ActionDescriptor::OrderTriggers { source_instance_id, .. }
                        if source_instance_id == &first_source
                )
            })
            .unwrap();
        let (ordered_events, _) = branch
            .apply_action_recorded(&first)
            .expect("North Rubble branch completes both DrawSites");
        let drawn_sources: Vec<_> = ordered_events
            .iter()
            .filter(|(kind, _)| kind == "site-drawn")
            .map(|(_, payload)| payload["sourceInstanceId"].as_str().unwrap().to_owned())
            .collect();
        let expected_draw_order = [
            first_source.to_string(),
            sources
                .iter()
                .find(|source| **source != first_source)
                .unwrap()
                .to_string(),
        ];
        assert_eq!(drawn_sources, expected_draw_order);
        assert_draw_source_seats(&ordered_events, &sources, &first_source, Seat::North);
        assert!(branch.position.pending_deathrites.is_none());
        assert_eq!(branch.position.phase, Phase::Main);
        assert!(sources.iter().all(|id| {
            branch.position.players[seat_index(Seat::North)]
                .cemetery
                .iter()
                .any(|card| card.instance_id == *id)
        }));
        assert!(
            branch.position.players[seat_index(Seat::North)]
                .cemetery
                .iter()
                .any(|card| card.instance_id == site_id)
        );
        assert_eq!(
            ordered_events
                .iter()
                .filter(|(kind, _)| kind == "magic-resolved")
                .count(),
            1
        );
        let retained_parent_position = rubble_variant_result.position.clone();
        let parent_hash = rubble_variant_result.state_hash().unwrap();
        let parent_actions = rubble_variant_result.legal_actions().unwrap();
        let ignored_complete = complete_order_ignore(&rubble_variant_result, &first_source);
        let owned_complete = complete_order_owned(&rubble_variant_result, &first_source);
        assert_eq!(ignored_complete.position, branch.position);
        assert_eq!(owned_complete.position, branch.position);
        assert_eq!(
            ignored_complete.state_hash().unwrap(),
            branch.state_hash().unwrap()
        );
        assert_eq!(
            owned_complete.state_hash().unwrap(),
            branch.state_hash().unwrap()
        );
        assert_eq!(
            ignored_complete.legal_actions().unwrap(),
            branch.legal_actions().unwrap()
        );
        assert_eq!(
            owned_complete.legal_actions().unwrap(),
            branch.legal_actions().unwrap()
        );
        assert_eq!(rubble_variant_result.position, retained_parent_position);
        assert_eq!(rubble_variant_result.state_hash().unwrap(), parent_hash);
        assert_eq!(
            rubble_variant_result.legal_actions().unwrap(),
            parent_actions
        );
    }

    let mut mirrored_rubble_variant = rubble_land_variant.clone();
    swap_game_seats_for_mirrored_rule_proof(&mut mirrored_rubble_variant);
    let mirrored_source = mirrored_rubble_variant
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == hound_id)
        .unwrap();
    assert!(mirrored_rubble_variant.minion_is_disabled(mirrored_source));
    let mirrored_rubble_cast = mirrored_rubble_variant
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|action| matches!(
                &action.descriptor,
                ActionDescriptor::CastMagic { card_id, target_site_instance_id: Some(target), discard_site_instance_id: Some(_), .. }
                    if card_id == "north-spell-50" && target == &site_id
            ))
            .expect("mirrored Rubble-land variant issued Crater");
    let mirrored_variant_parent_position = mirrored_rubble_variant.position.clone();
    let mut mirrored_rubble_result = mirrored_rubble_variant.clone();
    let mut mirrored_rubble_events = Vec::new();
    mirrored_rubble_result
        .apply_action_with_log(
            &mirrored_rubble_cast,
            &mut OutcomeLog::Record(&mut mirrored_rubble_events),
            None,
            None,
        )
        .expect("mirrored Rubble-land variant Crater executes");
    let mirrored_variant_parent_hash = mirrored_rubble_variant.state_hash().unwrap();
    let mirrored_variant_parent_actions = mirrored_rubble_variant.legal_actions().unwrap();
    let mirrored_variant_result_hash = mirrored_rubble_result.state_hash().unwrap();
    let mirrored_variant_result_actions = mirrored_rubble_result.legal_actions().unwrap();
    let mut mirrored_variant_ignore = mirrored_rubble_variant.clone();
    let mirrored_variant_ignore_cast = mirrored_variant_ignore
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == mirrored_rubble_cast.descriptor)
        .unwrap();
    mirrored_variant_ignore
        .apply_action(&mirrored_variant_ignore_cast)
        .expect("mirrored Rubble-land Ignore path executes Crater");
    let mirrored_variant_owned_cast = mirrored_rubble_variant
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| action.descriptor == mirrored_rubble_cast.descriptor)
        .unwrap();
    let mirrored_variant_owned = mirrored_rubble_variant
        .clone()
        .apply_action_owned(&mirrored_variant_owned_cast)
        .expect("mirrored Rubble-land owned path executes Crater");
    assert_eq!(
        mirrored_variant_ignore.position,
        mirrored_rubble_result.position
    );
    assert_eq!(
        mirrored_variant_owned.position,
        mirrored_rubble_result.position
    );
    assert_eq!(
        mirrored_variant_ignore.state_hash().unwrap(),
        mirrored_variant_result_hash
    );
    assert_eq!(
        mirrored_variant_owned.state_hash().unwrap(),
        mirrored_variant_result_hash
    );
    assert_eq!(
        mirrored_variant_ignore.legal_actions().unwrap(),
        mirrored_variant_result_actions
    );
    assert_eq!(
        mirrored_variant_owned.legal_actions().unwrap(),
        mirrored_variant_result_actions
    );
    assert_eq!(
        mirrored_rubble_variant.state_hash().unwrap(),
        mirrored_variant_parent_hash
    );
    assert_eq!(
        mirrored_rubble_variant.position,
        mirrored_variant_parent_position
    );
    assert_eq!(
        mirrored_rubble_variant.legal_actions().unwrap(),
        mirrored_variant_parent_actions
    );
    assert_eq!(mirrored_rubble_result.position.phase, Phase::TriggerOrder);
    assert!(sources.iter().all(|id| {
        mirrored_rubble_result
            .position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == *id && unit.death_marked)
    }));
    let mirrored_provider = mirrored_rubble_result
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == provider_id)
        .unwrap();
    assert_eq!(mirrored_provider.controller, Seat::North);
    assert!(!mirrored_provider.stealthed);
    assert!(matches!(
        &mirrored_rubble_result.position.artifacts[0].placement,
        ArtifactPlacement::Carried {
            bearer: UnitTarget::Minion { instance_id, seat: Seat::North }, ..
        } if *instance_id == provider_id
    ));
    let mut mirrored_orders: Vec<_> = mirrored_rubble_result
        .legal_actions()
        .unwrap()
        .into_iter()
        .filter_map(|action| match action.descriptor {
            ActionDescriptor::OrderTriggers {
                source_instance_id, ..
            } => Some(source_instance_id),
            _ => None,
        })
        .collect();
    mirrored_orders.sort_unstable();
    let mut expected_orders = sources.to_vec();
    expected_orders.sort_unstable();
    assert_eq!(mirrored_orders, expected_orders);
    for first_source in mirrored_orders {
        let mut branch = mirrored_rubble_result.clone();
        let first = branch
            .legal_actions()
            .unwrap()
            .into_iter()
            .find(|action| {
                matches!(
                    &action.descriptor,
                    ActionDescriptor::OrderTriggers { source_instance_id, .. }
                        if source_instance_id == &first_source
                )
            })
            .unwrap();
        let (ordered_events, _) = branch
            .apply_action_recorded(&first)
            .expect("mirrored Rubble branch completes both Deathrites");
        let drawn_sources: Vec<_> = ordered_events
            .iter()
            .filter(|(kind, _)| kind == "site-drawn")
            .map(|(_, payload)| payload["sourceInstanceId"].as_str().unwrap().to_owned())
            .collect();
        let expected_draw_order = [
            first_source.to_string(),
            sources
                .iter()
                .find(|source| **source != first_source)
                .unwrap()
                .to_string(),
        ];
        assert_eq!(drawn_sources, expected_draw_order);
        assert_draw_source_seats(&ordered_events, &sources, &first_source, Seat::South);
        assert!(branch.position.pending_deathrites.is_none());
        assert_eq!(branch.position.phase, Phase::Main);
        assert!(sources.iter().all(|id| {
            branch.position.players[seat_index(Seat::South)]
                .cemetery
                .iter()
                .any(|card| card.instance_id == *id)
        }));
        assert_eq!(
            ordered_events
                .iter()
                .filter(|(kind, _)| kind == "magic-resolved")
                .count(),
            1
        );
        let retained_parent_position = mirrored_rubble_result.position.clone();
        let parent_hash = mirrored_rubble_result.state_hash().unwrap();
        let parent_actions = mirrored_rubble_result.legal_actions().unwrap();
        let ignored_complete = complete_order_ignore(&mirrored_rubble_result, &first_source);
        let owned_complete = complete_order_owned(&mirrored_rubble_result, &first_source);
        assert_eq!(ignored_complete.position, branch.position);
        assert_eq!(owned_complete.position, branch.position);
        assert_eq!(
            ignored_complete.state_hash().unwrap(),
            branch.state_hash().unwrap()
        );
        assert_eq!(
            owned_complete.state_hash().unwrap(),
            branch.state_hash().unwrap()
        );
        assert_eq!(
            ignored_complete.legal_actions().unwrap(),
            branch.legal_actions().unwrap()
        );
        assert_eq!(
            owned_complete.legal_actions().unwrap(),
            branch.legal_actions().unwrap()
        );
        assert_eq!(mirrored_rubble_result.position, retained_parent_position);
        assert_eq!(mirrored_rubble_result.state_hash().unwrap(), parent_hash);
        assert_eq!(
            mirrored_rubble_result.legal_actions().unwrap(),
            parent_actions
        );
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "keeps the approved Rubble footprint and region control matrix in one proof"
)]
fn landbound_rubble_footprint_and_region_classification_controls() {
    let cells = [
        Cell::parse("B3").unwrap(),
        Cell::parse("C3").unwrap(),
        Cell::parse("B4").unwrap(),
        Cell::parse("C4").unwrap(),
    ];
    let (mut game, _) = marked_lifecycle_fixture(false, false);
    let template_cell = Cell::parse("C3").unwrap();
    let template = game.position.sites[template_cell.index()]
        .as_ref()
        .expect("template Site")
        .clone();
    let site_definition = template.card.card_id;
    let CardFacts::Site(site_facts) = &mut Arc::get_mut(&mut game.rules)
        .expect("unshared rules")
        .cards[usize::from(site_definition.0)]
    .facts
    else {
        panic!("template is a Site")
    };
    site_facts.elements = ElementSet::empty().with(Element::Water);
    for cell in cells {
        game.position.sites[cell.index()] = Some(template.clone());
        game.position.rubble[cell.index()] = None;
    }
    game.position.sites[cells[1].index()] = None;
    game.position.rubble[cells[1].index()] =
        Some(identity_hash(&json!({"fixture":"footprint-rubble"})).unwrap());

    let landbound_card = game.position.players[seat_index(Seat::South)]
        .spellbook
        .pop()
        .expect("Landbound card");
    let landbound_definition = landbound_card.card_id;
    let CardFacts::Minion(landbound_facts) = &mut Arc::get_mut(&mut game.rules)
        .expect("unshared rules")
        .cards[usize::from(landbound_definition.0)]
    .facts
    else {
        panic!("Landbound is a Minion")
    };
    landbound_facts.landbound = true;
    landbound_facts.burrowing = true;
    landbound_facts.submerge = true;
    let landbound_id = landbound_card.instance_id.clone();
    let mut unit = SummonPlacement {
        card: landbound_card,
        controller: Seat::South,
        lance_count: 0,
        location: cells[0],
        occupied_cells: Some(cells),
        region: Region::Surface,
        stealthed: false,
        warded: false,
    }
    .into_unit();
    unit.damage = 2;
    assert!(!game.minion_is_disabled(&unit));
    game.position.sites[cells[1].index()] = Some(template.clone());
    game.position.rubble[cells[1].index()] = None;
    assert!(
        game.minion_is_disabled(&unit),
        "all-Water footprint is disabled"
    );
    game.position.sites[cells[1].index()] = None;
    game.position.rubble[cells[1].index()] =
        Some(identity_hash(&json!({"fixture":"footprint-rubble-again"})).unwrap());
    assert!(
        !game.minion_is_disabled(&unit),
        "any Land cell enables the footprint"
    );
    unit.disabled_until_damaged = true;
    assert!(game.minion_is_disabled(&unit));
    unit.disabled_until_damaged = false;
    unit.disable_effects.push(DisableEffect {
        expires_at_seat: Seat::North,
        overstayed: false,
        source_instance_id: landbound_id.clone(),
    });
    assert!(game.minion_is_disabled(&unit));
    unit.disable_effects.clear();
    unit.temporary_modifiers
        .grant(TemporaryModifierKind::Silence, 1, landbound_id.clone());
    assert!(game.minion_abilities_lost(&unit));
    unit.temporary_modifiers
        .take(TemporaryModifierKind::Silence);
    assert!(!game.minion_abilities_lost(&unit));

    let artifact_card = game.position.players[seat_index(Seat::South)]
        .spellbook
        .iter()
        .position(|card| {
            matches!(
                game.rules.cards[usize::from(card.card_id.0)].facts,
                CardFacts::Artifact(_)
            )
        })
        .map(|index| {
            game.position.players[seat_index(Seat::South)]
                .spellbook
                .remove(index)
        })
        .expect("loose Artifact card");
    let mut artifact_card = artifact_card;
    artifact_card.enter_realm().unwrap();
    let artifact_id = artifact_card.instance_id.clone();
    unit.region = Region::Underwater;
    game.position.units.push(unit);
    game.position.artifacts.push(ArtifactPosition {
        card: artifact_card,
        placement: ArtifactPlacement::Loose {
            location: cells[1],
            region: Region::Underwater,
        },
    });
    game.settle_overlay_layers(&cells);
    let settled_unit = game
        .position
        .units
        .iter()
        .find(|candidate| candidate.card.instance_id == landbound_id)
        .unwrap();
    assert_eq!(settled_unit.region, Region::Underground);
    assert_eq!(settled_unit.damage, 2);
    assert_eq!(settled_unit.controller, Seat::South);
    assert_eq!(game.position.artifacts[0].card.instance_id, artifact_id);
    assert!(matches!(
        game.position.artifacts[0].placement,
        ArtifactPlacement::Loose {
            location,
            region: Region::Underground
        } if location == cells[1]
    ));

    game.position.sites[cells[1].index()] = Some(template);
    game.position.rubble[cells[1].index()] = None;
    let all_water_unit = game
        .position
        .units
        .iter_mut()
        .find(|candidate| candidate.card.instance_id == landbound_id)
        .expect("same footprint Landbound occurrence");
    all_water_unit.region = Region::Underwater;
    all_water_unit.damage = 2;
    all_water_unit.controller = Seat::South;
    game.position.artifacts[0].placement = ArtifactPlacement::Loose {
        location: cells[1],
        region: Region::Underwater,
    };
    game.settle_overlay_layers(&cells);
    let all_water_unit = game
        .position
        .units
        .iter()
        .find(|candidate| candidate.card.instance_id == landbound_id)
        .expect("same footprint Landbound occurrence survives all-Water relayer");
    assert_eq!(all_water_unit.region, Region::Underwater);
    assert_eq!(all_water_unit.damage, 2);
    assert_eq!(all_water_unit.controller, Seat::South);
    assert!(matches!(
        game.position.artifacts[0].placement,
        ArtifactPlacement::Loose {
            region: Region::Underwater,
            ..
        }
    ));

    game.position.rubble[cells[1].index()] =
        Some(identity_hash(&json!({"fixture":"mixed-rubble"})).unwrap());
    let mut straddling_void = game
        .position
        .units
        .iter()
        .find(|candidate| candidate.card.instance_id == landbound_id)
        .expect("same footprint Landbound occurrence")
        .clone();
    straddling_void.region = Region::Surface;
    straddling_void.occupied_cells =
        Some([cells[1], Cell::parse("A1").unwrap(), cells[2], cells[3]]);
    assert!(matches!(
        game.region_disposition(&straddling_void),
        RegionDisposition::Dies
    ));
}

#[expect(
    clippy::too_many_lines,
    reason = "builds both approved real-terrain Rubble layer scenarios without new abstractions"
)]
fn rubble_layer_fixture(
    water_site: bool,
    submerge_only: bool,
) -> (Game, Cell, IdentityHash, IdentityHash, IdentityHash) {
    let (mut game, _) = marked_lifecycle_fixture(false, false);
    game.position.units.clear();
    game.position.artifacts.clear();
    game.position.auras.clear();
    let cell = Cell::parse("C3").unwrap();
    let site_id = game.position.sites[cell.index()]
        .as_ref()
        .expect("test Site")
        .card
        .card_id;
    let CardFacts::Site(site_facts) =
        &mut Arc::get_mut(&mut game.rules).expect("unshared rules").cards[usize::from(site_id.0)]
            .facts
    else {
        panic!("test location is a Site")
    };
    site_facts.elements = if water_site {
        ElementSet::empty().with(Element::Water)
    } else {
        ElementSet::empty().with(Element::Earth)
    };

    let facts = |id: &str, value: Value| {
        crate::facts::parse_card_definition(id, &value).expect("test card facts")
    };
    let replacements = [
        (
            "north-spell-44",
            json!({"cardType":"magic","destroyTargetSite":true,"manaCost":0,"thresholds":{"air":0,"earth":0,"fire":0,"water":0}}),
        ),
        (
            "north-spell-45",
            json!({"cardType":"aura","affectedSitesAreFlooded":true,"manaCost":0,"thresholds":{"air":0,"earth":0,"fire":0,"water":0}}),
        ),
        (
            "north-spell-46",
            json!({"cardType":"aura","affectedSitesAreFlooded":true,"manaCost":0,"thresholds":{"air":0,"earth":0,"fire":0,"water":0}}),
        ),
        (
            "north-spell-47",
            json!({"cardType":"aura","affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold":true,"manaCost":0,"thresholds":{"air":0,"earth":0,"fire":0,"water":0}}),
        ),
        (
            "north-spell-48",
            json!({"cardType":"magic","burrowTargetMinionOrArtifact":true,"manaCost":0,"thresholds":{"air":0,"earth":0,"fire":0,"water":0}}),
        ),
        (
            "north-spell-49",
            json!({"cardType":"magic","burrowTargetMinionOrArtifact":true,"manaCost":0,"thresholds":{"air":0,"earth":0,"fire":0,"water":0}}),
        ),
    ];
    for (id, value) in replacements {
        let index = game
            .rules
            .cards
            .binary_search_by(|definition| definition.id.as_str().cmp(id))
            .unwrap();
        Arc::get_mut(&mut game.rules).unwrap().cards[index].facts = facts(id, value);
    }
    let artifact_index = game
        .rules
        .cards
        .binary_search_by(|definition| definition.id.as_str().cmp("north-spell-43"))
        .unwrap();
    let source_artifact_index = game
        .rules
        .cards
        .binary_search_by(|definition| definition.id.as_str().cmp("south-spell-50"))
        .unwrap();
    let artifact_facts = game.rules.cards[source_artifact_index].facts.clone();
    Arc::get_mut(&mut game.rules).unwrap().cards[artifact_index].facts = artifact_facts;

    let take_spell = |game: &mut Game, id: &str| {
        let player = &mut game.position.players[seat_index(Seat::North)];
        let index = player
            .spellbook
            .iter()
            .position(|card| game.rules.cards[usize::from(card.card_id.0)].id == id)
            .expect("test spellbook card");
        player.spellbook.remove(index)
    };
    let landbound_card = take_spell(&mut game, "north-spell-3");
    let landbound_definition = landbound_card.card_id;
    let CardFacts::Minion(landbound_facts) = &mut Arc::get_mut(&mut game.rules).unwrap().cards
        [usize::from(landbound_definition.0)]
    .facts
    else {
        panic!("Landbound is a Minion")
    };
    landbound_facts.landbound = true;
    landbound_facts.attack = 2;
    landbound_facts.defense = 4;
    landbound_facts.deathrite_damage_each_unit_here = None;
    landbound_facts.deathrite_draw_site = false;
    game.recompile_deathrites();
    let landbound_id = landbound_card.instance_id.clone();
    let mut landbound = SummonPlacement {
        card: landbound_card,
        controller: Seat::North,
        lance_count: 0,
        location: cell,
        occupied_cells: None,
        region: Region::Surface,
        stealthed: false,
        warded: false,
    }
    .into_unit();
    landbound.summoning_sickness = false;

    let burrow_card = take_spell(&mut game, "north-spell-4");
    let burrow_definition = burrow_card.card_id;
    let CardFacts::Minion(burrow_facts) =
        &mut Arc::get_mut(&mut game.rules).unwrap().cards[usize::from(burrow_definition.0)].facts
    else {
        panic!("Submerge minion is a Minion")
    };
    burrow_facts.attack = 1;
    burrow_facts.defense = 4;
    burrow_facts.deathrite_damage_each_unit_here = None;
    burrow_facts.deathrite_draw_site = false;
    burrow_facts.burrowing = !submerge_only;
    burrow_facts.submerge = true;
    game.recompile_deathrites();
    let burrow_id = burrow_card.instance_id.clone();
    let mut burrow = SummonPlacement {
        card: burrow_card,
        controller: Seat::North,
        lance_count: 0,
        location: cell,
        occupied_cells: None,
        region: Region::Surface,
        stealthed: false,
        warded: false,
    }
    .into_unit();
    burrow.summoning_sickness = false;
    game.position.units.extend([landbound, burrow]);

    for id in [
        "north-spell-44",
        "north-spell-45",
        "north-spell-46",
        "north-spell-47",
        "north-spell-48",
        "north-spell-49",
        "north-spell-43",
    ] {
        let card = take_spell(&mut game, id);
        game.position.players[seat_index(Seat::North)]
            .hand_spellbook
            .push(card);
    }
    let artifact_id = game.position.players[seat_index(Seat::North)]
        .hand_spellbook
        .iter()
        .find(|card| game.rules.cards[usize::from(card.card_id.0)].id == "north-spell-43")
        .unwrap()
        .instance_id
        .clone();
    for seat in [Seat::North, Seat::South] {
        game.position.players[seat_index(seat)].domain_established = true;
        game.position.players[seat_index(seat)].mana = 20;
    }
    game.position.phase = Phase::Main;
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.turn_controller = Some(Seat::North);
    // An untapped Avatar over the void must play a site under itself first (Codex af65379e).
    for player in &mut game.position.players {
        player.avatar.tapped = true;
    }
    (game, cell, landbound_id, burrow_id, artifact_id)
}

fn play_game_action(
    game: &mut Game,
    predicate: impl Fn(&ActionDescriptor) -> bool,
    label: &str,
) -> Vec<(String, Value)> {
    let action = game
        .legal_actions()
        .expect("issued actions")
        .into_iter()
        .find(|action| predicate(&action.descriptor))
        .unwrap_or_else(|| panic!("issued {label} action"));
    game.apply_action_recorded(&action)
        .unwrap_or_else(|error| panic!("{label} resolves: {error}"))
        .0
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "proves Rubble overlays and flooded Site replacement preserve both lower layers"
)]
fn rubble_terrain_overlay_and_site_destruction_keep_actual_region() {
    let (mut land, cell, landbound_id, burrow_id, artifact_id) = rubble_layer_fixture(false, false);
    let site_id = land.position.sites[cell.index()]
        .as_ref()
        .unwrap()
        .card
        .instance_id
        .clone();
    play_game_action(
        &mut land,
        |descriptor| matches!(descriptor, ActionDescriptor::CastArtifact { card_id, cell: Some(target), .. } if card_id == "north-spell-43" && target == &cell),
        "loose Artifact conjuration",
    );
    play_game_action(
        &mut land,
        |descriptor| matches!(descriptor, ActionDescriptor::CastMagic { card_id, target: Some(target), .. } if card_id == "north-spell-48" && target.instance_id() == &burrow_id),
        "Bury the compatible minion",
    );
    play_game_action(
        &mut land,
        |descriptor| matches!(descriptor, ActionDescriptor::CastMagic { card_id, target_artifact_instance_id: Some(target), .. } if card_id == "north-spell-49" && target == &artifact_id),
        "Bury the loose Artifact",
    );
    assert_eq!(
        land.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == burrow_id)
            .unwrap()
            .region,
        Region::Underground
    );
    assert!(matches!(
        land.position.artifacts[0].placement,
        ArtifactPlacement::Loose {
            region: Region::Underground,
            ..
        }
    ));
    play_game_action(
        &mut land,
        |descriptor| matches!(descriptor, ActionDescriptor::CastMagic { card_id, target_site_instance_id: Some(target), .. } if card_id == "north-spell-44" && target == &site_id),
        "destroy the Land Site",
    );
    assert!(land.position.sites[cell.index()].is_none());
    assert!(land.position.rubble[cell.index()].is_some());
    assert!(
        !land.minion_is_disabled(
            land.position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == landbound_id)
                .unwrap()
        )
    );
    assert_eq!(
        land.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == burrow_id)
            .unwrap()
            .region,
        Region::Underground
    );
    assert!(matches!(
        land.position.artifacts[0].placement,
        ArtifactPlacement::Loose {
            region: Region::Underground,
            ..
        }
    ));
    play_game_action(
        &mut land,
        |descriptor| matches!(descriptor, ActionDescriptor::CastAura { card_id, cells, .. } if card_id == "north-spell-45" && cells.contains(&cell)),
        "Flood the Rubble",
    );
    assert!(land.is_water_site(cell));
    assert!(
        land.minion_is_disabled(
            land.position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == landbound_id)
                .unwrap()
        )
    );
    assert_eq!(
        land.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == burrow_id)
            .unwrap()
            .region,
        Region::Underwater
    );
    assert!(matches!(
        land.position.artifacts[0].placement,
        ArtifactPlacement::Loose {
            region: Region::Underwater,
            ..
        }
    ));
    play_game_action(
        &mut land,
        |descriptor| matches!(descriptor, ActionDescriptor::CastAura { card_id, cells, .. } if card_id == "north-spell-47" && cells.contains(&cell)),
        "Drought the Rubble",
    );
    assert!(land.is_land_site(cell));
    assert!(
        !land.minion_is_disabled(
            land.position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == landbound_id)
                .unwrap()
        )
    );
    assert_eq!(
        land.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == burrow_id)
            .unwrap()
            .region,
        Region::Underground
    );
    assert!(matches!(
        land.position.artifacts[0].placement,
        ArtifactPlacement::Loose {
            region: Region::Underground,
            ..
        }
    ));
    play_game_action(
        &mut land,
        |descriptor| matches!(descriptor, ActionDescriptor::CastAura { card_id, cells, .. } if card_id == "north-spell-46" && cells.contains(&cell)),
        "latest Flood wins on Rubble",
    );
    assert!(land.is_water_site(cell));
    assert_eq!(
        land.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == burrow_id)
            .unwrap()
            .region,
        Region::Underwater
    );

    let (mut flooded, cell, _, burrow_id, artifact_id) = rubble_layer_fixture(false, true);
    let submerge_index = flooded
        .rules
        .cards
        .binary_search_by(|definition| definition.id.as_str().cmp("north-spell-48"))
        .unwrap();
    Arc::get_mut(&mut flooded.rules).unwrap().cards[submerge_index].facts =
            crate::facts::parse_card_definition(
                "north-spell-48",
                &json!({"cardType":"magic","submergeTargetMinion":true,"manaCost":0,"thresholds":{"air":0,"earth":0,"fire":0,"water":0}}),
            )
            .unwrap();
    let submerge = &mut Arc::get_mut(&mut flooded.rules).unwrap().cards[submerge_index];
    submerge.abilities = ability::CompiledAbilities::from_facts(&submerge.facts);
    let site_id = flooded.position.sites[cell.index()]
        .as_ref()
        .unwrap()
        .card
        .instance_id
        .clone();
    play_game_action(
        &mut flooded,
        |descriptor| matches!(descriptor, ActionDescriptor::CastArtifact { card_id, cell: Some(target), .. } if card_id == "north-spell-43" && target == &cell),
        "loose Artifact conjuration on Land Site",
    );
    play_game_action(
        &mut flooded,
        |descriptor| matches!(descriptor, ActionDescriptor::CastMagic { card_id, target_artifact_instance_id: Some(target), .. } if card_id == "north-spell-49" && target == &artifact_id),
        "Bury loose Artifact on Land Site",
    );
    play_game_action(
        &mut flooded,
        |descriptor| matches!(descriptor, ActionDescriptor::CastAura { card_id, cells, .. } if card_id == "north-spell-45" && cells.contains(&cell)),
        "Flood the Water Site",
    );
    play_game_action(
        &mut flooded,
        |descriptor| matches!(descriptor, ActionDescriptor::CastMagic { card_id, target: Some(target), .. } if card_id == "north-spell-48" && target.instance_id() == &burrow_id),
        "Submerge Submerge-only minion at Water Site",
    );
    assert_eq!(
        flooded
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == burrow_id)
            .unwrap()
            .region,
        Region::Underwater
    );
    assert!(matches!(
        flooded.position.artifacts[0].placement,
        ArtifactPlacement::Loose {
            region: Region::Underwater,
            ..
        }
    ));
    let events = play_game_action(
        &mut flooded,
        |descriptor| matches!(descriptor, ActionDescriptor::CastMagic { card_id, target_site_instance_id: Some(target), .. } if card_id == "north-spell-44" && target == &site_id),
        "destroy Flooded Water Site",
    );
    assert!(events.iter().any(|(kind, _)| kind == "site-destroyed"));
    assert!(events.iter().any(|(kind, _)| kind == "rubble-created"));
    assert!(flooded.position.sites[cell.index()].is_none());
    assert!(flooded.position.rubble[cell.index()].is_some());
    assert!(flooded.is_water_site(cell));
    assert_eq!(
        flooded
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == burrow_id)
            .unwrap()
            .region,
        Region::Underwater
    );
    assert!(matches!(
        flooded.position.artifacts[0].placement,
        ArtifactPlacement::Loose {
            region: Region::Underwater,
            ..
        }
    ));
    assert!(matches!(
        flooded.region_disposition(
            flooded
                .position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == burrow_id)
                .unwrap()
        ),
        RegionDisposition::Survives
    ));

    let (mut fate, cell, _, burrow_id, artifact_id) = rubble_layer_fixture(true, false);
    fate.position
        .units
        .retain(|unit| unit.card.instance_id == burrow_id);
    let fate_source_index = fate
        .rules
        .cards
        .binary_search_by(|definition| definition.id.as_str().cmp("north-spell-46"))
        .unwrap();
    Arc::get_mut(&mut fate.rules).unwrap().cards[fate_source_index].facts =
        crate::facts::parse_card_definition(
            "north-spell-46",
            &json!({
                "affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities": true,
                "cardType":"aura", "manaCost":0,
                "thresholds":{"air":0,"earth":0,"fire":0,"water":0}
            }),
        )
        .unwrap();
    let site_id = fate.position.sites[cell.index()]
        .as_ref()
        .unwrap()
        .card
        .instance_id
        .clone();
    play_game_action(
        &mut fate,
        |descriptor| matches!(descriptor, ActionDescriptor::CastArtifact { card_id, cell: Some(target), .. } if card_id == "north-spell-43" && target == &cell),
        "loose Artifact for Fate replacement drain",
    );
    play_game_action(
        &mut fate,
        |descriptor| matches!(descriptor, ActionDescriptor::CastAura { card_id, cells, .. } if card_id == "north-spell-46" && cells.contains(&cell)),
        "Fate submerges occupants of the non-Ordinary Water Site",
    );
    assert!(fate.is_water_site(cell));
    assert_eq!(
        fate.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == burrow_id)
            .unwrap()
            .region,
        Region::Underwater
    );
    assert!(matches!(
        fate.position.artifacts[0].placement,
        ArtifactPlacement::Loose {
            region: Region::Underwater,
            ..
        }
    ));
    let events = play_game_action(
        &mut fate,
        |descriptor| matches!(descriptor, ActionDescriptor::CastMagic { card_id, target_site_instance_id: Some(target), .. } if card_id == "north-spell-44" && target == &site_id),
        "Fate-only Water Site replacement with Ordinary Rubble",
    );
    assert!(events.iter().any(|(kind, _)| kind == "site-destroyed"));
    assert!(events.iter().any(|(kind, _)| kind == "rubble-created"));
    assert!(fate.position.sites[cell.index()].is_none());
    assert!(fate.position.rubble[cell.index()].is_some());
    assert!(!fate.is_water_site(cell));
    assert!(fate.is_land_site(cell));
    assert_eq!(
        fate.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == burrow_id)
            .unwrap()
            .region,
        Region::Underground
    );
    assert!(matches!(
        fate.position.artifacts[0].placement,
        ArtifactPlacement::Loose {
            region: Region::Underground,
            ..
        }
    ));
    assert_eq!(fate.position.artifacts[0].card.instance_id, artifact_id);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one direct internal fixture proves Ranged control reversion and a combined death cohort"
)]
fn ranged_stealth_control_reversion_joins_hit_and_power_loss_deaths() {
    let (mut game, sources) = marked_lifecycle_fixture(true, false);
    let shooter_id = game
        .position
        .units
        .iter()
        .find(|u| !sources.contains(&u.card.instance_id))
        .unwrap()
        .card
        .instance_id
        .clone();
    let shooter_card = game
        .position
        .units
        .iter()
        .find(|u| u.card.instance_id == shooter_id)
        .unwrap()
        .card
        .card_id;
    let CardFacts::Minion(facts) =
        &mut Arc::get_mut(&mut game.rules).unwrap().cards[usize::from(shooter_card.0)].facts
    else {
        panic!("shooter")
    };
    facts.ranged = true;
    facts.stealth = true;
    facts.other_nearby_allies_power_bonus = true;
    for id in &sources {
        let card_id = game
            .position
            .units
            .iter()
            .find(|u| u.card.instance_id == *id)
            .unwrap()
            .card
            .card_id;
        let CardFacts::Minion(facts) =
            &mut Arc::get_mut(&mut game.rules).unwrap().cards[usize::from(card_id.0)].facts
        else {
            panic!("Deathrite body")
        };
        facts.attack = 1;
        facts.defense = 1;
        facts.deathrite_damage_each_unit_here = None;
        facts.deathrite_draw_site = true;
        game.recompile_deathrites();
        let body = game
            .position
            .units
            .iter_mut()
            .find(|u| u.card.instance_id == *id)
            .unwrap();
        body.damage = 0;
        body.location = Cell::parse(if *id == sources[0] { "B4" } else { "C3" }).unwrap();
    }
    let shooter_cell = Cell::parse("C4").unwrap();
    let shooter = game
        .position
        .units
        .iter_mut()
        .find(|u| u.card.instance_id == shooter_id)
        .unwrap();
    shooter.location = shooter_cell;
    shooter.stealthed = true;
    shooter.summoning_sickness = false;
    shooter.tapped = false;
    game.apply_minion_control_change(
        Some(&UnitTarget::Minion {
            instance_id: shooter_id.clone(),
            seat: Seat::South,
        }),
        Seat::North,
        &sources[0],
        Some(TemporaryControlExpiry::UntilStealthLost),
        false,
        &mut OutcomeLog::Ignore,
    )
    .unwrap();
    game.position
        .units
        .iter_mut()
        .find(|u| u.card.instance_id == sources[0])
        .unwrap()
        .damage = 1;
    for cell in ["C4", "B4", "D4"] {
        let mut card = game.position.players[seat_index(Seat::North)]
            .atlas
            .pop()
            .unwrap();
        card.enter_realm().unwrap();
        game.position.sites[Cell::parse(cell).unwrap().index()] = Some(SitePosition {
            card,
            controller: Seat::North,
            last_flight_turn: None,
            warded: false,
        });
    }
    let south = &mut game.position.players[seat_index(Seat::South)];
    let take = |zones: [&mut Vec<CardInstance>; 2], name: &str| {
        zones
            .into_iter()
            .find_map(|zone| {
                zone.iter()
                    .position(|card| game.rules.cards[usize::from(card.card_id.0)].id == name)
                    .map(|i| zone.remove(i))
            })
            .unwrap()
    };
    let mut artifact = take(
        [&mut south.hand_spellbook, &mut south.spellbook],
        "south-spell-50",
    );
    artifact.enter_realm().unwrap();
    let artifact_id = artifact.instance_id.clone();
    game.position.artifacts.push(ArtifactPosition {
        card: artifact,
        placement: ArtifactPlacement::Carried {
            bearer: UnitTarget::Minion {
                instance_id: shooter_id.clone(),
                seat: Seat::North,
            },
            cell: Some(shooter_cell),
        },
    });
    let mut healthy_card = take(
        [&mut south.hand_spellbook, &mut south.spellbook],
        "south-spell-4",
    );
    healthy_card.enter_realm().unwrap();
    let healthy_id = healthy_card.instance_id.clone();
    game.position.units.push(
        SummonPlacement {
            card: healthy_card,
            controller: Seat::South,
            lance_count: 0,
            location: Cell::parse("D4").unwrap(),
            occupied_cells: None,
            region: Region::Surface,
            stealthed: false,
            warded: false,
        }
        .into_unit(),
    );
    game.position.players[seat_index(Seat::North)]
        .avatar
        .location = Cell::parse("C1").unwrap();
    game.position.players[seat_index(Seat::South)]
        .avatar
        .location = Cell::parse("E1").unwrap();
    // It floats over the void, so untapped it would first need a site (Codex af65379e).
    game.position.players[seat_index(Seat::North)].avatar.tapped = true;
    assert!(game.static_power_death_ids().unwrap().is_empty());
    let parent_position = game.position.clone();
    let parent_hash = game.state_hash().unwrap();
    let parent_actions = game.legal_actions().unwrap();
    let shot = parent_actions
        .iter()
        .find(|a| {
            matches!(&a.descriptor,
            ActionDescriptor::ShootProjectile {shooter_instance_id,hit:Some(target),..}
                if *shooter_instance_id==shooter_id && *target.instance_id()==sources[1])
        })
        .unwrap();
    let mut recorded = game.clone();
    let (events, _) = recorded.apply_action_recorded(shot).unwrap();
    let mut ignored = game.clone();
    ignored.apply_action(shot).unwrap();
    let owned = game.clone().apply_action_owned(shot).unwrap();
    for actual in [&ignored, &owned] {
        assert_eq!(actual.position, recorded.position);
        assert_eq!(actual.state_hash().unwrap(), recorded.state_hash().unwrap());
        assert_eq!(
            actual.legal_actions().unwrap(),
            recorded.legal_actions().unwrap()
        );
    }
    let event_at = |name: &str| events.iter().position(|(kind, _)| kind == name).unwrap();
    assert!(event_at("damage-dealt") < event_at("stealth-lost"));
    assert!(event_at("stealth-lost") < event_at("minion-control-changed"));
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _)| kind == "stealth-lost")
            .count(),
        1
    );
    let allocated = &events[event_at("strike-damage-allocated")].1;
    assert_eq!(
        allocated["amount"], 3,
        "captured power includes the carried Artifact"
    );
    assert_eq!(allocated["strikerInstanceId"], json!(shooter_id));
    assert_eq!(allocated["targetInstanceId"], json!(sources[1]));
    let shooter = recorded
        .position
        .units
        .iter()
        .find(|u| u.card.instance_id == shooter_id)
        .unwrap();
    assert_eq!(shooter.controller, Seat::South);
    assert!(!shooter.stealthed && shooter.tapped);
    assert!(matches!(&recorded.position.artifacts[0].placement,
            ArtifactPlacement::Carried {bearer:UnitTarget::Minion {instance_id,seat:Seat::South},..} if *instance_id==shooter_id));
    assert_eq!(recorded.position.artifacts[0].card.instance_id, artifact_id);
    let pending = recorded.position.pending_deathrites.as_ref().unwrap();
    assert_eq!(recorded.position.phase, Phase::TriggerOrder);
    assert_eq!(pending.marked.len(), 2);
    assert!(
        sources
            .iter()
            .all(|id| pending.marked.iter().any(|r| r.instance_id() == id))
    );
    assert!(
        recorded
            .position
            .units
            .iter()
            .any(|u| u.card.instance_id == healthy_id && !u.death_marked)
    );
    assert_eq!(recorded.legal_actions().unwrap().len(), 2);
    for first_source in &sources {
        let mut branch = recorded.clone();
        let order = branch.legal_actions().unwrap().into_iter().find(|a|matches!(&a.descriptor,
                ActionDescriptor::OrderTriggers {source_instance_id,..} if source_instance_id==first_source)).unwrap();
        let (ordered_events, _) = branch.apply_action_recorded(&order).unwrap();
        let draws: Vec<_> = ordered_events
            .iter()
            .filter(|(kind, _)| kind == "site-drawn")
            .map(|(_, v)| (v["sourceInstanceId"].clone(), v["seat"].clone()))
            .collect();
        let other = sources.iter().find(|id| *id != first_source).unwrap();
        assert_eq!(
            draws,
            [
                (json!(first_source), json!(Seat::North)),
                (json!(other), json!(Seat::North))
            ]
        );
        assert!(branch.position.pending_deathrites.is_none());
        assert_eq!(branch.position.phase, Phase::Main);
        for id in &sources {
            assert_eq!(
                branch.position.players[seat_index(Seat::North)]
                    .cemetery
                    .iter()
                    .filter(|c| c.instance_id == *id)
                    .count(),
                1
            );
        }
        assert!(
            branch
                .position
                .units
                .iter()
                .any(|u| u.card.instance_id == healthy_id && !u.death_marked)
        );
        let mut ignored_branch = ignored.clone();
        ignored_branch.apply_action(&order).unwrap();
        let owned_branch = owned.clone().apply_action_owned(&order).unwrap();
        for actual in [&ignored_branch, &owned_branch] {
            assert_eq!(actual.position, branch.position);
            assert_eq!(actual.state_hash().unwrap(), branch.state_hash().unwrap());
            assert_eq!(
                actual.legal_actions().unwrap(),
                branch.legal_actions().unwrap()
            );
        }
    }
    assert_eq!(game.position, parent_position);
    assert_eq!(game.state_hash().unwrap(), parent_hash);
    assert_eq!(game.legal_actions().unwrap(), parent_actions);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the region and ability matrix shares one native combat fixture"
)]
fn airborne_combat_benefits_require_surface_in_both_seats() {
    for seat in [Seat::North, Seat::South] {
        for region in [
            Region::Surface,
            Region::Void,
            Region::Underground,
            Region::Underwater,
        ] {
            for (responder_airborne, granted) in [(false, false), (true, false), (true, true)] {
                for (attacker_airborne, attacker_ranged) in
                    [(false, false), (false, true), (true, false)]
                {
                    let manifest = crate::synthetic::synthetic_demo_manifest_json(905).unwrap();
                    let mut game = Game::from_manifest_json(&manifest).unwrap();
                    let enemy = other_seat(seat);
                    let cell = Cell::parse("C3").unwrap();
                    for player in &mut game.position.players {
                        player.mulligan_complete = true;
                    }
                    if region != Region::Void {
                        let card = game.position.players[seat_index(seat)].hand_atlas.remove(0);
                        let CardFacts::Site(facts) = &mut Arc::get_mut(&mut game.rules)
                            .unwrap()
                            .cards[usize::from(card.card_id.0)]
                        .facts
                        else {
                            panic!("fixture site")
                        };
                        facts.elements =
                            ElementSet::empty().with(if region == Region::Underwater {
                                Element::Water
                            } else {
                                Element::Earth
                            });
                        game.position.sites[cell.index()] = Some(SitePosition {
                            card,
                            controller: seat,
                            last_flight_turn: None,
                            warded: false,
                        });
                    }
                    let mut ids = Vec::new();
                    for (controller, airborne, ranged) in [
                        (seat, attacker_airborne, attacker_ranged),
                        (enemy, responder_airborne && !granted, false),
                    ] {
                        let mut card = game.position.players[seat_index(controller)]
                            .hand_spellbook
                            .remove(0);
                        let rules = Arc::get_mut(&mut game.rules).unwrap();
                        let CardFacts::Minion(facts) =
                            &mut rules.cards[usize::from(card.card_id.0)].facts
                        else {
                            panic!("fixture minion")
                        };
                        facts.airborne = airborne;
                        facts.ranged = ranged;
                        facts.voidwalk = true;
                        facts.burrowing = true;
                        facts.submerge = true;
                        ids.push(card.instance_id.clone());
                        card.enter_realm().unwrap();
                        let mut unit = SummonPlacement {
                            card,
                            controller,
                            lance_count: 0,
                            location: cell,
                            occupied_cells: None,
                            region,
                            stealthed: false,
                            warded: false,
                        }
                        .into_unit();
                        unit.summoning_sickness = false;
                        if controller == enemy && granted {
                            unit.temporary_modifiers.grant(
                                TemporaryModifierKind::Airborne,
                                1,
                                ids[0].clone(),
                            );
                        }
                        game.position.units.push(unit);
                    }
                    game.position.phase = Phase::Main;
                    game.position.active_seat = seat;
                    game.position.decision_seat = seat;
                    game.position.turn_controller = Some(seat);
                    game.position.turn_number = 1;
                    game.position.players[seat_index(seat)].domain_established = true;
                    let destination = Location { cell, region };
                    assert_eq!(
                        game.minion_would_have_unit_attack_target(
                            &game.position.units[0],
                            destination
                        ),
                        !responder_airborne || region != Region::Surface || attacker_airborne
                    );
                    let mut arriving = game.position.units[0].clone();
                    arriving.region = if region == Region::Surface {
                        Region::Void
                    } else {
                        Region::Surface
                    };
                    let expected_target =
                        !responder_airborne || region != Region::Surface || attacker_airborne;
                    assert_eq!(
                        game.minion_would_have_unit_attack_target(&arriving, destination),
                        expected_target
                    );
                    let responder_card = usize::from(game.position.units[1].card.card_id.0);
                    let CardFacts::Minion(facts) =
                        &mut Arc::get_mut(&mut game.rules).unwrap().cards[responder_card].facts
                    else {
                        unreachable!()
                    };
                    facts.enemies_must_attack_this_if_able = true;
                    assert_eq!(
                        game.minion_would_attack_forced_source(&arriving, destination),
                        expected_target
                    );
                    let CardFacts::Minion(facts) =
                        &mut Arc::get_mut(&mut game.rules).unwrap().cards[responder_card].facts
                    else {
                        unreachable!()
                    };
                    facts.enemies_must_attack_this_if_able = false;
                    // An untapped Avatar over the void must play a site under itself first (Codex af65379e).
                    for player in &mut game.position.players {
                        player.avatar.tapped = true;
                    }
                    let action = game.legal_actions().unwrap().into_iter().find(|a| matches!(&a.descriptor,
                            ActionDescriptor::MoveAndAttack { unit_instance_id, path, .. } if *unit_instance_id == ids[0] && path == &[destination]
                        )).unwrap_or_else(|| panic!("issued stationary move and attack {seat:?} {region:?} {attacker_airborne} {attacker_ranged}"));
                    game.apply_action(&action).unwrap();
                    let actions = game.legal_actions().unwrap();
                    let target = actions.iter().find(|a| matches!(&a.descriptor,
                            ActionDescriptor::DeclareAttack { target: CombatTarget::Minion { instance_id, .. } } if *instance_id == ids[1]
                        ));
                    assert_eq!(
                        target.is_some(),
                        !responder_airborne || region != Region::Surface || attacker_airborne
                    );
                    if let Some(target) = target {
                        let mut recorded = game.clone();
                        recorded.apply_action_recorded(target).unwrap();
                        let mut ignored = game.clone();
                        ignored.apply_action(target).unwrap();
                        let owned = game.clone().apply_action_owned(target).unwrap();
                        assert_eq!(
                            recorded.state_hash().unwrap(),
                            ignored.state_hash().unwrap()
                        );
                        assert_eq!(recorded.state_hash().unwrap(), owned.state_hash().unwrap());
                        assert_eq!(
                            recorded.legal_actions().unwrap(),
                            owned.legal_actions().unwrap()
                        );
                    }
                    let mut declined = game.clone();
                    let decline = declined
                        .legal_actions()
                        .unwrap()
                        .into_iter()
                        .find(|a| matches!(a.descriptor, ActionDescriptor::DeclineAttack))
                        .unwrap();
                    declined.apply_action(&decline).unwrap();
                    assert_eq!(declined.legal_actions().unwrap().iter().any(|a| matches!(&a.descriptor, ActionDescriptor::Intercept { unit_instance_id } if *unit_instance_id == ids[1])), region != Region::Surface || !attacker_airborne || responder_airborne);
                    let responder = &game.position.units[1];
                    let CardFacts::Minion(facts) =
                        &game.rules.cards[usize::from(responder.card.card_id.0)].facts
                    else {
                        unreachable!()
                    };
                    assert_eq!(
                        facts.airborne
                            || responder
                                .temporary_modifiers
                                .has(TemporaryModifierKind::Airborne),
                        responder_airborne
                    );
                    let mut silenced = responder.clone();
                    silenced.temporary_modifiers.grant(
                        TemporaryModifierKind::Silence,
                        1,
                        ids[0].clone(),
                    );
                    // Silence removes printed Airborne and keeps a granted one.
                    assert_eq!(
                        game.minion_is_airborne(&silenced, facts),
                        granted && region == Region::Surface
                    );
                    let mut disabled = responder.clone();
                    disabled.disabled_until_damaged = true;
                    assert!(!game.minion_is_airborne(&disabled, facts));
                    let responder = responder.clone();
                    let facts = facts.clone();
                    game.position.immobile_areas.push(ImmobileArea {
                        cells: BTreeSet::from([cell]),
                        expires_at_seat: None,
                        minions_at_sites_only: true,
                        source_instance_id: ids[0].clone(),
                        suppresses_airborne: true,
                    });
                    assert!(!game.minion_is_airborne(&responder, &facts));
                    game.position.immobile_areas.clear();
                    assert_eq!(
                        game.minion_is_airborne(&responder, &facts),
                        responder_airborne && region == Region::Surface
                    );
                }
            }
        }
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the single-action fixture and three execution modes are compared together"
)]
fn airborne_voidwalk_surface_to_void_action_matches_record_ignore_and_owned() {
    let manifest = crate::synthetic::synthetic_demo_manifest_json(904)
        .expect("synthetic Airborne Voidwalk manifest");
    let mut game =
        Game::from_manifest_json(&manifest).expect("Airborne Voidwalk transaction fixture");
    let north = seat_index(Seat::North);
    for player in &mut game.position.players {
        player.mulligan_complete = true;
    }

    let site_card = game.position.players[north].hand_atlas.remove(0);
    let site_cell = Cell::parse("C4").expect("site cell");
    game.position.sites[site_cell.index()] = Some(SitePosition {
        card: site_card,
        controller: Seat::North,
        last_flight_turn: None,
        warded: false,
    });

    let mut minion_card = game.position.players[north].hand_spellbook.remove(0);
    let minion_index = usize::from(minion_card.card_id.0);
    {
        let rules = Arc::get_mut(&mut game.rules).expect("fixture rules remain unique");
        let CardFacts::Minion(facts) = &mut rules.cards[minion_index].facts else {
            panic!("synthetic spellbook card is a minion");
        };
        facts.airborne = true;
        facts.voidwalk = true;
    }
    let minion_instance_id = minion_card.instance_id.clone();
    minion_card.enter_realm().expect("enter minion into realm");
    let mut unit = SummonPlacement {
        card: minion_card,
        controller: Seat::North,
        lance_count: 0,
        location: site_cell,
        occupied_cells: None,
        region: Region::Surface,
        stealthed: false,
        warded: false,
    }
    .into_unit();
    unit.summoning_sickness = false;
    game.position.units.push(unit);
    game.position.phase = Phase::Main;
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.turn_controller = Some(Seat::North);
    game.position.turn_number = 1;
    game.position.players[north].domain_established = true;

    let action = game
        .legal_actions()
        .expect("issued Airborne Voidwalk actions")
        .into_iter()
        .find(|action| {
            matches!(
                &action.descriptor,
                ActionDescriptor::MoveAndAttack {
                    from: Location { cell: from, region: Region::Surface },
                    path,
                    to: Location { cell: to, region: Region::Void },
                    unit_instance_id,
                } if *from == site_cell
                    && *to == Cell::parse("B3").unwrap()
                    && *unit_instance_id == minion_instance_id
                    && path.len() == 2
            )
        })
        .expect("Surface-diagonal to Void is engine-issued");
    let parent_position = game.position.clone();
    let parent_hash = game.state_hash().expect("parent hash");
    let parent_actions = game.legal_actions().expect("parent legal frontier");
    let parent_north_view = game.public_view(Seat::North).expect("North parent view");
    let parent_south_view = game.public_view(Seat::South).expect("South parent view");

    let mut recorded = game.clone();
    let (events, draws) = recorded
        .apply_action_recorded(&action)
        .expect("Record issued step");
    let mut ignored = game.clone();
    ignored.apply_action(&action).expect("Ignore issued step");
    let owned_root = game.clone();
    let owned = game
        .clone()
        .apply_action_owned(&action)
        .expect("owned issued step");

    assert!(
        events
            .iter()
            .any(|(kind, _)| kind == "move-and-attack-activated")
    );
    assert!(draws.is_empty());
    for actual in [&ignored, &owned] {
        assert_eq!(actual.position, recorded.position);
        assert_eq!(actual.state_hash().unwrap(), recorded.state_hash().unwrap());
        assert_eq!(
            actual.legal_actions().unwrap(),
            recorded.legal_actions().unwrap()
        );
        assert_eq!(
            actual.public_view(Seat::North).unwrap(),
            recorded.public_view(Seat::North).unwrap()
        );
        assert_eq!(
            actual.public_view(Seat::South).unwrap(),
            recorded.public_view(Seat::South).unwrap()
        );
    }
    let moved = recorded
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == minion_instance_id)
        .expect("same unit after step");
    assert_eq!(moved.location, Cell::parse("B3").unwrap());
    assert_eq!(moved.region, Region::Void);
    assert_eq!(moved.controller, Seat::North);
    assert!(moved.tapped);
    assert_eq!(owned_root.position, parent_position);
    assert_eq!(owned_root.state_hash().unwrap(), parent_hash);
    assert_eq!(owned_root.legal_actions().unwrap(), parent_actions);
    assert_eq!(
        owned_root.public_view(Seat::North).unwrap(),
        parent_north_view
    );
    assert_eq!(
        owned_root.public_view(Seat::South).unwrap(),
        parent_south_view
    );
}
