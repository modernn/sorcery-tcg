use super::*;
use crate::synthetic::synthetic_demo_manifest_json;

fn play_site_actions(game: &Game, card_instance_id: &IdentityHash) -> Vec<IssuedAction> {
    game.legal_actions()
        .expect("legal actions")
        .into_iter()
        .filter(|action| match &action.descriptor {
            ActionDescriptor::PlaySite {
                card_instance_id: candidate,
                ..
            } => *candidate == *card_instance_id,
            _ => false,
        })
        .collect()
}

pub fn rule_catalog_0701_zero_site_recovery_issues_nearest_cells_in_canonical_order() {
    let manifest = synthetic_demo_manifest_json(267).expect("synthetic manifest");
    let mut game = Game::from_manifest_json(&manifest).expect("valid game");
    let c3 = Cell::parse("C3").expect("C3");
    let c4 = Cell::parse("C4").expect("C4");
    let south_site = game.position.players[seat_index(Seat::South)]
        .hand_atlas
        .remove(0);
    game.position.sites[c3.index()] = Some(SitePosition {
        card: south_site,
        controller: Seat::South,
        last_flight_turn: None,
        warded: false,
    });
    game.position.rubble[c4.index()] = Some(
        identity_hash(&json!({ "fixture": "zero-site-recovery-rubble" })).expect("Rubble identity"),
    );
    let north = &mut game.position.players[seat_index(Seat::North)];
    north.avatar.location = c3;
    north.avatar.tapped = false;
    north.domain_established = true;
    let recovery_card = north.hand_atlas[0].instance_id.clone();
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.phase = Phase::Main;
    let recovery_actions = play_site_actions(&game, &recovery_card);
    assert_eq!(
        recovery_actions
            .iter()
            .map(|action| match action.descriptor {
                ActionDescriptor::PlaySite { cell, .. } => cell,
                _ => unreachable!("filtered PlaySite action"),
            })
            .collect::<Vec<_>>(),
        ["B3", "C2", "C4", "D3"].map(|cell| Cell::parse(cell).expect("valid cell"))
    );
    let mut forged = recovery_actions[0].clone();
    let ActionDescriptor::PlaySite { cell, .. } = &mut forged.descriptor else {
        unreachable!()
    };
    *cell = Cell::parse("A1").expect("A1");
    let before_forgery = game.authoritative_state();
    assert!(matches!(
        game.apply_action(&forged),
        Err(GameError::IllegalAction)
    ));
    assert_eq!(game.authoritative_state(), before_forgery);
}

pub fn rule_catalog_0702_zero_site_recovery_replaces_rubble_before_site_play() {
    let manifest = synthetic_demo_manifest_json(267).expect("synthetic manifest");
    let mut game = Game::from_manifest_json(&manifest).expect("valid game");
    let c3 = Cell::parse("C3").expect("C3");
    let c4 = Cell::parse("C4").expect("C4");
    let south_site = game.position.players[seat_index(Seat::South)]
        .hand_atlas
        .remove(0);
    game.position.sites[c3.index()] = Some(SitePosition {
        card: south_site,
        controller: Seat::South,
        last_flight_turn: None,
        warded: false,
    });
    game.position.rubble[c4.index()] = Some(
        identity_hash(&json!({ "fixture": "zero-site-recovery-rubble" })).expect("Rubble identity"),
    );
    let north = &mut game.position.players[seat_index(Seat::North)];
    north.avatar.location = c4;
    north.avatar.tapped = false;
    north.domain_established = true;
    let recovery_card = north.hand_atlas[0].instance_id.clone();
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.phase = Phase::Main;
    let replacement_actions = play_site_actions(&game, &recovery_card);
    assert_eq!(replacement_actions.len(), 1);
    let (outcomes, random_draws) = game
        .apply_action_recorded(&replacement_actions[0])
        .expect("issued Rubble replacement");
    assert!(random_draws.is_empty());
    assert_eq!(
        outcomes
            .iter()
            .map(|(event_type, _)| event_type.as_str())
            .collect::<Vec<_>>(),
        ["rubble-replaced", "site-played"]
    );
    assert!(game.position.rubble[c4.index()].is_none());
    assert!(game.position.sites[c4.index()].is_some());
}

use std::collections::{BTreeMap, BTreeSet};

use crate::synthetic::selfplay_manifest_with;

fn test_minion(
    card_id: CardId,
    instance_id: &str,
    controller: Seat,
    location: Cell,
    occupied_cells: Option<SquareArea>,
) -> UnitPosition {
    UnitPosition {
        rings_realm: false,
        card: CardInstance {
            realm_entry: 0,
            card_id,
            instance_id: IdentityHash::parse(instance_id).expect("fixture identity"),
            owner: controller,
            source: CardSource::Spellbook,
        },
        carried_lance_count: 0,
        controller,
        damage: 0,
        death_marked: false,
        disable_effects: Vec::new(),
        disabled_until_damaged: false,
        last_activated_turn: None,
        last_damaged_turn: None,
        last_dropped_artifacts_turn: None,
        last_interacted_turn: None,
        last_picked_up_artifacts_turn: None,
        location,
        occupied_cells,
        planar_gate_voidwalk: false,
        skips_next_untap: false,
        region: Region::Surface,
        stealthed: false,
        summoning_sickness: false,
        tapped: true,
        temporary_modifiers: TemporaryModifiers::new(),
        warded: false,
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one shared crater board keeps every distance, terrain, and status case visible together"
)]
fn craterize_fixture(protected: bool) -> (Game, BTreeMap<&'static str, IdentityHash>) {
    let manifest = selfplay_manifest_with(197, |manifest| {
        for ordinal in 1..=50 {
            manifest["cards"][format!("north-spell-{ordinal}")] = json!({
                "cardType": "magic",
                "damageUnitsAboveAndBelowTargetSiteByManhattanDistance": [10, 7, 4, 2, 1],
                "destroyTargetSite": true,
                "discardSiteAsAdditionalCost": true,
                "manaCost": 8,
                "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
            });
        }
        manifest["cards"]["south-site-1"]["elements"] = json!(["water"]);
        if protected {
            manifest["cards"]["south-site-1"]["cannotBeMovedDestroyedOrModified"] = json!(true);
        }
        for (ordinal, facts) in [
            (1, json!({ "burrowing": true, "submerge": true })),
            (2, json!({ "burrowing": true })),
            (3, json!({})),
            (4, json!({ "stealth": true })),
            (5, json!({ "ward": true })),
            (6, json!({ "occupiesSquareArea": 2 })),
            (7, json!({ "voidwalk": true })),
        ] {
            let card = &mut manifest["cards"][format!("south-spell-{ordinal}")];
            card["defense"] = json!(40);
            card["manaCost"] = json!(0);
            for (field, value) in facts.as_object().expect("fixture minion facts") {
                card[field.as_str()] = value.clone();
            }
        }
    });
    let mut game = Game::from_manifest_json(&manifest).expect("valid Craterize manifest");
    let card_id = |name: &str| {
        CardId(
            u16::try_from(
                game.rules
                    .cards
                    .iter()
                    .position(|card| card.id == name)
                    .expect("fixture card"),
            )
            .expect("fixture card index"),
        )
    };
    let north_land = card_id("north-site-1");
    let south_land = card_id("south-site-2");
    let water = card_id("south-site-1");
    let minions: [CardId; 7] =
        std::array::from_fn(|index| card_id(&format!("south-spell-{}", index + 1)));

    game.position.sites = std::array::from_fn(|_| None);
    game.position.rubble = std::array::from_fn(|_| None);
    for (cell, card, owner) in [
        ("B1", south_land, Seat::South),
        ("B2", south_land, Seat::South),
        ("C1", south_land, Seat::South),
        ("C2", water, Seat::South),
        ("C3", south_land, Seat::South),
        ("C4", north_land, Seat::North),
        ("D3", south_land, Seat::South),
        ("D4", north_land, Seat::North),
        ("E3", south_land, Seat::South),
        ("E4", south_land, Seat::South),
    ] {
        let cell = Cell::parse(cell).expect("fixture cell");
        game.position.sites[cell.index()] = Some(SitePosition {
            card: CardInstance {
                realm_entry: 0,
                card_id: card,
                instance_id: identity_hash(&json!({ "cell": cell, "fixture": "craterize-site" }))
                    .expect("fixture site identity"),
                owner,
                source: CardSource::Atlas,
            },
            controller: owner,
            last_flight_turn: None,
            warded: false,
        });
    }

    let mut identities = BTreeMap::new();
    game.position.units = Vec::new();
    for (name, index, cell, region) in [
        ("center", 0, "C2", Region::Underwater),
        ("seven", 1, "C3", Region::Underground),
        ("four", 2, "D3", Region::Surface),
        ("two", 3, "E3", Region::Surface),
        ("one", 4, "E4", Region::Surface),
        ("oversized", 5, "B1", Region::Surface),
        ("void", 6, "A4", Region::Void),
    ] {
        let instance_id = identity_hash(&json!({ "fixture": name, "kind": "craterize-minion" }))
            .expect("fixture minion identity");
        let mut unit = test_minion(
            minions[index],
            instance_id.as_str(),
            Seat::South,
            Cell::parse(cell).expect("fixture cell"),
            (name == "oversized").then_some(Cell::SQUARE_AREAS[3]),
        );
        unit.region = region;
        unit.stealthed = name == "two";
        unit.warded = name == "one";
        game.position.units.push(unit);
        identities.insert(name, instance_id);
    }

    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.phase = Phase::Main;
    game.position.players[seat_index(Seat::South)]
        .avatar
        .location = Cell::parse("C3").expect("C3");
    let north = &mut game.position.players[seat_index(Seat::North)];
    north.avatar.location = Cell::parse("C4").expect("C4");
    north.domain_established = true;
    north.mana = 8;
    (game, identities)
}

fn craterize_casts(game: &Game, card_instance_id: &IdentityHash) -> Vec<IssuedAction> {
    game.legal_actions()
        .expect("Craterize actions")
        .into_iter()
        .filter(|action| match &action.descriptor {
            ActionDescriptor::CastMagic {
                card_instance_id: candidate,
                ..
            } => *candidate == *card_instance_id,
            _ => false,
        })
        .collect()
}

struct RaiseDeadFixture {
    game: Game,
    north_corpse: IdentityHash,
    raise_dead: IdentityHash,
    south_corpse: IdentityHash,
}

fn raise_dead_fixture(oversized: bool) -> RaiseDeadFixture {
    let manifest = selfplay_manifest_with(198, |manifest| {
        manifest["cards"]["north-spell-1"] = json!({
            "cardType": "magic",
            "manaCost": 0,
            "summonRandomMinionFromAnyCemetery": true,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
        // The corpse is unaffordable and off-threshold, so only a free placement can raise it.
        let corpse = &mut manifest["cards"]["south-spell-1"];
        corpse["defense"] = json!(3);
        corpse["manaCost"] = json!(9);
        corpse["thresholds"] = json!({ "air": 0, "earth": 0, "fire": 0, "water": 4 });
        // An oversized footprint cannot also carry a Genesis, so the branches split here.
        if oversized {
            corpse["occupiesSquareArea"] = json!(2);
        } else {
            corpse["genesisLoseControllerLife"] = json!(2);
        }
    });
    let mut game = Game::from_manifest_json(&manifest).expect("valid Raise Dead manifest");
    let card_id = |name: &str| {
        CardId(
            u16::try_from(
                game.rules
                    .cards
                    .iter()
                    .position(|card| card.id == name)
                    .expect("fixture card"),
            )
            .expect("fixture card index"),
        )
    };
    let instance = |card_id: CardId, owner: Seat, source: CardSource, ordinal: usize| {
        card_instance(&game.rules, card_id, owner, source, ordinal).expect("fixture instance")
    };
    let raise_dead = instance(
        card_id("north-spell-1"),
        Seat::North,
        CardSource::Spellbook,
        500,
    );
    let south_corpse = instance(
        card_id("south-spell-1"),
        Seat::South,
        CardSource::Spellbook,
        501,
    );
    let north_corpse = instance(
        card_id("north-spell-2"),
        Seat::North,
        CardSource::Spellbook,
        502,
    );
    let sites = [
        (
            Cell::parse("C4").expect("C4"),
            Seat::North,
            instance(card_id("north-site-1"), Seat::North, CardSource::Atlas, 503),
        ),
        (
            Cell::parse("C1").expect("C1"),
            Seat::South,
            instance(card_id("south-site-1"), Seat::South, CardSource::Atlas, 504),
        ),
    ];

    game.position.sites = std::array::from_fn(|_| None);
    game.position.rubble = std::array::from_fn(|_| None);
    for (cell, controller, card) in sites {
        game.position.sites[cell.index()] = Some(SitePosition {
            card,
            controller,
            last_flight_turn: None,
            warded: false,
        });
    }
    game.position.units = Vec::new();
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.phase = Phase::Main;
    let south = &mut game.position.players[seat_index(Seat::South)];
    south.avatar.location = Cell::parse("C1").expect("C1");
    south.cemetery = vec![south_corpse.clone()];
    let north = &mut game.position.players[seat_index(Seat::North)];
    north.avatar.location = Cell::parse("C4").expect("C4");
    north.cemetery = vec![north_corpse.clone()];
    north.domain_established = true;
    north.hand_spellbook = vec![raise_dead.clone()];
    north.mana = 3;
    RaiseDeadFixture {
        game,
        north_corpse: north_corpse.instance_id,
        raise_dead: raise_dead.instance_id,
        south_corpse: south_corpse.instance_id,
    }
}

fn only_action(
    actions: &[IssuedAction],
    matches: impl Fn(&ActionDescriptor) -> bool,
) -> &IssuedAction {
    let mut found = actions.iter().filter(|action| matches(&action.descriptor));
    let action = found.next().expect("expected one issued action");
    assert!(found.next().is_none(), "expected exactly one issued action");
    action
}

fn raise_dead_cast(game: &Game) -> IssuedAction {
    only_action(
        &game.legal_actions().expect("Raise Dead actions"),
        |descriptor| matches!(descriptor, ActionDescriptor::CastMagic { .. }),
    )
    .clone()
}

fn event_types(events: &[(String, Value)]) -> Vec<&str> {
    events
        .iter()
        .map(|(event_type, _)| event_type.as_str())
        .collect()
}

#[expect(
    clippy::too_many_lines,
    reason = "one direct land proof keeps protected, existing Rubble, and land-region Sinkhole branches together"
)]
pub fn rule_catalog_0703_sinkhole_preserves_protected_rubble_and_relative_subsurface() {
    let admitted = selfplay_manifest_with(244, |manifest| {
        manifest["cards"]["north-site-1"]["sacrificeToDestroyNearbySite"] = json!(true);
        manifest["cards"]["north-site-2"]["cannotBeMovedDestroyedOrModified"] = json!(true);
    });
    Game::from_manifest_json(&admitted)
        .expect("valid Sinkhole manifest")
        .ensure_selfplay_supported()
        .expect("Sinkhole source and protection facts are self-play safe");

    let manifest = selfplay_manifest_with(244, |manifest| {
        manifest["cards"]["north-site-1"]["sacrificeToDestroyNearbySite"] = json!(true);
        manifest["cards"]["north-site-2"]["cannotBeMovedDestroyedOrModified"] = json!(true);
        manifest["cards"]["south-spell-1"]["burrowing"] = json!(true);
        manifest["cards"]["south-spell-1"]["manaCost"] = json!(0);
        manifest["cards"]["south-spell-1"]["thresholds"] =
            json!({ "air": 0, "earth": 0, "fire": 0, "water": 0 });
    });
    let mut base = Game::from_manifest_json(&manifest).expect("valid terrain fixture");
    let card_id = |name: &str| {
        CardId(
            u16::try_from(
                base.rules
                    .cards
                    .iter()
                    .position(|card| card.id == name)
                    .expect("fixture card"),
            )
            .expect("fixture card index"),
        )
    };
    let source_id =
        identity_hash(&json!({ "fixture": "sinkhole-source" })).expect("source identity");
    let protected_id =
        identity_hash(&json!({ "fixture": "sinkhole-protected" })).expect("protected identity");
    let land_id = identity_hash(&json!({ "fixture": "sinkhole-land" })).expect("land identity");
    let source = SitePosition {
        card: CardInstance {
            realm_entry: 0,
            card_id: card_id("north-site-1"),
            instance_id: source_id.clone(),
            owner: Seat::North,
            source: CardSource::Atlas,
        },
        controller: Seat::North,
        last_flight_turn: None,
        warded: false,
    };
    let protected = SitePosition {
        card: CardInstance {
            realm_entry: 0,
            card_id: card_id("north-site-2"),
            instance_id: protected_id.clone(),
            owner: Seat::North,
            source: CardSource::Atlas,
        },
        controller: Seat::North,
        last_flight_turn: None,
        warded: false,
    };
    let land = SitePosition {
        card: CardInstance {
            realm_entry: 0,
            card_id: card_id("south-site-1"),
            instance_id: land_id.clone(),
            owner: Seat::South,
            source: CardSource::Atlas,
        },
        controller: Seat::South,
        last_flight_turn: None,
        warded: false,
    };
    let c2 = Cell::parse("C2").expect("C2");
    let c3 = Cell::parse("C3").expect("C3");
    let c4 = Cell::parse("C4").expect("C4");
    base.position.sites = std::array::from_fn(|_| None);
    base.position.rubble = std::array::from_fn(|_| None);
    base.position.sites[c2.index()] = Some(land);
    base.position.sites[c3.index()] = Some(source);
    base.position.sites[c4.index()] = Some(protected.clone());
    let burrower_id = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let mut burrower = test_minion(card_id("south-spell-1"), burrower_id, Seat::South, c2, None);
    burrower.region = Region::Underground;
    base.position.units = vec![burrower];
    base.position.active_seat = Seat::North;
    base.position.decision_seat = Seat::North;
    base.position.phase = Phase::Main;
    base.position.players[seat_index(Seat::North)].domain_established = true;

    let source_actions = base
        .legal_actions()
        .expect("site destruction actions")
        .into_iter()
        .filter(|action| {
            matches!(
                &action.descriptor,
                ActionDescriptor::ActivateSiteDestruction {
                    source_site_instance_id,
                    ..
                } if *source_site_instance_id == source_id
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        source_actions
            .iter()
            .map(|action| match action.descriptor {
                ActionDescriptor::ActivateSiteDestruction { target_cell, .. } => target_cell,
                _ => unreachable!("filtered site destruction"),
            })
            .collect::<Vec<_>>(),
        [c2, c3, c4]
    );

    let mut protected_branch = base.clone();
    let protected_action = source_actions
        .iter()
        .find(|action| {
            matches!(
                action.descriptor,
                ActionDescriptor::ActivateSiteDestruction { target_cell, .. } if target_cell == c4
            )
        })
        .expect("protected target action");
    let (protected_events, protected_random) = protected_branch
        .apply_action_recorded(protected_action)
        .expect("protected target activation");
    assert!(protected_random.is_empty());
    assert_eq!(
        protected_events
            .iter()
            .map(|(event_type, _)| event_type.as_str())
            .collect::<Vec<_>>(),
        [
            "site-sacrificed",
            "site-destruction-prevented",
            "rubble-created",
        ]
    );
    assert_eq!(
        protected_branch.position.sites[c4.index()],
        Some(protected.clone())
    );
    assert!(protected_branch.position.sites[c3.index()].is_none());

    let mut rubble_branch = base.clone();
    rubble_branch.position.units.clear();
    rubble_branch.position.sites[c2.index()] = None;
    let existing_rubble =
        identity_hash(&json!({ "fixture": "existing-rubble" })).expect("Rubble identity");
    rubble_branch.position.rubble[c2.index()] = Some(existing_rubble.clone());
    let rubble_action = rubble_branch
        .legal_actions()
        .expect("Rubble target actions")
        .into_iter()
        .find(|action| {
            matches!(
                &action.descriptor,
                ActionDescriptor::ActivateSiteDestruction {
                    source_site_instance_id,
                    target_cell,
                    ..
                } if *source_site_instance_id == source_id && *target_cell == c2
            )
        })
        .expect("existing Rubble target");
    let (rubble_events, _) = rubble_branch
        .apply_action_recorded(&rubble_action)
        .expect("Rubble target activation");
    assert_eq!(
        rubble_branch.position.rubble[c2.index()],
        Some(existing_rubble)
    );
    assert_eq!(
        rubble_events
            .iter()
            .map(|(event_type, _)| event_type.as_str())
            .collect::<Vec<_>>(),
        ["site-sacrificed", "site-destroyed", "rubble-created"]
    );
    assert!(rubble_events[1].1.get("owner").is_none());

    let mut destroyed = base;
    let land_action = source_actions
        .iter()
        .find(|action| {
            matches!(
                action.descriptor,
                ActionDescriptor::ActivateSiteDestruction { target_cell, .. } if target_cell == c2
            )
        })
        .expect("land target action");
    let (events, random_draws) = destroyed
        .apply_action_recorded(land_action)
        .expect("land target activation");
    assert!(random_draws.is_empty());
    let event_types = events
        .iter()
        .map(|(event_type, _)| event_type.as_str())
        .collect::<Vec<_>>();
    assert_eq!(&event_types[..2], ["site-sacrificed", "site-destroyed"]);
    assert_eq!(
        &event_types[event_types.len() - 2..],
        ["rubble-created", "rubble-created"]
    );
    assert_eq!(
        destroyed
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id.as_str() == burrower_id)
            .expect("land Burrowing occupant")
            .region,
        Region::Underground
    );
    assert_eq!(
        destroyed.position.players[seat_index(Seat::South)].cemetery[0].instance_id,
        land_id
    );
    assert!(destroyed.position.sites[c2.index()].is_none());
    assert!(destroyed.position.sites[c3.index()].is_none());
    assert_eq!(destroyed.position.sites[c4.index()], Some(protected));
}

#[expect(
    clippy::too_many_lines,
    reason = "one direct Water proof keeps drowned, Burrowing, Artifact, and terminal Atlas Sinkhole branches together"
)]
pub fn rule_catalog_0704_sinkhole_preserves_subsurface_on_water_destruction() {
    let manifest = selfplay_manifest_with(244, |manifest| {
        manifest["cards"]["north-site-1"]["sacrificeToDestroyNearbySite"] = json!(true);
        manifest["cards"]["south-site-1"]["elements"] = json!(["water"]);
        for ordinal in [1, 2] {
            manifest["cards"][format!("south-spell-{ordinal}")]["manaCost"] = json!(0);
            manifest["cards"][format!("south-spell-{ordinal}")]["submerge"] = json!(true);
            manifest["cards"][format!("south-spell-{ordinal}")]["thresholds"] =
                json!({ "air": 0, "earth": 0, "fire": 0, "water": 0 });
        }
        manifest["cards"]["south-spell-2"]["burrowing"] = json!(true);
        manifest["cards"]["south-spell-1"]["deathriteDrawSite"] = json!(true);
        manifest["cards"]["south-spell-3"] = json!({
            "cardType": "artifact",
            "grantsBearerPower": 2,
            "manaCost": 0,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
    });
    let mut base = Game::from_manifest_json(&manifest).expect("valid Water Sinkhole fixture");
    let card_id = |name: &str| {
        CardId(
            u16::try_from(
                base.rules
                    .cards
                    .iter()
                    .position(|card| card.id == name)
                    .expect("fixture card"),
            )
            .expect("fixture card index"),
        )
    };
    let source_id =
        identity_hash(&json!({ "fixture": "sinkhole-water-source" })).expect("source identity");
    let water_id = identity_hash(&json!({ "fixture": "sinkhole-water" })).expect("water identity");
    let source = SitePosition {
        card: CardInstance {
            realm_entry: 0,
            card_id: card_id("north-site-1"),
            instance_id: source_id.clone(),
            owner: Seat::North,
            source: CardSource::Atlas,
        },
        controller: Seat::North,
        last_flight_turn: None,
        warded: false,
    };
    let water = SitePosition {
        card: CardInstance {
            realm_entry: 0,
            card_id: card_id("south-site-1"),
            instance_id: water_id.clone(),
            owner: Seat::South,
            source: CardSource::Atlas,
        },
        controller: Seat::South,
        last_flight_turn: None,
        warded: false,
    };
    let c2 = Cell::parse("C2").expect("C2");
    let c3 = Cell::parse("C3").expect("C3");
    base.position.sites = std::array::from_fn(|_| None);
    base.position.rubble = std::array::from_fn(|_| None);
    base.position.sites[c2.index()] = Some(water);
    base.position.sites[c3.index()] = Some(source);
    let drowned_id = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let survivor_id = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let artifact_id = IdentityHash::parse(
        "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
    )
    .expect("artifact identity");
    let mut drowned = test_minion(card_id("south-spell-1"), drowned_id, Seat::South, c2, None);
    drowned.region = Region::Underwater;
    let mut survivor = test_minion(card_id("south-spell-2"), survivor_id, Seat::South, c2, None);
    survivor.region = Region::Underwater;
    base.position.units = vec![drowned, survivor];
    base.position.artifacts = vec![ArtifactPosition {
        card: CardInstance {
            realm_entry: 0,
            card_id: card_id("south-spell-3"),
            instance_id: artifact_id.clone(),
            owner: Seat::South,
            source: CardSource::Spellbook,
        },
        placement: ArtifactPlacement::Loose {
            location: c2,
            region: Region::Underwater,
        },
    }];
    base.position.active_seat = Seat::North;
    base.position.decision_seat = Seat::North;
    base.position.phase = Phase::Main;
    base.position.players[seat_index(Seat::North)].domain_established = true;

    // An untapped Avatar over the void must play a site under itself first (Codex af65379e).
    for player in &mut base.position.players {
        player.avatar.tapped = true;
    }
    let water_action = base
        .legal_actions()
        .expect("Water site destruction actions")
        .into_iter()
        .find(|action| {
            matches!(
                &action.descriptor,
                ActionDescriptor::ActivateSiteDestruction {
                    source_site_instance_id,
                    target_cell,
                    ..
                } if *source_site_instance_id == source_id && *target_cell == c2
            )
        })
        .expect("Water target action");

    let mut terminal_branch = base.clone();
    terminal_branch.position.players[seat_index(Seat::South)]
        .atlas
        .clear();
    let terminal_before = terminal_branch.position.clone();
    assert!(matches!(
        terminal_branch.apply_action_recorded(&water_action),
        Err(GameError::UnsupportedMechanic(ref reason))
            if reason == "terminal site destruction has an unowned local tail"
    ));
    assert_eq!(terminal_branch.position, terminal_before);

    let mut destroyed = base;
    let (events, random_draws) = destroyed
        .apply_action_recorded(&water_action)
        .expect("Water target activation");
    assert!(random_draws.is_empty());
    let event_types = events
        .iter()
        .map(|(event_type, _)| event_type.as_str())
        .collect::<Vec<_>>();
    assert_eq!(&event_types[..2], ["site-sacrificed", "site-destroyed"]);
    assert_eq!(
        &event_types[event_types.len() - 2..],
        ["rubble-created", "rubble-created"]
    );
    assert!(event_types.contains(&"minion-died"));
    assert!(
        !destroyed
            .position
            .units
            .iter()
            .any(|unit| unit.card.instance_id.as_str() == drowned_id)
    );
    assert_eq!(
        destroyed
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id.as_str() == survivor_id)
            .expect("Burrowing survivor")
            .region,
        Region::Underground
    );
    assert_eq!(
        destroyed
            .position
            .artifacts
            .iter()
            .find(|artifact| artifact.card.instance_id == artifact_id)
            .expect("loose Artifact")
            .placement,
        ArtifactPlacement::Loose {
            location: c2,
            region: Region::Underground,
        }
    );
    let south_cemetery = &destroyed.position.players[seat_index(Seat::South)].cemetery;
    assert_eq!(south_cemetery[0].instance_id.as_str(), drowned_id);
    assert_eq!(south_cemetery[1].instance_id, water_id);
    assert!(destroyed.position.sites[c2.index()].is_none());
    assert!(destroyed.position.sites[c3.index()].is_none());
}

#[expect(
    clippy::too_many_lines,
    reason = "one direct crater proof keeps the discard payment, unprotected destroy, and Manhattan grid together"
)]
pub fn rule_catalog_0705_craterize_discards_destroy_target_and_applies_damage_grid() {
    let (base, identities) = craterize_fixture(false);
    let c2 = Cell::parse("C2").expect("C2");
    let craterize = base.position.players[seat_index(Seat::North)].hand_spellbook[0]
        .instance_id
        .clone();
    let target_site_instance_id = base.position.sites[c2.index()]
        .as_ref()
        .expect("Water target site")
        .card
        .instance_id
        .clone();
    let discard_count = base.position.players[seat_index(Seat::North)]
        .hand_atlas
        .len();
    assert!(discard_count > 1);

    let casts = craterize_casts(&base, &craterize);
    let target_cells = casts
        .iter()
        .filter_map(|action| match &action.descriptor {
            ActionDescriptor::CastMagic {
                target_location, ..
            } => target_location.map(|location| location.cell),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    assert_eq!(target_cells.len(), 10);
    let target_casts: Vec<_> = casts
        .iter()
        .filter(|action| {
            matches!(
                &action.descriptor,
                ActionDescriptor::CastMagic {
                    target_site_instance_id: Some(site),
                    ..
                } if *site == target_site_instance_id
            )
        })
        .collect();
    assert_eq!(target_casts.len(), discard_count);
    let cast = target_casts[0].clone();
    let ActionDescriptor::CastMagic {
        discard_site_instance_id: Some(discarded_site_instance_id),
        ..
    } = &cast.descriptor
    else {
        unreachable!("Craterize issues its discard cost");
    };
    let discarded_site_instance_id = discarded_site_instance_id.clone();

    let mut destroyed = base.clone();
    let (events, random_draws) = destroyed
        .apply_action_recorded(&cast)
        .expect("Craterize cast");
    assert!(random_draws.is_empty());
    let event_types: Vec<_> = events
        .iter()
        .map(|(event_type, _)| event_type.as_str())
        .collect();
    assert_eq!(
        &event_types[..3],
        ["card-discarded", "magic-cast", "site-destroyed"]
    );
    assert!(event_types.contains(&"rubble-created"));
    assert_eq!(event_types.last(), Some(&"magic-resolved"));
    assert_eq!(events[0].1["zone"], json!("atlas"));
    assert_eq!(
        events[0].1["instanceId"],
        json!(discarded_site_instance_id.as_str())
    );
    assert_eq!(
        events[1].1["discardSiteInstanceId"],
        json!(discarded_site_instance_id.as_str())
    );

    let allocated: BTreeMap<&str, u64> = events
        .iter()
        .filter(|(event_type, _)| event_type == "magic-damage-allocated")
        .map(|(_, payload)| {
            (
                payload["targetInstanceId"]
                    .as_str()
                    .expect("allocated target"),
                payload["amount"].as_u64().expect("allocated amount"),
            )
        })
        .collect();
    assert_eq!(
        ["center", "seven", "four", "two", "one", "oversized", "void",]
            .map(|name| allocated.get(identities[name].as_str()).copied()),
        [Some(10), Some(7), Some(4), Some(2), Some(1), Some(28), None,]
    );

    let settled = |name: &str| {
        destroyed
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == identities[name])
            .map(|unit| (unit.damage, unit.region, unit.stealthed, unit.warded))
    };
    assert_eq!(
        ["center", "seven", "four", "two", "one", "oversized", "void"].map(settled),
        [
            // The drained Water layer drops the submerged minion into its Burrowing layer.
            Some((10, Region::Underground, false, false)),
            Some((7, Region::Underground, false, false)),
            Some((4, Region::Surface, false, false)),
            Some((2, Region::Surface, true, false)),
            // A Ward absorbs the grid damage outright and breaks.
            Some((0, Region::Surface, false, false)),
            Some((28, Region::Surface, false, false)),
            Some((0, Region::Void, false, false)),
        ]
    );
    assert_eq!(
        (
            destroyed.position.players[seat_index(Seat::North)]
                .avatar
                .life,
            destroyed.position.players[seat_index(Seat::South)]
                .avatar
                .life,
            destroyed.position.players[seat_index(Seat::North)].mana,
        ),
        (16, 13, 0)
    );

    let north_cemetery = &destroyed.position.players[seat_index(Seat::North)].cemetery;
    assert!(
        north_cemetery
            .iter()
            .any(|card| card.instance_id == craterize)
    );
    assert!(
        north_cemetery
            .iter()
            .any(|card| card.instance_id == discarded_site_instance_id)
    );
    assert!(
        !destroyed.position.players[seat_index(Seat::North)]
            .hand_atlas
            .iter()
            .any(|card| card.instance_id == discarded_site_instance_id)
    );
    assert!(
        destroyed.position.players[seat_index(Seat::South)]
            .cemetery
            .iter()
            .any(|card| card.instance_id == target_site_instance_id)
    );
    assert!(destroyed.position.sites[c2.index()].is_none());
    assert_eq!(
        destroyed.position.rubble[c2.index()],
        Some(
            identity_hash(&json!({
                "cell": c2,
                "destroyedSiteInstanceId": target_site_instance_id,
                "kind": "rubble",
                "sourceInstanceId": craterize,
            }))
            .expect("deterministic Rubble identity")
        )
    );

    let mut repeated = base;
    let (repeated_events, repeated_random) = repeated
        .apply_action_recorded(&cast)
        .expect("repeated Craterize cast");
    assert_eq!(repeated_events, events);
    assert!(repeated_random.is_empty());
    assert_eq!(repeated.position, destroyed.position);
}

pub fn rule_catalog_0706_craterize_enforces_discard_cost_and_still_damages_protected_sites() {
    let (base, _) = craterize_fixture(false);
    let c2 = Cell::parse("C2").expect("C2");
    let craterize = base.position.players[seat_index(Seat::North)].hand_spellbook[0]
        .instance_id
        .clone();
    let target_site_instance_id = base.position.sites[c2.index()]
        .as_ref()
        .expect("Water target site")
        .card
        .instance_id
        .clone();

    // The additional cost is mandatory, so an empty Atlas hand offers no cast at all.
    let mut costless = base.clone();
    costless.position.players[seat_index(Seat::North)]
        .hand_atlas
        .clear();
    assert!(craterize_casts(&costless, &craterize).is_empty());

    let cast = craterize_casts(&base, &craterize)
        .into_iter()
        .find(|action| {
            matches!(
                &action.descriptor,
                ActionDescriptor::CastMagic {
                    target_site_instance_id: Some(site),
                    ..
                } if *site == target_site_instance_id
            )
        })
        .expect("Craterize cast with Atlas discard");

    // Only an Atlas card in hand pays the cost; the target site itself is not a legal payment.
    let mut forged = cast.clone();
    let ActionDescriptor::CastMagic {
        discard_site_instance_id,
        ..
    } = &mut forged.descriptor
    else {
        unreachable!("filtered Craterize cast");
    };
    *discard_site_instance_id = Some(target_site_instance_id.clone());
    let mut forgery = base;
    let before_forgery = forgery.authoritative_state();
    assert!(matches!(
        forgery.apply_action(&forged),
        Err(GameError::IllegalAction)
    ));
    assert_eq!(forgery.authoritative_state(), before_forgery);

    let (protected_base, protected_identities) = craterize_fixture(true);
    let protected_site = protected_base.position.sites[c2.index()].clone();
    let protected_spell = protected_base.position.players[seat_index(Seat::North)].hand_spellbook
        [0]
    .instance_id
    .clone();
    let protected_cast = craterize_casts(&protected_base, &protected_spell)
        .into_iter()
        .find(|action| {
            matches!(
                &action.descriptor,
                ActionDescriptor::CastMagic { target_location: Some(location), .. }
                    if location.cell == c2
            )
        })
        .expect("protected Craterize cast");
    let mut protected = protected_base;
    let (protected_events, protected_random) = protected
        .apply_action_recorded(&protected_cast)
        .expect("protected Craterize cast");
    assert!(protected_random.is_empty());
    let protected_types: Vec<_> = protected_events
        .iter()
        .map(|(event_type, _)| event_type.as_str())
        .collect();
    assert!(protected_types.contains(&"site-destruction-prevented"));
    assert!(protected_types.contains(&"magic-damage-allocated"));
    assert!(!protected_types.contains(&"rubble-created"));
    assert!(!protected_types.contains(&"site-destroyed"));
    assert_eq!(protected.position.sites[c2.index()], protected_site);
    let protected_center = protected
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == protected_identities["center"])
        .expect("protected crater centre");
    assert_eq!(
        (protected_center.damage, protected_center.region),
        (10, Region::Underwater)
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "one direct Raise Dead proof keeps the empty pool and free summon branches together"
)]
pub fn rule_catalog_0707_raise_dead_selects_random_cemetery_minion_before_free_placement() {
    let base = raise_dead_fixture(false);
    let c1 = Cell::parse("C1").expect("C1");
    let c4 = Cell::parse("C4").expect("C4");

    // An empty cemetery pool resolves the Magic outright and never touches the PRNG.
    let mut empty = base.game.clone();
    empty.position.players[seat_index(Seat::North)].cemetery = Vec::new();
    empty.position.players[seat_index(Seat::South)].cemetery = Vec::new();
    let empty_cast = raise_dead_cast(&empty);
    let (empty_events, empty_random) = empty
        .apply_action_recorded(&empty_cast)
        .expect("empty cemetery Raise Dead cast");
    assert_eq!(event_types(&empty_events), ["magic-cast", "magic-resolved"]);
    assert!(empty_random.is_empty());
    assert_eq!(empty.position.phase, Phase::Main);
    assert!(empty.position.pending_cemetery_summon.is_none());

    // Both cemeteries feed one public draw over the shared candidate pool.
    let mut both = base.game.clone();
    let both_cast = raise_dead_cast(&both);
    let (both_events, both_random) = both
        .apply_action_recorded(&both_cast)
        .expect("two candidate Raise Dead cast");
    assert_eq!(
        event_types(&both_events),
        ["magic-cast", "dead-minion-selected"]
    );
    assert_eq!(both_random.len(), 1);
    assert_eq!(both_random[0].purpose, "magic_random_dead_minion");
    assert_eq!(both_random[0].domain.kind, "dead_minion_instance_candidate");
    assert_eq!(both_random[0].domain.exclusive_maximum, 2);
    assert_eq!(both.position.phase, Phase::CemeterySummon);
    let selected = both_events[1].1["instanceId"]
        .as_str()
        .expect("selected corpse")
        .to_owned();
    assert!(
        selected == base.north_corpse.as_str() || selected == base.south_corpse.as_str(),
        "the draw stays inside the cemetery pool"
    );
    // Selection alone moves nothing: both corpses wait in their cemeteries.
    assert_eq!(
        both.position.players[seat_index(Seat::North)]
            .cemetery
            .len(),
        2,
    );
    assert_eq!(
        both.position.players[seat_index(Seat::South)]
            .cemetery
            .len(),
        1,
    );

    // One candidate proves the placement itself: free, anywhere, and enemy owned.
    let mut game = base.game.clone();
    game.position.players[seat_index(Seat::North)].cemetery = Vec::new();
    let cast = raise_dead_cast(&game);
    let (cast_events, cast_random) = game
        .apply_action_recorded(&cast)
        .expect("single candidate Raise Dead cast");
    assert_eq!(
        event_types(&cast_events),
        ["magic-cast", "dead-minion-selected"]
    );
    assert_eq!(cast_random.len(), 1);
    assert_eq!(cast_random[0].domain.exclusive_maximum, 1);
    assert_eq!(
        cast_events[1].1,
        json!({
            "cardId": "south-spell-1",
            "instanceId": base.south_corpse,
            "owner": "south",
            "seat": "north",
            "sourceInstanceId": base.raise_dead,
        })
    );
    assert_eq!(game.position.phase, Phase::CemeterySummon);
    assert_eq!(
        game.authoritative_state()["pendingCemeterySummon"],
        json!({
            "cardInstanceId": base.south_corpse,
            "cardOwner": "south",
            "casterInstanceId": game.position.players[seat_index(Seat::North)]
                .avatar
                .card
                .instance_id,
            "seat": "north",
            "sourceMagicInstanceId": base.raise_dead,
        })
    );

    let placements = game.legal_actions().expect("free placement actions");
    assert!(!placements.is_empty());
    assert!(placements.iter().all(|action| matches!(
        &action.descriptor,
        ActionDescriptor::SummonMinion {
            card_instance_id,
            mana_cost: 0,
            payment_mode: None,
            sacrificed_minion_instance_ids: None,
            ..
        } if *card_instance_id == base.south_corpse
    )));
    let cells: BTreeSet<_> = placements
        .iter()
        .filter_map(|action| match &action.descriptor {
            ActionDescriptor::SummonMinion { cell, .. } => Some(*cell),
            _ => None,
        })
        .collect();
    assert_eq!(cells, BTreeSet::from([c1, c4]));

    // Only engine-issued cells place the corpse; an empty cell is not a legal destination.
    let placement = only_action(&placements, |descriptor| {
            matches!(descriptor, ActionDescriptor::SummonMinion { cell, .. } if *cell == c1)
        })
        .clone();
    let mut forged = placement.clone();
    let ActionDescriptor::SummonMinion { cell, .. } = &mut forged.descriptor else {
        unreachable!("filtered free placement");
    };
    *cell = Cell::parse("A1").expect("A1");
    let mut forgery = game.clone();
    let before_forgery = forgery.authoritative_state();
    assert!(matches!(
        forgery.apply_action(&forged),
        Err(GameError::IllegalAction)
    ));
    assert_eq!(forgery.authoritative_state(), before_forgery);

    let mut placed = game.clone();
    let (placed_events, placed_random) = placed
        .apply_action_recorded(&placement)
        .expect("free cemetery placement");
    assert!(placed_random.is_empty());
    assert_eq!(
        event_types(&placed_events),
        ["minion-summoned", "avatar-life-lost", "magic-resolved"]
    );
    assert_eq!(placed_events[0].1["manaPaid"], json!(0));
    assert_eq!(placed_events[0].1["owner"], json!("south"));
    assert_eq!(
        placed_events[0].1["sourceInstanceId"],
        json!(base.raise_dead.as_str())
    );
    assert_eq!(
        placed_events[2].1["instanceId"],
        json!(base.raise_dead.as_str())
    );
    let raised = placed
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == base.south_corpse)
        .expect("raised minion");
    assert_eq!(
        (
            raised.card.owner,
            raised.controller,
            raised.location,
            raised.region,
            raised.summoning_sickness,
        ),
        (Seat::South, Seat::North, c1, Region::Surface, true)
    );
    assert_eq!(placed.position.phase, Phase::Main);
    assert!(placed.position.pending_cemetery_summon.is_none());
    assert!(
        placed
            .authoritative_state()
            .get("pendingCemeterySummon")
            .is_none()
    );
    // The Genesis bills the raising controller, and the nine-mana corpse still costs nothing.
    assert_eq!(
        (
            placed.position.players[seat_index(Seat::North)].avatar.life,
            placed.position.players[seat_index(Seat::North)].mana,
        ),
        (18, 3)
    );
    assert!(
        placed.position.players[seat_index(Seat::South)]
            .cemetery
            .is_empty()
    );

    let mut repeated = game;
    let (repeated_events, repeated_random) = repeated
        .apply_action_recorded(&placement)
        .expect("repeated free cemetery placement");
    assert_eq!(repeated_events, placed_events);
    assert!(repeated_random.is_empty());
    assert_eq!(repeated.position, placed.position);
}

pub fn rule_catalog_0708_raise_dead_blocked_footprint_summon() {
    // A 2×2 footprint with nowhere to land fails its summon instead of silently vanishing.
    let oversized = raise_dead_fixture(true);
    let mut blocked = oversized.game;
    blocked.position.players[seat_index(Seat::North)].cemetery = Vec::new();
    let blocked_cast = raise_dead_cast(&blocked);
    let (blocked_events, blocked_random) = blocked
        .apply_action_recorded(&blocked_cast)
        .expect("blocked Raise Dead cast");
    assert_eq!(
        event_types(&blocked_events),
        [
            "magic-cast",
            "dead-minion-selected",
            "minion-summon-failed",
            "magic-resolved",
        ]
    );
    assert_eq!(blocked_random.len(), 1);
    assert_eq!(blocked_events[2].1["reason"], json!("no-legal-location"));
    assert_eq!(
        blocked_events[2].1["instanceId"],
        json!(oversized.south_corpse.as_str())
    );
    assert_eq!(blocked.position.phase, Phase::Main);
    assert!(blocked.position.pending_cemetery_summon.is_none());
    assert_eq!(
        blocked.position.players[seat_index(Seat::South)].cemetery[0].instance_id,
        oversized.south_corpse
    );
    assert!(
        !blocked
            .position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == oversized.south_corpse)
    );
}

fn fixture_card_id(rules: &RulesContext, name: &str) -> CardId {
    CardId(
        u16::try_from(
            rules
                .cards
                .iter()
                .position(|card| card.id == name)
                .expect("fixture card"),
        )
        .expect("fixture card index"),
    )
}

pub fn rule_catalog_0713_water_replacement_preserves_underwater_deathrite_source_region() {
    let manifest = selfplay_manifest_with(31, |manifest| {
        manifest["cards"]["north-spell-1"] = json!({
            "attack": 1,
            "burrowing": true,
            "cardType": "minion",
            "deathriteDamageEachUnitHere": 1,
            "defense": 1,
            "manaCost": 0,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
        manifest["cards"]["north-spell-2"] = json!({
            "attack": 1,
            "cardType": "minion",
            "defense": 10,
            "manaCost": 0,
            "submerge": true,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
        for ordinal in 1..=30 {
            manifest["cards"][format!("north-site-{ordinal}")]["elements"] = json!(["water"]);
        }
    });
    let mut game = Game::from_manifest_json(&manifest).expect("valid region fixture");
    let cell = Cell::parse("C4").expect("C4");
    let site = game.position.players[seat_index(Seat::North)]
        .hand_atlas
        .remove(0);
    game.position.sites[cell.index()] = Some(SitePosition {
        card: site,
        controller: Seat::North,
        last_flight_turn: None,
        warded: false,
    });
    let spell_one = fixture_card_id(&game.rules, "north-spell-1");
    let spell_two = fixture_card_id(&game.rules, "north-spell-2");
    let source_id = "sha256:8888888888888888888888888888888888888888888888888888888888888888";
    let target_id = "sha256:9999999999999999999999999999999999999999999999999999999999999999";
    let mut source = test_minion(spell_one, source_id, Seat::North, cell, None);
    source.region = Region::Underground;
    let mut target = test_minion(spell_two, target_id, Seat::North, cell, None);
    target.region = Region::Underground;
    game.position.units = vec![source, target];

    let mut replay = game.clone();
    for settled in [&mut game, &mut replay] {
        settled.settle_covered_layers(cell, true);
        let mut events = Vec::new();
        settled
            .settle_region_occupancy(&mut OutcomeLog::Record(&mut events))
            .expect("underwater settlement");
        assert!(settled.position.units.iter().all(|unit| {
            unit.card.instance_id.as_str() != source_id
                && unit.region == Region::Underwater
                && unit.damage == 1
        }));
        assert!(events.iter().any(|(event_type, payload)| {
            event_type == "deathrite-damage-allocated" && payload["targetInstanceId"] == target_id
        }));
    }
    assert_eq!(replay.position.units, game.position.units);
}

#[expect(
    clippy::too_many_lines,
    reason = "one direct continuation proof keeps Water replacement, ordered Deathrites, and Genesis together"
)]
pub fn rule_catalog_0714_water_replacement_resumes_site_genesis_after_ordered_deathrites() {
    let manifest = selfplay_manifest_with(31, |manifest| {
        for ordinal in 1..=30 {
            manifest["cards"][format!("north-site-{ordinal}")] = json!({
                "cardType": "site",
                "elements": ["water"],
                "genesisGainMana": 1,
            });
        }
        for ordinal in 1..=2 {
            manifest["cards"][format!("north-spell-{ordinal}")] = json!({
                "attack": 1,
                "burrowing": true,
                "cardType": "minion",
                "deathriteDrawSite": true,
                "defense": 1,
                "manaCost": 0,
                "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
            });
        }
    });
    let mut game = Game::from_manifest_json(&manifest).expect("valid continuation fixture");
    let cell = Cell::parse("C4").expect("C4");
    let rubble_id =
        identity_hash(&json!({ "fixture": "water-genesis-rubble" })).expect("Rubble identity");
    game.position.rubble[cell.index()] = Some(rubble_id);
    let north = &mut game.position.players[seat_index(Seat::North)];
    north.avatar.location = cell;
    north.avatar.tapped = false;
    north.domain_established = false;
    let spell_ids = [
        fixture_card_id(&game.rules, "north-spell-1"),
        fixture_card_id(&game.rules, "north-spell-2"),
    ];
    let source_ids = [
        "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    ];
    game.position.units = source_ids
        .iter()
        .enumerate()
        .map(|(index, instance_id)| {
            let mut unit = test_minion(spell_ids[index], instance_id, Seat::North, cell, None);
            unit.region = Region::Underground;
            unit
        })
        .collect();
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.phase = Phase::Main;
    let play = game
        .legal_actions()
        .expect("Water site actions")
        .into_iter()
        .find(|action| {
            matches!(
                action.descriptor,
                ActionDescriptor::PlaySite { cell: target, .. } if target == cell
            )
        })
        .expect("replace Rubble with Water site");
    let (placement, _) = game
        .apply_action_recorded(&play)
        .expect("Water replacement");
    assert_eq!(
        placement
            .iter()
            .map(|(event_type, _)| event_type.as_str())
            .collect::<Vec<_>>(),
        ["rubble-replaced", "site-played"]
    );
    assert_eq!(game.position.phase, Phase::TriggerOrder);
    assert_eq!(game.position.players[seat_index(Seat::North)].mana, 1);
    assert_eq!(
        game.authoritative_state()["pendingDeathrites"]["continuation"]["kind"],
        "site-genesis"
    );
    assert_eq!(
        game.authoritative_state()["pendingDeathrites"]["continuation"]["genesisGainMana"],
        1
    );

    let order = game
        .legal_actions()
        .expect("Deathrite order")
        .into_iter()
        .find(|action| {
            matches!(
                &action.descriptor,
                ActionDescriptor::OrderTriggers { source_instance_id, .. }
                    if source_instance_id.as_str() == source_ids[0]
            )
        })
        .expect("canonical first Deathrite source");
    let (resolved, _) = game
        .apply_action_recorded(&order)
        .expect("ordered Deathrites and Genesis");
    assert_eq!(
        resolved
            .iter()
            .map(|(event_type, _)| event_type.as_str())
            .collect::<Vec<_>>(),
        [
            "trigger-order-committed",
            "site-drawn",
            "site-drawn",
            "minion-died",
            "minion-died",
            "mana-gained",
        ]
    );
    assert_eq!(game.position.phase, Phase::Main);
    assert_eq!(game.position.players[seat_index(Seat::North)].mana, 2);

    let final_state = game.authoritative_state();
    let mut replay = Game::from_manifest_json(&manifest).expect("replay fixture");
    replay.position.rubble[cell.index()] = Some(
        identity_hash(&json!({ "fixture": "water-genesis-rubble" })).expect("Rubble identity"),
    );
    let replay_north = &mut replay.position.players[seat_index(Seat::North)];
    replay_north.avatar.location = cell;
    replay_north.avatar.tapped = false;
    replay_north.domain_established = false;
    replay.position.units = source_ids
        .iter()
        .enumerate()
        .map(|(index, instance_id)| {
            let mut unit = test_minion(spell_ids[index], instance_id, Seat::North, cell, None);
            unit.region = Region::Underground;
            unit
        })
        .collect();
    replay.position.active_seat = Seat::North;
    replay.position.decision_seat = Seat::North;
    replay.position.phase = Phase::Main;
    let replay_play = replay
        .legal_actions()
        .expect("replay Water site actions")
        .into_iter()
        .find(|action| {
            matches!(
                action.descriptor,
                ActionDescriptor::PlaySite { cell: target, .. } if target == cell
            )
        })
        .expect("replay replace Rubble with Water site");
    let (replay_placement, _) = replay
        .apply_action_recorded(&replay_play)
        .expect("replay Water replacement");
    assert_eq!(replay_placement, placement);
    let replay_order = replay
        .legal_actions()
        .expect("replay Deathrite order")
        .into_iter()
        .find(|action| {
            matches!(
                &action.descriptor,
                ActionDescriptor::OrderTriggers { source_instance_id, .. }
                    if source_instance_id.as_str() == source_ids[0]
            )
        })
        .expect("replay canonical first Deathrite source");
    let (replay_resolved, _) = replay
        .apply_action_recorded(&replay_order)
        .expect("replay ordered Deathrites and Genesis");
    assert_eq!(replay_resolved, resolved);
    assert_eq!(replay.authoritative_state(), final_state);
}

#[expect(
    clippy::too_many_lines,
    reason = "one direct scenario distinguishes selector semantics and replays the transition"
)]
pub fn rule_catalog_0737_beacon_counts_nearby_enemy_sites_once() {
    let manifest = selfplay_manifest_with(211, |manifest| {
        for ordinal in 1..=30 {
            manifest["cards"][format!("north-site-{ordinal}")] = json!({
                "cardType": "site", "elements": ["air"],
                "genesisGainManaPerSite": { "occupant": "enemyAtop", "scope": "nearby" },
            });
        }
        for definition in manifest["cards"].as_object_mut().unwrap().values_mut() {
            if definition["cardType"] == "minion" {
                definition["burrowing"] = json!(true);
            }
        }
    });
    for invalid in [
        json!({"scope":"nearby","controller":null}),
        json!({"scope":"nearby","occupant":42}),
        json!({"scope":"nearby","sameCard":"yes"}),
        json!({"scope":"nearby","extra":true}),
        json!({"scope":"unbounded"}),
    ] {
        let mut bad: Value = serde_json::from_str(&manifest).expect("fixture JSON");
        bad["cards"]["north-site-1"]["genesisGainManaPerSite"] = invalid;
        let error =
            crate::facts::parse_card_definition("north-site-1", &bad["cards"]["north-site-1"])
                .expect_err("invalid selector must fail fact parsing itself");
        assert!(error.to_string().contains("genesisGainManaPerSite"));
    }
    let mut session = crate::session::Session::new(&manifest).expect("selector session");
    for _ in 0..8 {
        let action = session
            .select_baseline_policy_action()
            .expect("issued baseline action");
        let result = session
            .step(crate::contract::ActionRequest {
                action_id: action.action_id.to_string(),
                seat: action.seat,
                state_version: action.state_version,
            })
            .expect("legal transition");
        assert!(matches!(result, crate::session::StepResult::Accepted(_)));
    }
    let checkpoint = crate::checkpoint::create_game_checkpoint(&session).expect("checkpoint");
    let restored = crate::checkpoint::resume_game_checkpoint(&checkpoint).expect("resume");
    assert_eq!(
        session.session_hash().unwrap(),
        restored.session_hash().unwrap()
    );
    let mut game = Game::from_manifest_json(&manifest).expect("valid site count manifest");
    let cell = Cell::parse("C4").unwrap();
    for (name, controller) in [
        ("C3", Seat::South),
        ("B3", Seat::South),
        ("B4", Seat::South),
        ("D4", Seat::North),
        ("A1", Seat::South),
    ] {
        let site = game.position.players[seat_index(controller)]
            .atlas
            .remove(0);
        game.position.sites[Cell::parse(name).unwrap().index()] = Some(SitePosition {
            card: site,
            controller,
            last_flight_turn: None,
            warded: false,
        });
    }
    for (name, seat, region) in [
        ("C3", Seat::South, Region::Surface),
        ("C3", Seat::South, Region::Surface),
        ("A1", Seat::South, Region::Surface),
        ("B4", Seat::South, Region::Underground),
        ("D4", Seat::North, Region::Surface),
    ] {
        let card = game.position.players[seat_index(seat)].spellbook.remove(0);
        let mut unit = test_minion(
            card.card_id,
            card.instance_id.as_str(),
            seat,
            Cell::parse(name).unwrap(),
            None,
        );
        unit.region = region;
        game.position.units.push(unit);
    }
    game.position.players[seat_index(Seat::South)]
        .avatar
        .location = Cell::parse("B3").unwrap();
    let (site_id, card_id) = {
        let north = &mut game.position.players[seat_index(Seat::North)];
        north.avatar.location = cell;
        north.avatar.tapped = false;
        north.domain_established = true;
        (
            north.hand_atlas[0].instance_id.clone(),
            north.hand_atlas[0].card_id,
        )
    };
    let query = SiteCountQuery {
        scope: SiteCountScope::Nearby,
        same_card: false,
        controller: SiteCountController::Any,
        occupant: SiteCountOccupant::EnemyAtop,
    };
    assert_eq!(
        game.count_sites(query, Seat::North, cell, card_id),
        2,
        "two occupied sites, including an avatar-only diagonal; exclude allied/underground/distant"
    );
    assert_eq!(
        game.count_sites(
            SiteCountQuery {
                scope: SiteCountScope::Adjacent,
                ..query
            },
            Seat::North,
            cell,
            card_id
        ),
        1,
        "adjacent excludes diagonal avatar"
    );
    assert_eq!(
        game.count_sites(
            SiteCountQuery {
                scope: SiteCountScope::Realm,
                ..query
            },
            Seat::North,
            cell,
            card_id
        ),
        3,
        "realm includes distant enemy"
    );
    let controlled_card = game.position.sites[Cell::parse("D4").unwrap().index()]
        .as_ref()
        .unwrap()
        .card
        .card_id;
    let same_card = SiteCountQuery {
        scope: SiteCountScope::Adjacent,
        same_card: true,
        controller: SiteCountController::Controlled,
        occupant: SiteCountOccupant::Any,
    };
    assert_eq!(
        game.count_sites(same_card, Seat::North, cell, controlled_card),
        1
    );
    assert_eq!(game.count_sites(same_card, Seat::North, cell, card_id), 0);
    assert_eq!(
        game.count_sites(
            SiteCountQuery {
                controller: SiteCountController::Enemy,
                ..same_card
            },
            Seat::North,
            cell,
            controlled_card
        ),
        0
    );
    // The incoming site must count once occupied, even though this cell was void.
    game.position.players[seat_index(Seat::South)]
        .avatar
        .location = cell;
    assert_eq!(game.count_sites(query, Seat::North, cell, card_id), 1);
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.phase = Phase::Main;
    let action = play_site_actions(&game, &site_id).into_iter().find(|action| {
            matches!(action.descriptor, ActionDescriptor::PlaySite { cell: target, .. } if target == cell)
        }).expect("issued site action");
    let mut replay = game.clone();
    let (events, random) = game.apply_action_recorded(&action).expect("site Genesis");
    let (replay_events, replay_random) = replay.apply_action_recorded(&action).expect("replay");
    assert_eq!(events, replay_events);
    assert_eq!(random, replay_random);
    assert_eq!(game.authoritative_state(), replay.authoritative_state());
    assert!(random.is_empty());
    assert_eq!(
        game.position.players[seat_index(Seat::North)].mana,
        3,
        "one ordinary mana plus two occupied sites, including the newly played site"
    );
    assert!(
        events
            .iter()
            .any(|(kind, payload)| kind == "mana-gained" && payload["amount"] == 2)
    );
}

pub fn rule_catalog_0715_oversized_attack_chooses_lowest_shared_contested_cell() {
    let manifest = selfplay_manifest_with(31, |manifest| {
        for card_id in ["north-spell-1", "south-spell-1"] {
            manifest["cards"][card_id] = json!({
                "attack": 2,
                "cardType": "minion",
                "defense": 4,
                "manaCost": 0,
                "occupiesSquareArea": 2,
                "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
            });
        }
    });
    let mut game = Game::from_manifest_json(&manifest).expect("valid oversized manifest");
    let card_id = |id: &str| {
        CardId(
            u16::try_from(
                game.rules
                    .cards
                    .iter()
                    .position(|card| card.id == id)
                    .expect("fixture card"),
            )
            .expect("fixture card index"),
        )
    };
    let attacker_id = IdentityHash::parse(
        "sha256:1111111111111111111111111111111111111111111111111111111111111111",
    )
    .expect("attacker identity");
    let target_id = IdentityHash::parse(
        "sha256:2222222222222222222222222222222222222222222222222222222222222222",
    )
    .expect("target identity");
    game.position.units = vec![
        test_minion(
            card_id("north-spell-1"),
            attacker_id.as_str(),
            Seat::North,
            Cell::SQUARE_AREAS[4][0],
            Some(Cell::SQUARE_AREAS[4]),
        ),
        test_minion(
            card_id("south-spell-1"),
            target_id.as_str(),
            Seat::South,
            Cell::SQUARE_AREAS[5][0],
            Some(Cell::SQUARE_AREAS[5]),
        ),
    ];
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.phase = Phase::Attack;
    game.position.pending_combat = Some(PendingCombat {
        allocations: Vec::new(),
        attacker_instance_id: attacker_id,
        attacker_kind: UnitKind::Minion,
        attacking_seat: Seat::North,
        cell: Cell::parse("B2").expect("anchor"),
        combatants: Vec::new(),
        defenders: Vec::new(),
        origin: FightOrigin::Attack,
        original_target: None,
        region: Region::Surface,
        struck_first: Vec::new(),
        target_removed: false,
    });
    let target = CombatTarget::Minion {
        instance_id: target_id,
        seat: Seat::South,
    };
    assert_eq!(
        game.attack_targets().expect("attack targets"),
        std::slice::from_ref(&target)
    );

    let mut outcomes = Vec::new();
    game.apply_declare_attack_action(Seat::North, &target, &mut OutcomeLog::Record(&mut outcomes))
        .expect("declare oversized attack");
    let contested = Cell::parse("B3").expect("lowest shared cell");
    assert_eq!(
        game.position
            .pending_combat
            .as_ref()
            .expect("pending combat")
            .cell,
        contested
    );
    assert_eq!(outcomes[0].1["cell"], json!(contested));
}

#[expect(
    clippy::too_many_lines,
    reason = "one internal proof keeps measured topology, oversized footprints, and region isolation together"
)]
pub fn rule_catalog_0716_minor_explosion_measures_connected_locations_and_hits_only_target_region()
{
    let manifest = selfplay_manifest_with(31, |manifest| {
        for ordinal in 1..=50 {
            manifest["cards"][format!("north-spell-{ordinal}")] = json!({
                "cardType": "magic",
                "damageEachUnitAtLocationWithinTwoSteps": 3,
                "manaCost": 0,
                "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
            });
        }
        for ordinal in 1..=30 {
            manifest["cards"][format!("north-site-{ordinal}")]["elements"] = json!(["fire"]);
        }
        manifest["cards"]["south-spell-1"] = json!({
            "attack": 1,
            "cardType": "minion",
            "defense": 10,
            "manaCost": 0,
            "occupiesSquareArea": 2,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
        manifest["cards"]["south-spell-2"] = json!({
            "attack": 1,
            "burrowing": true,
            "cardType": "minion",
            "defense": 10,
            "manaCost": 0,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
    });
    let mut game = Game::from_manifest_json(&manifest).expect("valid Minor Explosion game");
    let cells = ["B2", "B3", "C2", "C3", "C4"].map(|cell| Cell::parse(cell).expect("fixture cell"));
    let mut site_cards = Vec::new();
    let north = &mut game.position.players[seat_index(Seat::North)];
    while site_cards.len() < cells.len() {
        site_cards.push(if north.hand_atlas.is_empty() {
            north.atlas.remove(0)
        } else {
            north.hand_atlas.remove(0)
        });
    }
    game.position.sites.fill(None);
    for (cell, card) in [cells[1], cells[2], cells[4]]
        .into_iter()
        .zip(site_cards.drain(..3))
    {
        game.position.sites[cell.index()] = Some(SitePosition {
            card,
            controller: Seat::North,
            last_flight_turn: None,
            warded: false,
        });
    }
    let start = Location {
        cell: cells[4],
        region: Region::Surface,
    };
    assert_eq!(game.locations_within_measured_steps(start, 2), [start]);

    for (cell, card) in [cells[0], cells[3]].into_iter().zip(site_cards) {
        game.position.sites[cell.index()] = Some(SitePosition {
            card,
            controller: Seat::North,
            last_flight_turn: None,
            warded: false,
        });
    }
    assert_eq!(
        game.locations_within_measured_steps(start, 2),
        [cells[1], cells[2], cells[3], cells[4]].map(|cell| Location {
            cell,
            region: Region::Surface,
        })
    );

    let card_id = |id: &str| {
        CardId(
            u16::try_from(
                game.rules
                    .cards
                    .iter()
                    .position(|card| card.id == id)
                    .expect("target card"),
            )
            .expect("target card index"),
        )
    };
    let surface_id = "sha256:7777777777777777777777777777777777777777777777777777777777777777";
    let underground_id = "sha256:8888888888888888888888888888888888888888888888888888888888888888";
    let area = Cell::SQUARE_AREAS
        .into_iter()
        .find(|area| area[0] == cells[0])
        .expect("B2 footprint");
    game.position.units.push(test_minion(
        card_id("south-spell-1"),
        surface_id,
        Seat::South,
        area[0],
        Some(area),
    ));
    let mut underground = test_minion(
        card_id("south-spell-2"),
        underground_id,
        Seat::South,
        cells[2],
        None,
    );
    underground.region = Region::Underground;
    game.position.units.push(underground);
    let north = &mut game.position.players[seat_index(Seat::North)];
    north.avatar.location = cells[4];
    north.domain_established = true;
    north.mana = 10;
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.phase = Phase::Main;
    let action = game
        .legal_actions()
        .expect("Minor Explosion actions")
        .into_iter()
        .find(|action| {
            matches!(
                action.descriptor,
                ActionDescriptor::CastMagic {
                    target_location: Some(Location { cell, region: Region::Surface }),
                    ..
                } if cell == cells[2]
            )
        })
        .expect("C2 Minor Explosion");
    let (outcomes, random_draws) = game
        .apply_action_recorded(&action)
        .expect("issued Minor Explosion");

    assert!(random_draws.is_empty());
    assert_eq!(
        outcomes
            .iter()
            .filter(|(event_type, _)| event_type == "magic-damage-allocated")
            .map(|(_, payload)| payload["targetInstanceId"].clone())
            .collect::<Vec<_>>(),
        [json!(surface_id)]
    );
    assert_eq!(
        game.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id.as_str() == surface_id)
            .expect("surface oversized minion")
            .damage,
        3
    );
    assert_eq!(
        game.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id.as_str() == underground_id)
            .expect("underground minion")
            .damage,
        0
    );
}

pub fn rule_catalog_0719_geomancer_admits_site_genesis_on_owners_atlas() {
    let cross_deck = selfplay_manifest_with(31, |manifest| {
        manifest["cards"]["north-avatar"]["replaceAdjacentRubbleWithTopAtlasSite"] = json!(true);
        manifest["cards"]["south-site-1"]["genesisHealNearbyAvatars"] = json!(3);
    });
    Game::from_manifest_json(&cross_deck)
        .expect("valid cross-deck game")
        .ensure_selfplay_supported()
        .expect("unrelated Atlas Genesis is safe");

    let same_deck = selfplay_manifest_with(31, |manifest| {
        manifest["cards"]["north-avatar"]["replaceAdjacentRubbleWithTopAtlasSite"] = json!(true);
        manifest["cards"]["north-site-1"]["genesisHealNearbyAvatars"] = json!(3);
    });
    Game::from_manifest_json(&same_deck)
        .expect("valid same-deck game")
        .ensure_selfplay_supported()
        .expect("Geomancer Atlas Genesis is self-play safe");
}

pub fn rule_catalog_0720_granary_rats_ignore_void_and_keep_suppressing_while_any_copy_is_enabled() {
    let manifest = selfplay_manifest_with(31, |manifest| {
        manifest["cards"]["north-site-1"]["elements"] = json!(["earth", "fire"]);
        manifest["cards"]["north-spell-1"]["siteProvidesNoThreshold"] = json!(true);
        manifest["cards"]["north-spell-1"]["manaCost"] = json!(0);
    });
    let mut game = Game::from_manifest_json(&manifest).expect("valid Granary Rats fixture");
    let card_id = |name: &str| {
        CardId(
            u16::try_from(
                game.rules
                    .cards
                    .iter()
                    .position(|card| card.id == name)
                    .expect("fixture card"),
            )
            .expect("fixture card index"),
        )
    };
    let c4 = Cell::parse("C4").expect("C4");
    game.position.sites[c4.index()] = Some(SitePosition {
        card: CardInstance {
            realm_entry: 0,
            card_id: card_id("north-site-1"),
            instance_id: identity_hash(&json!({ "fixture": "dual-site" })).expect("site identity"),
            owner: Seat::North,
            source: CardSource::Atlas,
        },
        controller: Seat::North,
        last_flight_turn: None,
        warded: false,
    });
    let north = &mut game.position.players[seat_index(Seat::North)];
    north.domain_established = true;
    north.mulligan_complete = true;
    north.mana = 0;
    game.position.players[seat_index(Seat::South)].mulligan_complete = true;
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.phase = Phase::Main;

    assert_eq!(game.elemental_affinities(Seat::North), [1, 1, 0, 0]);

    let ally_id = identity_hash(&json!({ "fixture": "rats-ally" })).expect("ally rats");
    let enemy_id = identity_hash(&json!({ "fixture": "rats-enemy" })).expect("enemy rats");
    let mut underground = test_minion(
        card_id("north-spell-1"),
        ally_id.as_str(),
        Seat::North,
        c4,
        None,
    );
    underground.region = Region::Underground;
    underground.tapped = false;
    let mut underwater = test_minion(
        card_id("north-spell-1"),
        enemy_id.as_str(),
        Seat::South,
        c4,
        None,
    );
    underwater.region = Region::Underwater;
    underwater.tapped = false;
    game.position.units = vec![underground, underwater];
    assert_eq!(game.elemental_affinities(Seat::North), [0, 0, 0, 0]);

    let mut voided = game.clone();
    voided.position.units[0].region = Region::Void;
    voided.position.units.truncate(1);
    assert_eq!(voided.elemental_affinities(Seat::North), [1, 1, 0, 0]);

    let mut one_disabled = game.clone();
    one_disabled.position.units[0]
        .disable_effects
        .push(DisableEffect {
            expires_at_seat: Seat::North,
            overstayed: false,
            source_instance_id: ally_id.clone(),
        });
    assert_eq!(one_disabled.elemental_affinities(Seat::North), [0, 0, 0, 0]);
    one_disabled.position.units[1]
        .disable_effects
        .push(DisableEffect {
            expires_at_seat: Seat::North,
            overstayed: false,
            source_instance_id: enemy_id,
        });
    assert_eq!(one_disabled.elemental_affinities(Seat::North), [1, 1, 0, 0]);
}

fn granary_rats_occupancy_game() -> Game {
    let manifest = selfplay_manifest_with(31, |manifest| {
        manifest["cards"]["north-site-1"]["elements"] = json!(["earth"]);
        manifest["cards"]["north-site-2"]["elements"] = json!(["fire"]);
        manifest["cards"]["north-spell-1"]["siteProvidesNoThreshold"] = json!(true);
        manifest["cards"]["north-spell-1"]["manaCost"] = json!(0);
    });
    let mut game =
        Game::from_manifest_json(&manifest).expect("valid Granary Rats occupancy fixture");
    let north = &mut game.position.players[seat_index(Seat::North)];
    north.domain_established = true;
    north.mulligan_complete = true;
    north.mana = 0;
    game.position.players[seat_index(Seat::South)].mulligan_complete = true;
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.phase = Phase::Main;
    game
}

fn granary_rats_card_id(game: &Game, name: &str) -> CardId {
    CardId(
        u16::try_from(
            game.rules
                .cards
                .iter()
                .position(|card| card.id == name)
                .expect("fixture card"),
        )
        .expect("fixture card index"),
    )
}

fn fatality_filter_card_id(game: &Game, name: &str) -> CardId {
    CardId(
        u16::try_from(
            game.rules
                .cards
                .iter()
                .position(|card| card.id == name)
                .expect("fixture card"),
        )
        .expect("fixture card index"),
    )
}

fn granary_rats_place_site(game: &mut Game, cell: Cell, card_name: &str, fixture: &str) {
    game.position.sites[cell.index()] = Some(SitePosition {
        card: CardInstance {
            realm_entry: 0,
            card_id: granary_rats_card_id(game, card_name),
            instance_id: identity_hash(&json!({ "fixture": fixture })).expect("site identity"),
            owner: Seat::North,
            source: CardSource::Atlas,
        },
        controller: Seat::North,
        last_flight_turn: None,
        warded: false,
    });
}

fn granary_rats_place_copy(game: &mut Game, fixture: &str, location: Cell) {
    let instance_id = identity_hash(&json!({ "fixture": fixture })).expect("rats identity");
    let mut unit = test_minion(
        granary_rats_card_id(game, "north-spell-1"),
        instance_id.as_str(),
        Seat::South,
        location,
        None,
    );
    unit.tapped = false;
    game.position.units.push(unit);
}

pub fn rule_catalog_2473_occupied_site_stays_suppressed_after_turns_pass() {
    let mut game = granary_rats_occupancy_game();
    let c4 = Cell::parse("C4").expect("C4");
    granary_rats_place_site(&mut game, c4, "north-site-1", "persist-earth");
    assert_eq!(game.elemental_affinities(Seat::North), [1, 0, 0, 0]);
    granary_rats_place_copy(&mut game, "persist-rats", c4);
    assert_eq!(game.elemental_affinities(Seat::North), [0, 0, 0, 0]);
    game.position.turn_number += 2;
    game.position.active_seat = Seat::South;
    game.position.decision_seat = Seat::South;
    assert_eq!(game.position.units[0].location, c4);
    assert_eq!(game.elemental_affinities(Seat::North), [0, 0, 0, 0]);
}

pub fn rule_catalog_2474_leaving_the_site_restores_threshold_after_the_only_copy_moves_away() {
    let mut game = granary_rats_occupancy_game();
    let c1 = Cell::parse("C1").expect("C1");
    let c4 = Cell::parse("C4").expect("C4");
    granary_rats_place_site(&mut game, c4, "north-site-1", "empty-earth");
    granary_rats_place_copy(&mut game, "empty-rats", c4);
    assert_eq!(game.elemental_affinities(Seat::North), [0, 0, 0, 0]);
    game.position.units[0].location = c1;
    assert!(game.position.sites[c4.index()].is_some());
    assert!(game.position.sites[c1.index()].is_none());
    assert_eq!(game.elemental_affinities(Seat::North), [1, 0, 0, 0]);
}

pub fn rule_catalog_2475_newly_placed_site_under_existing_rats_is_suppressed() {
    let mut game = granary_rats_occupancy_game();
    let c1 = Cell::parse("C1").expect("C1");
    let c4 = Cell::parse("C4").expect("C4");
    granary_rats_place_site(&mut game, c4, "north-site-1", "arrival-earth");
    granary_rats_place_copy(&mut game, "arrival-rats", c1);
    assert_eq!(game.elemental_affinities(Seat::North), [1, 0, 0, 0]);
    granary_rats_place_site(&mut game, c1, "north-site-2", "arrival-fire");
    assert_eq!(game.elemental_affinities(Seat::North), [1, 0, 0, 0]);
    game.position.units.clear();
    assert_eq!(game.elemental_affinities(Seat::North), [1, 1, 0, 0]);
}

pub fn rule_catalog_2476_rats_suppress_every_occupied_site() {
    let mut game = granary_rats_occupancy_game();
    let c1 = Cell::parse("C1").expect("C1");
    let c4 = Cell::parse("C4").expect("C4");
    granary_rats_place_site(&mut game, c4, "north-site-1", "multi-earth");
    granary_rats_place_site(&mut game, c1, "north-site-2", "multi-fire");
    assert_eq!(game.elemental_affinities(Seat::North), [1, 1, 0, 0]);
    granary_rats_place_copy(&mut game, "multi-rats-c4", c4);
    granary_rats_place_copy(&mut game, "multi-rats-c1", c1);
    assert_eq!(game.elemental_affinities(Seat::North), [0, 0, 0, 0]);
}

pub fn rule_catalog_2477_rats_leave_a_far_site_threshold_untouched() {
    let mut game = granary_rats_occupancy_game();
    let c1 = Cell::parse("C1").expect("C1");
    let c4 = Cell::parse("C4").expect("C4");
    granary_rats_place_site(&mut game, c4, "north-site-1", "far-earth");
    granary_rats_place_site(&mut game, c1, "north-site-2", "far-fire");
    granary_rats_place_copy(&mut game, "far-rats", c4);
    assert_eq!(game.elemental_affinities(Seat::North), [0, 1, 0, 0]);
    assert_eq!(game.position.units[0].location, c4);
    assert!(game.position.sites[c1.index()].is_some());
}

pub fn rule_catalog_2478_newly_summoned_rats_start_suppressing_the_occupied_site() {
    let mut game = granary_rats_occupancy_game();
    let c4 = Cell::parse("C4").expect("C4");
    granary_rats_place_site(&mut game, c4, "north-site-1", "summon-earth");
    assert_eq!(game.elemental_affinities(Seat::North), [1, 0, 0, 0]);
    granary_rats_place_copy(&mut game, "summon-rats", c4);
    assert_eq!(game.elemental_affinities(Seat::North), [0, 0, 0, 0]);
}

#[allow(clippy::too_many_arguments)]
fn place_fatality_filter_copy(
    game: &mut Game,
    identities: &mut BTreeMap<&'static str, IdentityHash>,
    name: &'static str,
    card: &str,
    controller: Seat,
    region: Region,
    stealthed: bool,
    warded: bool,
    damage: u16,
    location: Cell,
) {
    let instance_id = identity_hash(&json!({ "fixture": name, "kind": "fatality-filter" }))
        .expect("fixture identity");
    let mut unit = test_minion(
        fatality_filter_card_id(game, card),
        instance_id.as_str(),
        controller,
        location,
        None,
    );
    unit.damage = damage;
    unit.region = region;
    unit.stealthed = stealthed;
    unit.tapped = false;
    unit.warded = warded;
    identities.insert(name, instance_id);
    game.position.units.push(unit);
}

fn fatality_filter_targets(game: &Game) -> BTreeSet<IdentityHash> {
    game.legal_actions()
        .expect("Fatality actions")
        .into_iter()
        .filter_map(|action| match action.descriptor {
            ActionDescriptor::CastMagic {
                target: Some(UnitTarget::Minion { instance_id, .. }),
                ..
            } => Some(instance_id),
            _ => None,
        })
        .collect()
}

fn cast_fatality_filter_on(
    game: &mut Game,
    target: &IdentityHash,
) -> Vec<(String, serde_json::Value)> {
    let cast = game
        .legal_actions()
        .expect("Fatality actions")
        .into_iter()
        .find(|action| {
            matches!(
                &action.descriptor,
                ActionDescriptor::CastMagic {
                    target: Some(UnitTarget::Minion { instance_id, .. }),
                    ..
                } if *instance_id == *target
            )
        })
        .expect("Fatality target");
    let (events, random_draws) = game.apply_action_recorded(&cast).expect("Fatality cast");
    assert!(random_draws.is_empty());
    events
}

fn fatality_filter_alive(game: &Game, id: &IdentityHash) -> bool {
    game.position
        .units
        .iter()
        .any(|unit| unit.card.instance_id == *id)
}

fn ensure_fatality_filter_spells(game: &mut Game, count: usize) {
    let card_id = fatality_filter_card_id(game, "north-spell-1");
    let north = &mut game.position.players[seat_index(Seat::North)];
    let mut have = north
        .hand_spellbook
        .iter()
        .filter(|card| card.card_id == card_id)
        .count();
    while have < count {
        have += 1;
        north.hand_spellbook.push(CardInstance {
            realm_entry: 0,
            card_id,
            instance_id: identity_hash(&json!({
                "fixture": "fatality-filter-spell",
                "n": have
            }))
            .expect("fatality identity"),
            owner: Seat::North,
            source: CardSource::Spellbook,
        });
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one shared Fatality board keeps Ward, Stealth, underground, healthy, and allied copies together"
)]
fn fatality_filter_matrix_board() -> (Game, BTreeMap<&'static str, IdentityHash>) {
    let manifest = selfplay_manifest_with(31, |manifest| {
        for ordinal in 1..=50 {
            manifest["cards"][format!("north-spell-{ordinal}")] = json!({
                "cardType": "magic",
                "killTargetWoundedMinion": true,
                "manaCost": 0,
                "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
            });
        }
        for ordinal in 1..=3 {
            manifest["cards"][format!("south-spell-{ordinal}")]["defense"] = json!(40);
            manifest["cards"][format!("south-spell-{ordinal}")]["manaCost"] = json!(0);
        }
        manifest["cards"]["south-spell-1"]["ward"] = json!(true);
        manifest["cards"]["south-spell-2"]["stealth"] = json!(true);
        manifest["cards"]["south-spell-3"]["burrowing"] = json!(true);
        manifest["cards"]["north-spell-50"] = json!({
            "attack": 1,
            "cardType": "minion",
            "defense": 40,
            "manaCost": 0,
            "stealth": true,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
    });
    let mut game = Game::from_manifest_json(&manifest).expect("valid Fatality filter game");
    let c4 = Cell::parse("C4").expect("C4");
    game.position.sites[c4.index()] = Some(SitePosition {
        card: CardInstance {
            realm_entry: 0,
            card_id: fatality_filter_card_id(&game, "north-site-1"),
            instance_id: identity_hash(&json!({ "fixture": "fatality-filter-site" }))
                .expect("site identity"),
            owner: Seat::North,
            source: CardSource::Atlas,
        },
        controller: Seat::North,
        last_flight_turn: None,
        warded: false,
    });
    game.position.units.clear();
    let mut identities = BTreeMap::new();
    for (name, card, controller, region, stealthed, warded, damage) in [
        (
            "warded",
            "south-spell-1",
            Seat::South,
            Region::Surface,
            false,
            true,
            1,
        ),
        (
            "hidden",
            "south-spell-2",
            Seat::South,
            Region::Surface,
            true,
            false,
            1,
        ),
        (
            "underground",
            "south-spell-3",
            Seat::South,
            Region::Underground,
            false,
            false,
            1,
        ),
        (
            "healthy",
            "south-spell-3",
            Seat::South,
            Region::Surface,
            false,
            false,
            0,
        ),
        (
            "ally",
            "north-spell-50",
            Seat::North,
            Region::Surface,
            true,
            false,
            1,
        ),
    ] {
        place_fatality_filter_copy(
            &mut game,
            &mut identities,
            name,
            card,
            controller,
            region,
            stealthed,
            warded,
            damage,
            c4,
        );
    }
    let north = &mut game.position.players[seat_index(Seat::North)];
    north.avatar.location = c4;
    north.domain_established = true;
    north.mana = 1;
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.phase = Phase::Main;
    ensure_fatality_filter_spells(&mut game, 3);
    (game, identities)
}

fn assert_fatality_filter_matrix(
    game: &Game,
    identities: &BTreeMap<&'static str, IdentityHash>,
    extra_legal: &[&IdentityHash],
) {
    let targets = fatality_filter_targets(game);
    let mut expected = vec![identities["warded"].clone(), identities["ally"].clone()];
    expected.extend(extra_legal.iter().map(|id| (*id).clone()));
    assert_eq!(targets.len(), expected.len());
    assert!(expected.iter().all(|id| targets.contains(id)));
    assert!(!targets.contains(&identities["hidden"]));
    assert!(!targets.contains(&identities["underground"]));
    assert!(!targets.contains(&identities["healthy"]));
}

pub fn rule_catalog_0721_fatality_breaks_ward_and_filters_healthy_stealthed_and_underground_copies()
{
    let (mut game, identities) = fatality_filter_matrix_board();
    assert_fatality_filter_matrix(&game, &identities, &[]);

    let warded_id = identities["warded"].clone();
    let events = cast_fatality_filter_on(&mut game, &warded_id);
    assert_eq!(
        events
            .iter()
            .map(|(event_type, _)| event_type.as_str())
            .collect::<Vec<_>>(),
        ["magic-cast", "ward-broken", "magic-resolved"]
    );
    let surviving = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == warded_id)
        .expect("warded target");
    assert_eq!((surviving.damage, surviving.warded), (1, false));
}

pub fn rule_catalog_2483_fatality_filter_matrix_persists_after_turns_pass() {
    let (mut game, identities) = fatality_filter_matrix_board();
    assert_fatality_filter_matrix(&game, &identities, &[]);
    game.position.turn_number += 1;
    let warded = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == identities["warded"])
        .expect("warded copy");
    assert_eq!(
        (warded.damage, warded.warded, warded.stealthed),
        (1, true, false)
    );
    let hidden = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == identities["hidden"])
        .expect("hidden copy");
    assert!(hidden.stealthed);
    assert_eq!(hidden.damage, 1);
    let buried = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == identities["underground"])
        .expect("underground copy");
    assert_eq!((buried.region, buried.damage), (Region::Underground, 1));
    let ally = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == identities["ally"])
        .expect("allied copy");
    assert_eq!(
        (ally.controller, ally.stealthed, ally.damage),
        (Seat::North, true, 1)
    );
    assert_fatality_filter_matrix(&game, &identities, &[]);
}

pub fn rule_catalog_2484_second_fatality_offers_no_targets_after_legal_filter_copies_die() {
    let (mut game, identities) = fatality_filter_matrix_board();
    let ally_id = identities["ally"].clone();
    let warded_id = identities["warded"].clone();
    let events = cast_fatality_filter_on(&mut game, &ally_id);
    assert!(
        events
            .iter()
            .any(|(event_type, _)| event_type == "minion-died")
    );
    assert!(!fatality_filter_alive(&game, &ally_id));
    let ward_events = cast_fatality_filter_on(&mut game, &warded_id);
    assert_eq!(
        ward_events
            .iter()
            .map(|(event_type, _)| event_type.as_str())
            .collect::<Vec<_>>(),
        ["magic-cast", "ward-broken", "magic-resolved"]
    );
    let kill_events = cast_fatality_filter_on(&mut game, &warded_id);
    assert!(
        kill_events
            .iter()
            .any(|(event_type, _)| event_type == "minion-died")
    );
    assert!(!fatality_filter_alive(&game, &warded_id));
    assert!(fatality_filter_alive(&game, &identities["hidden"]));
    assert!(fatality_filter_alive(&game, &identities["underground"]));
    assert!(fatality_filter_alive(&game, &identities["healthy"]));
    assert!(fatality_filter_targets(&game).is_empty());
}

pub fn rule_catalog_2485_second_fatality_kills_a_newly_arrived_unfiltered_wounded_minion() {
    let (mut game, mut identities) = fatality_filter_matrix_board();
    let ally_id = identities["ally"].clone();
    let events = cast_fatality_filter_on(&mut game, &ally_id);
    assert!(
        events
            .iter()
            .any(|(event_type, _)| event_type == "minion-died")
    );
    let c4 = Cell::parse("C4").expect("C4");
    place_fatality_filter_copy(
        &mut game,
        &mut identities,
        "visitor",
        "south-spell-3",
        Seat::South,
        Region::Surface,
        false,
        false,
        1,
        c4,
    );
    let visitor_id = identities["visitor"].clone();
    assert!(fatality_filter_targets(&game).contains(&visitor_id));
    assert!(!fatality_filter_targets(&game).contains(&identities["hidden"]));
    let kill = cast_fatality_filter_on(&mut game, &visitor_id);
    assert!(
        kill.iter()
            .any(|(event_type, _)| event_type == "minion-died")
    );
    assert!(!fatality_filter_alive(&game, &visitor_id));
    assert!(fatality_filter_alive(&game, &identities["hidden"]));
    assert!(fatality_filter_alive(&game, &identities["warded"]));
}

pub fn rule_catalog_2486_fatality_offers_every_legal_filter_matrix_copy() {
    let (mut game, mut identities) = fatality_filter_matrix_board();
    let c4 = Cell::parse("C4").expect("C4");
    place_fatality_filter_copy(
        &mut game,
        &mut identities,
        "plain",
        "south-spell-3",
        Seat::South,
        Region::Surface,
        false,
        false,
        1,
        c4,
    );
    assert_fatality_filter_matrix(&game, &identities, &[&identities["plain"]]);
}

pub fn rule_catalog_2487_fatality_leaves_a_far_stealthed_wounded_copy_untouched() {
    let (mut game, mut identities) = fatality_filter_matrix_board();
    let c1 = Cell::parse("C1").expect("C1");
    game.position.sites[c1.index()] = Some(SitePosition {
        card: CardInstance {
            realm_entry: 0,
            card_id: fatality_filter_card_id(&game, "south-site-1"),
            instance_id: identity_hash(&json!({ "fixture": "fatality-filter-far-site" }))
                .expect("far site identity"),
            owner: Seat::South,
            source: CardSource::Atlas,
        },
        controller: Seat::South,
        last_flight_turn: None,
        warded: false,
    });
    place_fatality_filter_copy(
        &mut game,
        &mut identities,
        "far_hidden",
        "south-spell-2",
        Seat::South,
        Region::Surface,
        true,
        false,
        1,
        c1,
    );
    let ally_id = identities["ally"].clone();
    let events = cast_fatality_filter_on(&mut game, &ally_id);
    assert!(
        events
            .iter()
            .any(|(event_type, _)| event_type == "minion-died")
    );
    let far = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == identities["far_hidden"])
        .expect("far stealthed copy");
    assert_eq!(far.location, c1);
    assert!(far.stealthed);
    assert_eq!(far.damage, 1);
    assert!(!fatality_filter_targets(&game).contains(&identities["far_hidden"]));
}

pub fn rule_catalog_2488_second_fatality_kills_a_newly_summoned_unfiltered_wounded_minion() {
    let (mut game, mut identities) = fatality_filter_matrix_board();
    let ally_id = identities["ally"].clone();
    let events = cast_fatality_filter_on(&mut game, &ally_id);
    assert!(
        events
            .iter()
            .any(|(event_type, _)| event_type == "minion-died")
    );
    let c4 = Cell::parse("C4").expect("C4");
    place_fatality_filter_copy(
        &mut game,
        &mut identities,
        "recruit",
        "south-spell-3",
        Seat::South,
        Region::Surface,
        false,
        false,
        1,
        c4,
    );
    let recruit_id = identities["recruit"].clone();
    assert!(fatality_filter_targets(&game).contains(&recruit_id));
    let kill = cast_fatality_filter_on(&mut game, &recruit_id);
    assert!(
        kill.iter()
            .any(|(event_type, _)| event_type == "minion-died")
    );
    assert!(!fatality_filter_alive(&game, &recruit_id));
    assert!(
        game.position.players[seat_index(Seat::South)]
            .cemetery
            .iter()
            .any(|card| card.instance_id == recruit_id)
    );
    assert!(fatality_filter_alive(&game, &identities["hidden"]));
}

pub fn rule_catalog_0723_rubble_at_nearby_location_is_valid_activate_sparkmage_target() {
    let manifest = selfplay_manifest_with(31, |manifest| {
        manifest["cards"]["north-avatar"]["tapDamageRandomOtherUnitAtNearbyLocationPerAirThresholdCastThisTurn"] =
            json!(true);
    });
    let mut game = Game::from_manifest_json(&manifest).expect("valid game");
    let c4 = Cell::parse("C4").expect("C4");
    game.position.rubble[c4.index()] =
        Some(identity_hash(&json!({ "fixture": "sparkmage-rubble" })).expect("Rubble identity"));
    let north = &mut game.position.players[seat_index(Seat::North)];
    north.avatar.tapped = false;
    north.domain_established = true;
    let candidate_card = north.hand_spellbook.remove(0);
    game.position.units.push(UnitPosition {
        rings_realm: false,
        card: candidate_card,
        carried_lance_count: 0,
        controller: Seat::North,
        damage: 0,
        death_marked: false,
        disable_effects: Vec::new(),
        disabled_until_damaged: false,
        last_activated_turn: None,
        last_damaged_turn: None,
        last_dropped_artifacts_turn: None,
        last_interacted_turn: None,
        last_picked_up_artifacts_turn: None,
        location: c4,
        occupied_cells: None,
        planar_gate_voidwalk: false,
        skips_next_untap: false,
        region: Region::Surface,
        stealthed: false,
        summoning_sickness: false,
        tapped: false,
        temporary_modifiers: TemporaryModifiers::new(),
        warded: false,
    });
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.phase = Phase::Main;

    let action = game
        .legal_actions()
        .expect("legal actions")
        .into_iter()
        .find(|action| {
            matches!(
                action.descriptor,
                ActionDescriptor::ActivateSparkmage {
                    target_location: Location {
                        cell,
                        region: Region::Surface,
                    },
                    ..
                } if cell == c4
            )
        })
        .expect("Rubble is an existing surface target");
    let owned = game
        .clone()
        .apply_action_owned(&action)
        .expect("owned Sparkmage action");
    let mut speculative = game.clone();
    speculative
        .apply_action(&action)
        .expect("speculative Sparkmage action");
    let (outcomes, random_draws) = game
        .apply_action_recorded(&action)
        .expect("issued Sparkmage action");

    assert_eq!(
        outcomes
            .iter()
            .map(|(event_type, _)| event_type.as_str())
            .collect::<Vec<_>>(),
        ["sparkmage-activated"]
    );
    assert!(!random_draws.is_empty());
    assert_eq!(speculative.position, game.position);
    assert_eq!(owned.position, game.position);
    assert_eq!(
        owned.legal_actions().expect("owned next actions"),
        game.legal_actions().expect("recorded next actions")
    );
    assert!(game.position.players[seat_index(Seat::North)].avatar.tapped);
}

pub fn rule_catalog_0728_end_turn_cleanup_resets_both_players_air_threshold_counts() {
    let manifest = selfplay_manifest_with(31, |_| {});
    let mut game = Game::from_manifest_json(&manifest).expect("valid game");
    game.position.players[seat_index(Seat::North)].air_thresholds_cast_this_turn = Some(3);
    game.position.players[seat_index(Seat::South)].air_thresholds_cast_this_turn = Some(2);
    let mut events = Vec::new();
    let mut outcomes = OutcomeLog::Record(&mut events);
    game.finish_end_turn_cleanup(Seat::North, &mut outcomes)
        .expect("end-turn cleanup");
    assert_eq!(
        game.position.players[seat_index(Seat::North)].air_thresholds_cast_this_turn,
        Some(0)
    );
    assert_eq!(
        game.position.players[seat_index(Seat::South)].air_thresholds_cast_this_turn,
        Some(0)
    );
}

pub fn rule_catalog_0731_post_action_terminal_event_should_follow_magic_completion() {
    let mut events = vec![
        ("magic-cast".to_owned(), Value::Null),
        ("magic-resolved".to_owned(), Value::Null),
    ];
    let mut outcomes = OutcomeLog::Record(&mut events);
    let settlement_start = outcomes.len();
    outcomes.push("minion-died", || Value::Null);
    outcomes.push("game-ended", || Value::Null);
    outcomes.move_tail_before_completion(settlement_start);

    assert_eq!(
        events
            .iter()
            .map(|(event_type, _)| event_type.as_str())
            .collect::<Vec<_>>(),
        ["magic-cast", "minion-died", "magic-resolved", "game-ended",]
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "one direct payment proof keeps self-play admission and zero/one-card legality together"
)]
pub fn rule_catalog_0729_alternate_summon_payments_should_be_admitted_and_require_their_costs() {
    let discard_manifest = selfplay_manifest_with(417, |manifest| {
        for ordinal in 1..=50 {
            manifest["cards"][format!("north-spell-{ordinal}")]["discardRandomCardInsteadOfMana"] =
                json!(true);
        }
    });
    Game::from_manifest_json(&discard_manifest)
        .expect("valid random-discard manifest")
        .ensure_selfplay_supported()
        .expect("random-discard payment is self-play safe");

    let sacrifice_manifest = selfplay_manifest_with(417, |manifest| {
        manifest["cards"]["north-spell-1"]["sacrificeMinionAtSummoningLocationForManaDiscount"] =
            json!(2);
    });
    Game::from_manifest_json(&sacrifice_manifest)
        .expect("valid sacrifice-payment manifest")
        .ensure_selfplay_supported()
        .expect("sacrifice-discount payment is self-play safe");

    let mut game = Game::from_manifest_json(&discard_manifest).expect("valid Aramos game");
    let cell = Cell::parse("C4").expect("C4");
    let north = &mut game.position.players[seat_index(Seat::North)];
    let site_card = north.hand_atlas.remove(0);
    north.atlas.extend(std::mem::take(&mut north.hand_atlas));
    let aramos = north.hand_spellbook.remove(0);
    north
        .spellbook
        .extend(std::mem::take(&mut north.hand_spellbook));
    let aramos_instance_id = aramos.instance_id.clone();
    north.hand_spellbook.push(aramos);
    north.avatar.location = cell;
    north.domain_established = true;
    north.mana = 0;
    game.position.sites[cell.index()] = Some(SitePosition {
        card: site_card,
        controller: Seat::North,
        last_flight_turn: None,
        warded: false,
    });
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.phase = Phase::Main;

    assert!(
        !game
            .legal_actions()
            .expect("actions without a payment card")
            .iter()
            .any(|action| matches!(
                action.descriptor,
                ActionDescriptor::SummonMinion {
                    payment_mode: Some(SummonPaymentMode::RandomCardDiscard),
                    ..
                }
            ))
    );

    let only_payment_card = game.position.players[seat_index(Seat::North)]
        .atlas
        .pop()
        .expect("one Atlas payment card");
    let payment_instance_id = only_payment_card.instance_id.clone();
    game.position.players[seat_index(Seat::North)]
        .hand_atlas
        .push(only_payment_card);
    game.position.players[seat_index(Seat::North)].mana = 1;
    let payment_actions = game.legal_actions().expect("actions with one payment card");
    assert!(payment_actions.iter().any(|action| matches!(
        action.descriptor,
        ActionDescriptor::SummonMinion {
            mana_cost: 1,
            payment_mode: None,
            ..
        }
    )));
    let action = payment_actions
        .into_iter()
        .find(|action| {
            matches!(
                &action.descriptor,
                ActionDescriptor::SummonMinion {
                    card_instance_id,
                    payment_mode: Some(SummonPaymentMode::RandomCardDiscard),
                    ..
                } if *card_instance_id == aramos_instance_id
            )
        })
        .expect("random-discard summon");
    let (outcomes, random_draws) = game
        .apply_action_recorded(&action)
        .expect("issued random-discard summon");

    assert_eq!(random_draws.len(), 1);
    assert_eq!(random_draws[0].domain.exclusive_maximum, 1);
    assert_eq!(random_draws[0].domain.kind, "card_index_candidate");
    assert_eq!(random_draws[0].purpose, "summon_random_card_discard_cost");
    assert_eq!(
        outcomes
            .iter()
            .map(|(event_type, _)| event_type.as_str())
            .collect::<Vec<_>>(),
        ["card-discarded", "minion-summoned"]
    );
    assert_eq!(outcomes[0].1["instanceId"], payment_instance_id.as_str());
    assert_eq!(outcomes[0].1["zone"], "atlas");
    assert!(
        game.position.players[seat_index(Seat::North)]
            .cemetery
            .iter()
            .any(|card| card.instance_id == payment_instance_id)
    );
    assert_eq!(game.position.players[seat_index(Seat::North)].mana, 1);
}

fn burrow_target_bury_manifest(extra: &[(&str, Value)]) -> String {
    let extra = extra.to_vec();
    selfplay_manifest_with(31, move |manifest| {
        for ordinal in 1..=50 {
            manifest["cards"][format!("north-spell-{ordinal}")] = json!({
                "burrowTargetMinionOrArtifact": true,
                "cardType": "magic",
                "manaCost": 0,
                "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
            });
        }
        for (field, value) in &extra {
            manifest["cards"]["south-spell-1"][*field] = value.clone();
        }
    })
}

fn assert_burrow_target_manifest_admits(extra: &[(&str, Value)], label: &str) {
    Game::from_manifest_json(&burrow_target_bury_manifest(extra))
        .unwrap_or_else(|_| panic!("valid {label} manifest"))
        .ensure_selfplay_supported()
        .unwrap_or_else(|_| panic!("{label} is self-play safe"));
}

pub fn rule_catalog_2533_burrow_magic_admits_ordinary_and_movement_keyword_minions() {
    for (extra, label) in [
        (&[] as &[(&str, Value)], "ordinary minion Bury"),
        (&[("burrowing", json!(true))], "Burrowing minion Bury"),
        (&[("submerge", json!(true))], "Submerge minion Bury"),
        (&[("waterbound", json!(true))], "Waterbound minion Bury"),
        (&[("landbound", json!(true))], "Landbound minion Bury"),
        (&[("voidwalk", json!(true))], "Voidwalk minion Bury"),
    ] {
        assert_burrow_target_manifest_admits(extra, label);
    }
}

pub fn rule_catalog_2534_burrow_magic_admits_start_turn_trigger_minion_slices() {
    for (extra, label) in [
        (
            &[
                (
                    "atStartOfControllerTurnTeleportToRandomSiteOrVoid",
                    json!(true),
                ),
                ("voidwalk", json!(true)),
            ] as &[(&str, Value)],
            "start-turn random teleport",
        ),
        (
            &[("atStartOfControllerTurnDrawSpells", json!(1))],
            "start-turn draw spells",
        ),
        (
            &[("atStartOfControllerTurnDrawSites", json!(1))],
            "start-turn draw sites",
        ),
        (
            &[("atStartOfControllerTurnLureNearbyEnemyMinion", json!(true))],
            "start-turn lure",
        ),
        (
            &[("atStartOfControllerTurnMillSpells", json!(1))],
            "start-turn mill spells",
        ),
        (
            &[("atStartOfControllerTurnMillSites", json!(1))],
            "start-turn mill sites",
        ),
    ] {
        assert_burrow_target_manifest_admits(extra, label);
    }
}

pub fn rule_catalog_2535_burrow_magic_admits_deathrite_library_minion_slices() {
    for (extra, label) in [
        (
            &[("deathriteDrawSpells", json!(true))] as &[(&str, Value)],
            "Deathrite spell draw",
        ),
        (
            &[("deathriteMillSpells", json!(true))],
            "Deathrite spell mill",
        ),
        (
            &[("deathriteMillSites", json!(true))],
            "Deathrite site mill",
        ),
    ] {
        assert_burrow_target_manifest_admits(extra, label);
    }
}

pub fn rule_catalog_2536_burrow_magic_admits_end_turn_and_forced_attack_minion_slices() {
    for (extra, label) in [
        (
            &[("atEndOfControllerTurnControllerGainsLife", json!(2))] as &[(&str, Value)],
            "end-turn controller life gain",
        ),
        (
            &[("atEndOfControllerTurnControllerLosesLife", json!(2))],
            "end-turn controller life loss",
        ),
        (
            &[("doesNotUntapDuringControllersStartPhase", json!(true))],
            "does not untap during Start Phase",
        ),
        (
            &[("mustAttackAUnitIfAble", json!(true))],
            "must attack a unit if able",
        ),
        (
            &[("enemiesMustAttackThisIfAble", json!(true))],
            "enemies must attack this if able",
        ),
    ] {
        assert_burrow_target_manifest_admits(extra, label);
    }
}

pub fn rule_catalog_2537_burrow_magic_admits_common_artifact_bearer_modifiers() {
    let artifact_manifest = |artifact: &Value, burrows: bool| {
        selfplay_manifest_with(31, |manifest| {
            manifest["cards"]["south-spell-1"] = artifact.clone();
            if burrows {
                for ordinal in 1..=50 {
                    manifest["cards"][format!("north-spell-{ordinal}")] = json!({
                        "burrowTargetMinionOrArtifact": true,
                        "cardType": "magic",
                        "manaCost": 0,
                        "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
                    });
                }
            }
        })
    };
    let power_artifact = json!({
        "cardType": "artifact",
        "grantsBearerPower": 2,
        "manaCost": 0,
        "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
    });
    Game::from_manifest_json(&artifact_manifest(&power_artifact, false))
        .expect("valid power Artifact manifest")
        .ensure_selfplay_supported()
        .expect("power Artifacts are self-play safe");
    Game::from_manifest_json(&artifact_manifest(&power_artifact, true))
        .expect("valid Bury plus Artifact manifest")
        .ensure_selfplay_supported()
        .expect("Bury with power Artifacts is self-play safe");

    let lethal_artifact = json!({
        "cardType": "artifact",
        "grantsBearerLethal": true,
        "manaCost": 0,
        "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
    });
    Game::from_manifest_json(&artifact_manifest(&lethal_artifact, false))
        .expect("valid Lethal Artifact manifest")
        .ensure_selfplay_supported()
        .expect("Lethal Artifacts are self-play safe");
    Game::from_manifest_json(&artifact_manifest(&lethal_artifact, true))
        .expect("valid Bury plus Lethal Artifact manifest")
        .ensure_selfplay_supported()
        .expect("Bury with Lethal Artifacts is self-play safe");

    let nearby_must_attack_artifact = json!({
        "cardType": "artifact",
        "manaCost": 0,
        "nearbyMinionsMustAttackIfAble": true,
        "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
    });
    Game::from_manifest_json(&artifact_manifest(&nearby_must_attack_artifact, false))
        .expect("valid nearby-must-attack Artifact manifest")
        .ensure_selfplay_supported()
        .expect("nearby-must-attack Artifacts are self-play safe");
    let nearby_double_artifact = json!({
        "cardType": "artifact",
        "manaCost": 0,
        "nearbyStrikesAgainstUnitsDealDoubleDamage": true,
        "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
    });
    Game::from_manifest_json(&artifact_manifest(&nearby_double_artifact, false))
        .expect("valid nearby-double-strike Artifact manifest")
        .ensure_selfplay_supported()
        .expect("nearby double-strike Artifacts are self-play safe");
    let mask_artifact = json!({
        "cardType": "artifact",
        "manaCost": 0,
        "nearbyMinionsMustAttackIfAble": true,
        "nearbyStrikesAgainstUnitsDealDoubleDamage": true,
        "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
    });
    Game::from_manifest_json(&artifact_manifest(&mask_artifact, false))
        .expect("valid composed Mask Artifact manifest")
        .ensure_selfplay_supported()
        .expect("composed nearby-must-attack and double-strike Artifacts are self-play safe");
}

pub fn rule_catalog_2538_burrow_magic_admits_cave_in_area_burrow_slices() {
    let cave_in = selfplay_manifest_with(31, |manifest| {
        for ordinal in 1..=50 {
            manifest["cards"][format!("north-spell-{ordinal}")] = json!({
                "burrowAllMinionsAndArtifactsAtTargetLandSite": true,
                "cardType": "magic",
                "manaCost": 0,
                "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
            });
        }
    });
    Game::from_manifest_json(&cave_in)
        .expect("valid Cave-In manifest")
        .ensure_selfplay_supported()
        .expect("artifact-free Cave-In is self-play safe");

    let power_artifact = json!({
        "cardType": "artifact",
        "grantsBearerPower": 2,
        "manaCost": 0,
        "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
    });
    let cave_in_with_artifact = selfplay_manifest_with(31, |manifest| {
        for ordinal in 1..=50 {
            manifest["cards"][format!("north-spell-{ordinal}")] = json!({
                "burrowAllMinionsAndArtifactsAtTargetLandSite": true,
                "cardType": "magic",
                "manaCost": 0,
                "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
            });
        }
        manifest["cards"]["south-spell-1"] = power_artifact;
    });
    Game::from_manifest_json(&cave_in_with_artifact)
        .expect("valid Cave-In plus Artifact manifest")
        .ensure_selfplay_supported()
        .expect("Cave-In with power Artifacts is self-play safe");
}

pub fn rule_catalog_0730_burrow_magic_admits_minion_slices_and_rejects_unmodeled_cards() {
    rule_catalog_2533_burrow_magic_admits_ordinary_and_movement_keyword_minions();
    rule_catalog_2534_burrow_magic_admits_start_turn_trigger_minion_slices();
    rule_catalog_2535_burrow_magic_admits_deathrite_library_minion_slices();
    rule_catalog_2536_burrow_magic_admits_end_turn_and_forced_attack_minion_slices();
    rule_catalog_2537_burrow_magic_admits_common_artifact_bearer_modifiers();
    rule_catalog_2538_burrow_magic_admits_cave_in_area_burrow_slices();
}

#[expect(
    clippy::too_many_lines,
    reason = "one admission matrix keeps every Blink slice and common modifier visible"
)]
pub fn rule_catalog_0733_blink_magic_admits_minion_slices_and_common_modifiers() {
    let blink_manifest = |extra: &[(&str, Value)]| {
        let extra = extra.to_vec();
        selfplay_manifest_with(31, move |manifest| {
            for ordinal in 1..=50 {
                manifest["cards"][format!("north-spell-{ordinal}")] = json!({
                    "cardType": "magic",
                    "manaCost": 0,
                    "teleportNearbyAllyThenDrawCard": true,
                    "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
                });
            }
            for (field, value) in &extra {
                manifest["cards"]["south-spell-1"][*field] = value.clone();
            }
        })
    };
    Game::from_manifest_json(&blink_manifest(&[]))
        .expect("valid Blink manifest")
        .ensure_selfplay_supported()
        .expect("ordinary minion Blink is self-play safe");
    Game::from_manifest_json(&blink_manifest(&[("burrowing", json!(true))]))
        .expect("valid Burrowing manifest")
        .ensure_selfplay_supported()
        .expect("Burrowing minion Blink is self-play safe");
    Game::from_manifest_json(&blink_manifest(&[("submerge", json!(true))]))
        .expect("valid Submerge manifest")
        .ensure_selfplay_supported()
        .expect("Submerge minion Blink is self-play safe");
    Game::from_manifest_json(&blink_manifest(&[("waterbound", json!(true))]))
        .expect("valid Waterbound manifest")
        .ensure_selfplay_supported()
        .expect("Waterbound minion Blink is self-play safe");
    Game::from_manifest_json(&blink_manifest(&[("landbound", json!(true))]))
        .expect("valid Landbound manifest")
        .ensure_selfplay_supported()
        .expect("Landbound minion Blink is self-play safe");
    Game::from_manifest_json(&blink_manifest(&[("voidwalk", json!(true))]))
        .expect("valid Voidwalk manifest")
        .ensure_selfplay_supported()
        .expect("Voidwalk minion Blink is self-play safe");
    Game::from_manifest_json(&blink_manifest(&[
        (
            "atStartOfControllerTurnTeleportToRandomSiteOrVoid",
            json!(true),
        ),
        ("voidwalk", json!(true)),
    ]))
    .expect("valid random teleport manifest")
    .ensure_selfplay_supported()
    .expect("start-turn random teleport is self-play safe");
    Game::from_manifest_json(&blink_manifest(&[(
        "atStartOfControllerTurnDrawSpells",
        json!(1),
    )]))
    .expect("valid start-turn draw manifest")
    .ensure_selfplay_supported()
    .expect("start-turn draw spells is self-play safe");
    Game::from_manifest_json(&blink_manifest(&[(
        "atStartOfControllerTurnDrawSites",
        json!(1),
    )]))
    .expect("valid start-turn Atlas draw manifest")
    .ensure_selfplay_supported()
    .expect("start-turn draw sites is self-play safe");
    Game::from_manifest_json(&blink_manifest(&[(
        "atStartOfControllerTurnLureNearbyEnemyMinion",
        json!(true),
    )]))
    .expect("valid start-turn lure manifest")
    .ensure_selfplay_supported()
    .expect("start-turn lure is self-play safe");
    Game::from_manifest_json(&blink_manifest(&[(
        "atStartOfControllerTurnMillSpells",
        json!(1),
    )]))
    .expect("valid start-turn mill manifest")
    .ensure_selfplay_supported()
    .expect("start-turn mill spells is self-play safe");
    Game::from_manifest_json(&blink_manifest(&[(
        "atStartOfControllerTurnMillSites",
        json!(1),
    )]))
    .expect("valid start-turn Atlas mill manifest")
    .ensure_selfplay_supported()
    .expect("start-turn mill sites is self-play safe");
    Game::from_manifest_json(&blink_manifest(&[("deathriteDrawSpells", json!(true))]))
        .expect("valid Deathrite spell-draw manifest")
        .ensure_selfplay_supported()
        .expect("Deathrite spell draw is self-play safe");
    Game::from_manifest_json(&blink_manifest(&[("deathriteMillSpells", json!(true))]))
        .expect("valid Deathrite spell-mill manifest")
        .ensure_selfplay_supported()
        .expect("Deathrite spell mill is self-play safe");
    Game::from_manifest_json(&blink_manifest(&[("deathriteMillSites", json!(true))]))
        .expect("valid Deathrite site-mill manifest")
        .ensure_selfplay_supported()
        .expect("Deathrite site mill is self-play safe");
    Game::from_manifest_json(&blink_manifest(&[(
        "atEndOfControllerTurnControllerGainsLife",
        json!(2),
    )]))
    .expect("valid end-turn life-gain manifest")
    .ensure_selfplay_supported()
    .expect("end-turn controller life gain is self-play safe");
    Game::from_manifest_json(&blink_manifest(&[(
        "atEndOfControllerTurnControllerLosesLife",
        json!(2),
    )]))
    .expect("valid end-turn life-loss manifest")
    .ensure_selfplay_supported()
    .expect("end-turn controller life loss is self-play safe");
    Game::from_manifest_json(&blink_manifest(&[(
        "doesNotUntapDuringControllersStartPhase",
        json!(true),
    )]))
    .expect("valid does-not-untap manifest")
    .ensure_selfplay_supported()
    .expect("does not untap during Start Phase is self-play safe");
    Game::from_manifest_json(&blink_manifest(&[("mustAttackAUnitIfAble", json!(true))]))
        .expect("valid must-attack manifest")
        .ensure_selfplay_supported()
        .expect("must attack a unit if able is self-play safe");
    Game::from_manifest_json(&blink_manifest(&[(
        "enemiesMustAttackThisIfAble",
        json!(true),
    )]))
    .expect("valid forced-attack source manifest")
    .ensure_selfplay_supported()
    .expect("enemies must attack this if able is self-play safe");

    let power_artifact = json!({
        "cardType": "artifact",
        "grantsBearerPower": 2,
        "manaCost": 0,
        "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
    });
    let artifact_manifest = |artifact: &Value, blinks: bool| {
        selfplay_manifest_with(31, |manifest| {
            manifest["cards"]["south-spell-1"] = artifact.clone();
            if blinks {
                for ordinal in 1..=50 {
                    manifest["cards"][format!("north-spell-{ordinal}")] = json!({
                        "cardType": "magic",
                        "manaCost": 0,
                        "teleportNearbyAllyThenDrawCard": true,
                        "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
                    });
                }
            }
        })
    };
    Game::from_manifest_json(&artifact_manifest(&power_artifact, false))
        .expect("valid power Artifact manifest")
        .ensure_selfplay_supported()
        .expect("power Artifacts are self-play safe");
    Game::from_manifest_json(&artifact_manifest(&power_artifact, true))
        .expect("valid Blink plus Artifact manifest")
        .ensure_selfplay_supported()
        .expect("Blink with power Artifacts is self-play safe");

    let lethal_artifact = json!({
        "cardType": "artifact",
        "grantsBearerLethal": true,
        "manaCost": 0,
        "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
    });
    Game::from_manifest_json(&artifact_manifest(&lethal_artifact, false))
        .expect("valid Lethal Artifact manifest")
        .ensure_selfplay_supported()
        .expect("Lethal Artifacts are self-play safe");
    Game::from_manifest_json(&artifact_manifest(&lethal_artifact, true))
        .expect("valid Blink plus Lethal Artifact manifest")
        .ensure_selfplay_supported()
        .expect("Blink with Lethal Artifacts is self-play safe");

    let nearby_must_attack_artifact = json!({
        "cardType": "artifact",
        "manaCost": 0,
        "nearbyMinionsMustAttackIfAble": true,
        "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
    });
    Game::from_manifest_json(&artifact_manifest(&nearby_must_attack_artifact, false))
        .expect("valid nearby-must-attack Artifact manifest")
        .ensure_selfplay_supported()
        .expect("nearby-must-attack Artifacts are self-play safe");
    let nearby_double_artifact = json!({
        "cardType": "artifact",
        "manaCost": 0,
        "nearbyStrikesAgainstUnitsDealDoubleDamage": true,
        "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
    });
    Game::from_manifest_json(&artifact_manifest(&nearby_double_artifact, false))
        .expect("valid nearby-double-strike Artifact manifest")
        .ensure_selfplay_supported()
        .expect("nearby double-strike Artifacts are self-play safe");
    let mask_artifact = json!({
        "cardType": "artifact",
        "manaCost": 0,
        "nearbyMinionsMustAttackIfAble": true,
        "nearbyStrikesAgainstUnitsDealDoubleDamage": true,
        "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
    });
    Game::from_manifest_json(&artifact_manifest(&mask_artifact, false))
        .expect("valid composed Mask Artifact manifest")
        .ensure_selfplay_supported()
        .expect("composed nearby-must-attack and double-strike Artifacts are self-play safe");
}

#[expect(
    clippy::too_many_lines,
    reason = "one admission matrix keeps every grant-combat-modifier slice and minion modifier visible"
)]
pub fn rule_catalog_0734_grant_combat_modifier_magic_admits_common_minion_slices() {
    let grant_manifest = |grant: Value, extra: &[(&str, Value)]| {
        let extra = extra.to_vec();
        selfplay_manifest_with(31, move |manifest| {
            for ordinal in 1..=50 {
                let mut spell = json!({
                    "cardType": "magic",
                    "manaCost": 0,
                    "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
                });
                if let Some(spell_object) = spell.as_object_mut() {
                    spell_object.extend(grant.as_object().expect("grant Magic facts").clone());
                }
                manifest["cards"][format!("north-spell-{ordinal}")] = spell;
            }
            for (field, value) in &extra {
                manifest["cards"]["south-spell-1"][*field] = value.clone();
            }
        })
    };
    let grant_effects: &[(&str, Value)] = &[
        ("grant-charge", json!({ "grantChargeToAllyThisTurn": true })),
        (
            "grant-first-strike",
            json!({ "grantFirstStrikeToAllyThisTurn": true }),
        ),
        ("grant-ranged", json!({ "grantRangedToAllyThisTurn": true })),
        (
            "grant-airborne",
            json!({ "grantAirborneToAllyThisTurn": true }),
        ),
        ("grant-power-two", json!({ "grantPowerToAllyThisTurn": 2 })),
        ("grant-lethal", json!({ "grantLethalToAllyThisTurn": true })),
        (
            "grant-double-damage-next-strike",
            json!({ "grantDoubleDamageToAllyNextStrikeThisTurn": true }),
        ),
    ];
    let minion_slices: &[(&str, &[(&str, Value)])] = &[
        ("ordinary minion", &[]),
        ("Burrowing minion", &[("burrowing", json!(true))]),
        ("Submerge minion", &[("submerge", json!(true))]),
        ("Waterbound minion", &[("waterbound", json!(true))]),
        ("Landbound minion", &[("landbound", json!(true))]),
        ("Voidwalk minion", &[("voidwalk", json!(true))]),
        (
            "start-turn random teleport",
            &[
                (
                    "atStartOfControllerTurnTeleportToRandomSiteOrVoid",
                    json!(true),
                ),
                ("voidwalk", json!(true)),
            ],
        ),
        (
            "start-turn draw spells",
            &[("atStartOfControllerTurnDrawSpells", json!(1))],
        ),
        (
            "start-turn draw sites",
            &[("atStartOfControllerTurnDrawSites", json!(1))],
        ),
        (
            "start-turn lure",
            &[("atStartOfControllerTurnLureNearbyEnemyMinion", json!(true))],
        ),
        (
            "start-turn mill spells",
            &[("atStartOfControllerTurnMillSpells", json!(1))],
        ),
        (
            "start-turn mill sites",
            &[("atStartOfControllerTurnMillSites", json!(1))],
        ),
        (
            "Deathrite spell draw",
            &[("deathriteDrawSpells", json!(true))],
        ),
        (
            "Deathrite spell mill",
            &[("deathriteMillSpells", json!(true))],
        ),
        (
            "Deathrite site mill",
            &[("deathriteMillSites", json!(true))],
        ),
        (
            "end-turn controller life gain",
            &[("atEndOfControllerTurnControllerGainsLife", json!(2))],
        ),
        (
            "end-turn controller life loss",
            &[("atEndOfControllerTurnControllerLosesLife", json!(2))],
        ),
        (
            "does not untap during Start Phase",
            &[("doesNotUntapDuringControllersStartPhase", json!(true))],
        ),
        (
            "must attack a unit if able",
            &[("mustAttackAUnitIfAble", json!(true))],
        ),
        (
            "enemies must attack this if able",
            &[("enemiesMustAttackThisIfAble", json!(true))],
        ),
    ];
    for (grant_label, grant) in grant_effects {
        for (slice_label, extra) in minion_slices {
            Game::from_manifest_json(&grant_manifest(grant.clone(), extra))
                .unwrap_or_else(|error| {
                    panic!("valid {grant_label} manifest with {slice_label}: {error:?}")
                })
                .ensure_selfplay_supported()
                .unwrap_or_else(|error| {
                    panic!("{grant_label} with {slice_label} is self-play safe: {error:?}")
                });
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one admission matrix keeps every control slice and deck-card modifier visible"
)]
pub fn rule_catalog_0735_control_magic_admits_common_minion_slices() {
    let control_manifest = |control: Value, extra: &[(&str, Value)]| {
        let extra = extra.to_vec();
        selfplay_manifest_with(31, move |manifest| {
            for ordinal in 1..=50 {
                let mut spell = json!({
                    "cardType": "magic",
                    "manaCost": 0,
                    "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
                });
                if let Some(spell_object) = spell.as_object_mut() {
                    spell_object.extend(control.as_object().expect("control Magic facts").clone());
                }
                manifest["cards"][format!("north-spell-{ordinal}")] = spell;
            }
            for (field, value) in &extra {
                manifest["cards"]["south-spell-1"][*field] = value.clone();
            }
        })
    };
    let this_turn = json!({ "gainControlOfTargetEnemyMinionThisTurn": true });
    let until_stealth_lost = json!({ "gainControlOfTargetEnemyMinionUntilStealthLost": true });
    let nearby = json!({ "gainControlOfTargetNearbyMinion": true });
    let minion_slices: &[(&str, &[(&str, Value)])] = &[
        ("ordinary minion", &[]),
        ("Burrowing minion", &[("burrowing", json!(true))]),
        ("Submerge minion", &[("submerge", json!(true))]),
        ("Waterbound minion", &[("waterbound", json!(true))]),
        ("Landbound minion", &[("landbound", json!(true))]),
        ("Voidwalk minion", &[("voidwalk", json!(true))]),
        (
            "start-turn random teleport",
            &[
                (
                    "atStartOfControllerTurnTeleportToRandomSiteOrVoid",
                    json!(true),
                ),
                ("voidwalk", json!(true)),
            ],
        ),
        (
            "start-turn draw spells",
            &[("atStartOfControllerTurnDrawSpells", json!(1))],
        ),
        (
            "start-turn draw sites",
            &[("atStartOfControllerTurnDrawSites", json!(1))],
        ),
        (
            "start-turn lure",
            &[("atStartOfControllerTurnLureNearbyEnemyMinion", json!(true))],
        ),
        (
            "start-turn mill spells",
            &[("atStartOfControllerTurnMillSpells", json!(1))],
        ),
        (
            "start-turn mill sites",
            &[("atStartOfControllerTurnMillSites", json!(1))],
        ),
        (
            "Deathrite spell draw",
            &[("deathriteDrawSpells", json!(true))],
        ),
        (
            "Deathrite spell mill",
            &[("deathriteMillSpells", json!(true))],
        ),
        (
            "Deathrite site mill",
            &[("deathriteMillSites", json!(true))],
        ),
        (
            "end-turn controller life gain",
            &[("atEndOfControllerTurnControllerGainsLife", json!(2))],
        ),
        (
            "end-turn controller life loss",
            &[("atEndOfControllerTurnControllerLosesLife", json!(2))],
        ),
        (
            "does not untap during Start Phase",
            &[("doesNotUntapDuringControllersStartPhase", json!(true))],
        ),
        (
            "must attack a unit if able",
            &[("mustAttackAUnitIfAble", json!(true))],
        ),
        (
            "enemies must attack this if able",
            &[("enemiesMustAttackThisIfAble", json!(true))],
        ),
    ];
    for (control_label, control) in [
        ("this-turn enemy control", &this_turn),
        ("stealth-bound enemy control", &until_stealth_lost),
        ("nearby minion control", &nearby),
    ] {
        for (slice_label, extra) in minion_slices {
            Game::from_manifest_json(&control_manifest(control.clone(), extra))
                .unwrap_or_else(|error| {
                    panic!("valid {control_label} manifest with {slice_label}: {error:?}")
                })
                .ensure_selfplay_supported()
                .unwrap_or_else(|error| {
                    panic!("{control_label} with {slice_label} is self-play safe: {error:?}")
                });
        }
    }

    let power_artifact = json!({
        "cardType": "artifact",
        "grantsBearerPower": 2,
        "manaCost": 0,
        "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
    });
    let artifact_manifest = |artifact: &Value, control: &Value| {
        selfplay_manifest_with(31, |manifest| {
            manifest["cards"]["south-spell-1"] = artifact.clone();
            for ordinal in 1..=50 {
                let mut spell = json!({
                    "cardType": "magic",
                    "manaCost": 0,
                    "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
                });
                if let Some(spell_object) = spell.as_object_mut() {
                    spell_object.extend(control.as_object().expect("control Magic facts").clone());
                }
                manifest["cards"][format!("north-spell-{ordinal}")] = spell;
            }
        })
    };
    for (control_label, control) in [
        ("this-turn enemy control", &this_turn),
        ("stealth-bound enemy control", &until_stealth_lost),
        ("nearby minion control", &nearby),
    ] {
        Game::from_manifest_json(&artifact_manifest(&power_artifact, control))
            .unwrap_or_else(|error| {
                panic!("valid power Artifact manifest for {control_label}: {error:?}")
            })
            .ensure_selfplay_supported()
            .unwrap_or_else(|error| {
                panic!("power Artifacts with {control_label} are self-play safe: {error:?}")
            });

        let lethal_artifact = json!({
            "cardType": "artifact",
            "grantsBearerLethal": true,
            "manaCost": 0,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
        Game::from_manifest_json(&artifact_manifest(&lethal_artifact, control))
            .unwrap_or_else(|error| {
                panic!("valid Lethal Artifact manifest for {control_label}: {error:?}")
            })
            .ensure_selfplay_supported()
            .unwrap_or_else(|error| {
                panic!("Lethal Artifacts with {control_label} are self-play safe: {error:?}")
            });

        let nearby_must_attack_artifact = json!({
            "cardType": "artifact",
            "manaCost": 0,
            "nearbyMinionsMustAttackIfAble": true,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
        Game::from_manifest_json(&artifact_manifest(&nearby_must_attack_artifact, control))
                .unwrap_or_else(|error| {
                    panic!(
                        "valid nearby-must-attack Artifact manifest for {control_label}: {error:?}"
                    )
                })
                .ensure_selfplay_supported()
                .unwrap_or_else(|error| {
                    panic!(
                        "nearby-must-attack Artifacts with {control_label} are self-play safe: {error:?}"
                    )
                });

        let nearby_double_artifact = json!({
            "cardType": "artifact",
            "manaCost": 0,
            "nearbyStrikesAgainstUnitsDealDoubleDamage": true,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
        Game::from_manifest_json(&artifact_manifest(&nearby_double_artifact, control))
                .unwrap_or_else(|error| {
                    panic!(
                        "valid nearby-double-strike Artifact manifest for {control_label}: {error:?}"
                    )
                })
                .ensure_selfplay_supported()
                .unwrap_or_else(|error| {
                    panic!(
                        "nearby double-strike Artifacts with {control_label} are self-play safe: {error:?}"
                    )
                });

        let mask_artifact = json!({
            "cardType": "artifact",
            "manaCost": 0,
            "nearbyMinionsMustAttackIfAble": true,
            "nearbyStrikesAgainstUnitsDealDoubleDamage": true,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
        Game::from_manifest_json(&artifact_manifest(&mask_artifact, control))
                .unwrap_or_else(|error| {
                    panic!("valid composed Mask Artifact manifest for {control_label}: {error:?}")
                })
                .ensure_selfplay_supported()
                .unwrap_or_else(|error| {
                    panic!(
                        "composed nearby-must-attack and double-strike Artifacts with {control_label} are self-play safe: {error:?}"
                    )
                });
    }
}

pub fn rule_catalog_0732_ordered_terminal_cleanup_should_omit_resolved_chain_magic() {
    let mut game = chain_cleanup_terminal_game();
    chain_cleanup_run_terminal_cleanup(&mut game);

    chain_cleanup_assert_pending_chain_magic_omitted(&game);
    assert_eq!(game.position.phase, Phase::Terminal);
}

fn chain_cleanup_terminal_game() -> Game {
    let manifest = selfplay_manifest_with(31, |_| {});
    Game::from_manifest_json(&manifest).expect("valid chain cleanup game")
}

fn chain_cleanup_terminal_win() -> TerminalResult {
    TerminalResult::Win {
        loser: Seat::South,
        reason: WinReason::AvatarDefeated,
        winner: Seat::North,
    }
}

fn chain_cleanup_run_terminal_cleanup(game: &mut Game) {
    game.position.pending_chain_magic = PendingField::Resolved;
    game.position.phase = Phase::TriggerOrder;
    game.position.terminal = Some(chain_cleanup_terminal_win());
    game.clear_ordered_terminal_continuations();
}

fn chain_cleanup_assert_pending_chain_magic_omitted(game: &Game) {
    assert_eq!(game.position.pending_chain_magic, PendingField::Absent);
    assert!(
        game.authoritative_state()
            .get("pendingChainMagic")
            .is_none(),
        "authoritative state must omit pendingChainMagic instead of serializing null"
    );
}

pub fn rule_catalog_2553_resolved_chain_magic_stays_omitted_after_terminal_state_reserializes() {
    let mut game = chain_cleanup_terminal_game();
    chain_cleanup_run_terminal_cleanup(&mut game);
    chain_cleanup_assert_pending_chain_magic_omitted(&game);
    game.position.state_version += 3;
    game.position.turn_number += 2;
    chain_cleanup_assert_pending_chain_magic_omitted(&game);
}

pub fn rule_catalog_2554_terminal_cleanup_without_resolved_chain_magic_keeps_pending_chain_magic_absent()
 {
    let mut game = chain_cleanup_terminal_game();
    assert_eq!(game.position.pending_chain_magic, PendingField::Absent);
    game.position.phase = Phase::TriggerOrder;
    game.position.terminal = Some(chain_cleanup_terminal_win());
    game.clear_ordered_terminal_continuations();
    chain_cleanup_assert_pending_chain_magic_omitted(&game);
}

pub fn rule_catalog_2555_terminal_cleanup_omits_resolved_chain_magic_alongside_other_resolved_continuations()
 {
    let mut game = chain_cleanup_terminal_game();
    game.position.pending_chain_magic = PendingField::Resolved;
    game.position.pending_basic_movement = PendingField::Resolved;
    game.position.pending_ranged_step = PendingField::Resolved;
    game.position.phase = Phase::TriggerOrder;
    game.position.terminal = Some(chain_cleanup_terminal_win());
    game.clear_ordered_terminal_continuations();
    chain_cleanup_assert_pending_chain_magic_omitted(&game);
    let snapshot = game.authoritative_state();
    assert!(snapshot.get("pendingBasicMovement").is_none());
    assert!(snapshot.get("pendingRangedStep").is_none());
}

pub fn rule_catalog_2556_terminal_cleanup_omits_resolved_chain_magic_after_multi_hop_staging() {
    let mut game = chain_cleanup_terminal_game();
    let first = identity_hash(&json!({ "fixture": "chain-cleanup-first-hop" }))
        .expect("first hop identity");
    let second = identity_hash(&json!({ "fixture": "chain-cleanup-second-hop" }))
        .expect("second hop identity");
    game.position.pending_chain_magic = PendingField::Pending(PendingChainMagic {
        card_id: CardId(0),
        card_instance_id: identity_hash(&json!({ "fixture": "chain-cleanup-spell" }))
            .expect("chain spell identity"),
        caster_instance_id: identity_hash(&json!({ "fixture": "chain-cleanup-caster" }))
            .expect("caster identity"),
        discard_card_instance_id: None,
        seat: Seat::North,
        targets: vec![
            UnitTarget::Minion {
                seat: Seat::South,
                instance_id: first.clone(),
            },
            UnitTarget::Minion {
                seat: Seat::South,
                instance_id: second,
            },
        ],
    });
    game.position.pending_chain_magic = PendingField::Resolved;
    chain_cleanup_run_terminal_cleanup(&mut game);
    chain_cleanup_assert_pending_chain_magic_omitted(&game);
}

pub fn rule_catalog_2557_terminal_cleanup_omits_resolved_chain_magic_while_other_continuations_stay_pending()
 {
    let mut game = chain_cleanup_terminal_game();
    game.position.pending_chain_magic = PendingField::Resolved;
    game.position.pending_basic_movement = PendingField::Pending(PendingBasicMovement {
        path: vec![Location {
            cell: Cell::parse("C4").expect("C4"),
            region: Region::Surface,
        }],
        path_index: 0,
        purpose: BasicMovementPurpose::MoveAndAttack,
        ranged_strike_used: false,
        seat: Seat::North,
        source_instance_id: identity_hash(&json!({ "fixture": "chain-cleanup-mover" }))
            .expect("mover identity"),
    });
    game.position.phase = Phase::TriggerOrder;
    game.position.terminal = Some(chain_cleanup_terminal_win());
    game.clear_ordered_terminal_continuations();
    chain_cleanup_assert_pending_chain_magic_omitted(&game);
    assert_eq!(game.position.pending_basic_movement, PendingField::Absent);
}

pub fn rule_catalog_2558_second_terminal_cleanup_still_omits_newly_resolved_chain_magic() {
    let mut game = chain_cleanup_terminal_game();
    chain_cleanup_run_terminal_cleanup(&mut game);
    chain_cleanup_assert_pending_chain_magic_omitted(&game);
    game.position.pending_chain_magic = PendingField::Resolved;
    game.clear_ordered_terminal_continuations();
    chain_cleanup_assert_pending_chain_magic_omitted(&game);
}

#[expect(
    clippy::too_many_lines,
    reason = "one Pick Up proof keeps owner, region, carried, Disable, and interaction filters together"
)]
pub fn rule_catalog_0727_pick_up_and_drop_should_ignore_non_local_artifacts_and_disabled_units() {
    let manifest = selfplay_manifest_with(31, |manifest| {
        manifest["cards"]["north-spell-1"]["manaCost"] = json!(0);
        manifest["cards"]["north-spell-2"] = json!({
            "cardType": "artifact",
            "grantsBearerPower": 2,
            "manaCost": 0,
            "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
        });
    });
    let mut game = Game::from_manifest_json(&manifest).expect("valid Pick Up fixture");
    let card_id = |name: &str| {
        CardId(
            u16::try_from(
                game.rules
                    .cards
                    .iter()
                    .position(|card| card.id == name)
                    .expect("fixture card"),
            )
            .expect("fixture card index"),
        )
    };
    let c3 = Cell::parse("C3").expect("C3");
    let c4 = Cell::parse("C4").expect("C4");
    for (cell, fixture) in [(c3, "pickup-c3"), (c4, "pickup-c4")] {
        game.position.sites[cell.index()] = Some(SitePosition {
            card: CardInstance {
                realm_entry: 0,
                card_id: card_id("north-site-1"),
                instance_id: identity_hash(&json!({ "fixture": fixture })).expect("site"),
                owner: Seat::North,
                source: CardSource::Atlas,
            },
            controller: Seat::North,
            last_flight_turn: None,
            warded: false,
        });
    }
    let bearer_id = identity_hash(&json!({ "fixture": "pickup-bearer" })).expect("bearer");
    let local_south = identity_hash(&json!({ "fixture": "pickup-south" })).expect("south-owned");
    let local_north = identity_hash(&json!({ "fixture": "pickup-north" })).expect("north-owned");
    let remote_id = identity_hash(&json!({ "fixture": "pickup-remote" })).expect("remote");
    let underwater_id =
        identity_hash(&json!({ "fixture": "pickup-underwater" })).expect("underwater");
    let carried_id = identity_hash(&json!({ "fixture": "pickup-carried" })).expect("carried");
    let mut bearer = test_minion(
        card_id("north-spell-1"),
        bearer_id.as_str(),
        Seat::North,
        c4,
        None,
    );
    bearer.tapped = true;
    game.position.units = vec![bearer];
    let artifact = |instance_id: IdentityHash, owner: Seat, placement| ArtifactPosition {
        card: CardInstance {
            realm_entry: 0,
            card_id: card_id("north-spell-2"),
            instance_id,
            owner,
            source: CardSource::Spellbook,
        },
        placement,
    };
    let avatar = UnitTarget::Avatar {
        instance_id: game.position.players[seat_index(Seat::North)]
            .avatar
            .card
            .instance_id
            .clone(),
        seat: Seat::North,
    };
    game.position.artifacts = vec![
        artifact(
            local_south.clone(),
            Seat::South,
            ArtifactPlacement::Loose {
                location: c4,
                region: Region::Surface,
            },
        ),
        artifact(
            local_north.clone(),
            Seat::North,
            ArtifactPlacement::Loose {
                location: c4,
                region: Region::Surface,
            },
        ),
        artifact(
            remote_id.clone(),
            Seat::North,
            ArtifactPlacement::Loose {
                location: c3,
                region: Region::Surface,
            },
        ),
        artifact(
            underwater_id.clone(),
            Seat::North,
            ArtifactPlacement::Loose {
                location: c4,
                region: Region::Underwater,
            },
        ),
        artifact(
            carried_id,
            Seat::North,
            ArtifactPlacement::Carried {
                bearer: avatar.clone(),
                cell: None,
            },
        ),
    ];
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    game.position.phase = Phase::Main;
    game.position.turn_number = 1;
    let north = &mut game.position.players[seat_index(Seat::North)];
    north.avatar.location = c4;
    north.domain_established = true;

    let local_ids = {
        let mut ids = [local_south.clone(), local_north.clone()];
        ids.sort();
        ids
    };
    let expected = {
        let mut keys = vec![
            local_ids[0].as_str().to_owned(),
            local_ids[1].as_str().to_owned(),
            format!("{},{}", local_ids[0], local_ids[1]),
        ];
        keys.sort();
        keys
    };
    let subset_keys = |actions: &[IssuedAction], kind: &str| {
        let mut keys: Vec<String> = actions
            .iter()
            .filter_map(|action| match &action.descriptor {
                ActionDescriptor::PickUpArtifacts {
                    artifact_instance_ids,
                    unit,
                    ..
                }
                | ActionDescriptor::DropArtifacts {
                    artifact_instance_ids,
                    unit,
                    ..
                } if unit.kind() == kind => Some(
                    artifact_instance_ids
                        .iter()
                        .map(IdentityHash::as_str)
                        .collect::<Vec<_>>()
                        .join(","),
                ),
                _ => None,
            })
            .collect();
        keys.sort();
        keys
    };
    let pickups = game.legal_actions().expect("Pick Up actions");
    let pickups: Vec<_> = pickups
        .into_iter()
        .filter(|action| matches!(action.descriptor, ActionDescriptor::PickUpArtifacts { .. }))
        .collect();
    assert_eq!(pickups.len(), 6);
    assert_eq!(subset_keys(&pickups, "avatar"), expected);
    assert_eq!(subset_keys(&pickups, "minion"), expected);
    assert!(pickups.iter().all(|action| {
        match &action.descriptor {
            ActionDescriptor::PickUpArtifacts {
                artifact_instance_ids,
                ..
            } => artifact_instance_ids
                .iter()
                .all(|instance_id| local_ids.contains(instance_id)),
            _ => false,
        }
    }));

    let mut enemy_owned = game.clone();
    let enemy_pick = only_action(&pickups, |descriptor| {
        matches!(
            descriptor,
            ActionDescriptor::PickUpArtifacts {
                artifact_instance_ids,
                unit: UnitTarget::Minion { .. },
                ..
            } if artifact_instance_ids.as_slice() == [local_south.clone()]
        )
    })
    .clone();
    let (events, random_draws) = enemy_owned
        .apply_action_recorded(&enemy_pick)
        .expect("enemy-owned Pick Up");
    assert!(random_draws.is_empty());
    assert_eq!(event_types(&events), ["artifacts-picked-up"]);
    assert_eq!(
        enemy_owned
            .position
            .artifacts
            .iter()
            .find(|artifact| artifact.card.instance_id == local_south)
            .expect("south-owned Artifact")
            .card
            .owner,
        Seat::South
    );
    assert!(enemy_owned.position.units[0].tapped);

    let minion = UnitTarget::Minion {
        instance_id: bearer_id.clone(),
        seat: Seat::North,
    };
    let mut drop_ready = game.clone();
    drop_ready.position.players[seat_index(Seat::North)]
        .avatar
        .last_interacted_turn = None;
    drop_ready.position.artifacts = vec![
        artifact(
            local_south.clone(),
            Seat::South,
            ArtifactPlacement::Carried {
                bearer: minion.clone(),
                cell: None,
            },
        ),
        artifact(
            local_north.clone(),
            Seat::North,
            ArtifactPlacement::Carried {
                bearer: minion.clone(),
                cell: None,
            },
        ),
        artifact(
            remote_id.clone(),
            Seat::North,
            ArtifactPlacement::Carried {
                bearer: avatar.clone(),
                cell: None,
            },
        ),
        artifact(
            underwater_id.clone(),
            Seat::North,
            ArtifactPlacement::Carried {
                bearer: avatar,
                cell: None,
            },
        ),
    ];
    let drops = drop_ready.legal_actions().expect("Drop actions");
    let drops: Vec<_> = drops
        .into_iter()
        .filter(|action| matches!(action.descriptor, ActionDescriptor::DropArtifacts { .. }))
        .collect();
    assert_eq!(drops.len(), 6);
    assert_eq!(subset_keys(&drops, "minion"), expected);
    let mut avatar_keys = vec![
        remote_id.as_str().to_owned(),
        underwater_id.as_str().to_owned(),
        {
            let mut pair = [remote_id.as_str(), underwater_id.as_str()];
            pair.sort_unstable();
            format!("{},{}", pair[0], pair[1])
        },
    ];
    avatar_keys.sort();
    assert_eq!(subset_keys(&drops, "avatar"), avatar_keys);

    let mut dropped_once = drop_ready.clone();
    let one_drop = only_action(&drops, |descriptor| {
        matches!(
            descriptor,
            ActionDescriptor::DropArtifacts {
                artifact_instance_ids,
                unit: UnitTarget::Minion { .. },
                ..
            } if artifact_instance_ids.as_slice() == [local_south.clone()]
        )
    })
    .clone();
    dropped_once
        .apply_action_recorded(&one_drop)
        .expect("one Drop");
    assert!(
        !dropped_once
            .legal_actions()
            .expect("after Drop")
            .iter()
            .any(|action| matches!(
                &action.descriptor,
                ActionDescriptor::DropArtifacts {
                    unit: UnitTarget::Minion { .. },
                    ..
                }
            ))
    );

    let mut disabled = game.clone();
    disabled.position.units[0]
        .disable_effects
        .push(DisableEffect {
            expires_at_seat: Seat::South,
            overstayed: false,
            source_instance_id: bearer_id.clone(),
        });
    let disabled_pickups: Vec<_> = disabled
        .legal_actions()
        .expect("disabled Pick Up")
        .into_iter()
        .filter(|action| matches!(action.descriptor, ActionDescriptor::PickUpArtifacts { .. }))
        .collect();
    assert_eq!(
        disabled_pickups
            .iter()
            .map(|action| match &action.descriptor {
                ActionDescriptor::PickUpArtifacts { unit, .. } => unit.kind(),
                _ => unreachable!("filtered Pick Up"),
            })
            .collect::<Vec<_>>(),
        ["avatar", "avatar", "avatar"]
    );

    let mut disabled_drop = drop_ready.clone();
    disabled_drop.position.units[0]
        .disable_effects
        .push(DisableEffect {
            expires_at_seat: Seat::South,
            overstayed: false,
            source_instance_id: bearer_id.clone(),
        });
    assert!(
        !disabled_drop
            .legal_actions()
            .expect("disabled Drop")
            .iter()
            .any(|action| matches!(
                &action.descriptor,
                ActionDescriptor::DropArtifacts {
                    unit: UnitTarget::Minion { .. },
                    ..
                }
            ))
    );

    drop_ready.position.units[0].last_interacted_turn = Some(1);
    assert!(
        !drop_ready
            .legal_actions()
            .expect("interacted Drop")
            .iter()
            .any(|action| matches!(
                &action.descriptor,
                ActionDescriptor::DropArtifacts {
                    unit: UnitTarget::Minion { .. },
                    ..
                }
            ))
    );
}

#[expect(clippy::too_many_lines)]
pub fn rule_catalog_0736_supported_magic_effects_should_cover_every_admitted_variant() {
    use crate::synthetic::selfplay_manifest_with;

    for (effect, facts) in [
        (
            MagicEffect::DamageChainNearbyUnits,
            json!({ "damageChainNearbyUnits": true }),
        ),
        (
            MagicEffect::DamageEachAbovegroundMinionOne,
            json!({ "damageEachAbovegroundMinion": 1 }),
        ),
        (
            MagicEffect::DamageEachUnitAtLocationWithinTwoSteps(3),
            json!({ "damageEachUnitAtLocationWithinTwoSteps": 3 }),
        ),
        (
            MagicEffect::DestroyArtifactsAndAurasAtLocationWithinTwoSteps,
            json!({ "destroyArtifactsAndAurasAtLocationWithinTwoSteps": true }),
        ),
        (
            MagicEffect::DestroyMinionsAtWaterSiteWithinTwoSteps,
            json!({ "destroyMinionsAtWaterSiteWithinTwoSteps": true }),
        ),
        (
            MagicEffect::DestroyOwnArtifactAtLocationForAreaDamage(3),
            json!({ "destroyOwnArtifactAtLocationForAreaDamage": 3 }),
        ),
        (
            MagicEffect::DestroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps,
            json!({ "destroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps": true }),
        ),
        (
            MagicEffect::DestroyTargetArtifact,
            json!({ "destroyTargetArtifact": true }),
        ),
        (
            MagicEffect::DestroyTargetAura,
            json!({ "destroyTargetAura": true }),
        ),
        (
            MagicEffect::DestroyTargetSite,
            json!({ "destroyTargetSite": true }),
        ),
        (
            MagicEffect::DestroyTargetSiteWithDamageGrid([10, 7, 4, 2, 1]),
            json!({
                "damageUnitsAboveAndBelowTargetSiteByManhattanDistance": [10, 7, 4, 2, 1],
                "destroyTargetSite": true,
                "discardSiteAsAdditionalCost": true,
            }),
        ),
        (
            MagicEffect::FightAllyWithAdjacentEnemy,
            json!({ "fightAllyWithAdjacentEnemy": true }),
        ),
        (
            MagicEffect::LeapAttackAlly,
            json!({ "leapAttackAlly": true }),
        ),
        (MagicEffect::DrawSites(2), json!({ "drawSites": 2 })),
        (
            MagicEffect::DrawSiteThenMayPlayLandSite,
            json!({ "drawSiteThenMayPlayLandSite": true }),
        ),
        (
            MagicEffect::DrawSiteThenMayPlayWaterSite,
            json!({ "drawSiteThenMayPlayWaterSite": true }),
        ),
        (
            MagicEffect::DisableTargetMinionWithinTwoStepsUntilDamaged,
            json!({ "disableTargetMinionWithinTwoStepsUntilDamaged": true }),
        ),
        (MagicEffect::DrawSpells(2), json!({ "drawSpells": 2 })),
        (MagicEffect::MillSites(2), json!({ "millSites": 2 })),
        (MagicEffect::MillSpells(2), json!({ "millSpells": 2 })),
        (
            MagicEffect::TargetPlayerDrawsSites(1),
            json!({ "targetPlayerDrawsSites": 1 }),
        ),
        (
            MagicEffect::TargetPlayerDrawsSpells(1),
            json!({ "targetPlayerDrawsSpells": 1 }),
        ),
        (
            MagicEffect::BanishDemonAndUndeadMinionsAtLocationWithinTwoSteps,
            json!({ "banishDemonAndUndeadMinionsAtLocationWithinTwoSteps": true }),
        ),
        (
            MagicEffect::KillMortalMinionsAtLocationWithinTwoSteps,
            json!({ "killMortalMinionsAtLocationWithinTwoSteps": true }),
        ),
        (
            MagicEffect::KillTargetMinion,
            json!({ "killTargetMinion": true }),
        ),
        (
            MagicEffect::ReturnTargetArtifactToOwnerHand,
            json!({ "returnTargetArtifactToOwnerHand": true }),
        ),
        (
            MagicEffect::ReturnTargetAuraToOwnerHand,
            json!({ "returnTargetAuraToOwnerHand": true }),
        ),
        (
            MagicEffect::ReturnTargetArtifactFromOwnCemetery,
            json!({ "returnTargetArtifactFromOwnCemetery": true }),
        ),
        (
            MagicEffect::ReturnTargetAuraFromOwnCemetery,
            json!({ "returnTargetAuraFromOwnCemetery": true }),
        ),
        (
            MagicEffect::ReturnTargetMagicFromOwnCemetery,
            json!({ "returnTargetMagicFromOwnCemetery": true }),
        ),
        (
            MagicEffect::ReturnTargetMinionToOwnerHand,
            json!({ "returnTargetMinionToOwnerHand": true }),
        ),
        (
            MagicEffect::ReturnTargetSiteFromOwnCemetery,
            json!({ "returnTargetSiteFromOwnCemetery": true }),
        ),
        (
            MagicEffect::ReturnTargetSiteToOwnerHand,
            json!({ "returnTargetSiteToOwnerHand": true }),
        ),
        (
            MagicEffect::TargetPlayerDiscardsCards(1),
            json!({ "targetPlayerDiscardsCards": 1 }),
        ),
        (
            MagicEffect::TargetPlayerGainsLife(2),
            json!({ "targetPlayerGainsLife": 2 }),
        ),
        (
            MagicEffect::TargetPlayerLosesLife(2),
            json!({ "targetPlayerLosesLife": 2 }),
        ),
        (
            MagicEffect::GrantAirborneToTargetMinion,
            json!({ "grantAirborneToTargetMinion": true }),
        ),
        (
            MagicEffect::GrantStealthToTargetMinion,
            json!({ "grantStealthToTargetMinion": true }),
        ),
        (
            MagicEffect::GrantWardToTargetMinion,
            json!({ "grantWardToTargetMinion": true }),
        ),
        (
            MagicEffect::WardEachAlliedMinionAtTargetWaterSite,
            json!({ "wardEachAlliedMinionAtTargetWaterSite": true }),
        ),
        (
            MagicEffect::WardNearbyMinionOrSite,
            json!({ "wardNearbyMinionOrSite": true }),
        ),
        (
            MagicEffect::SilenceAndTapNearbyMinionThenMayDrawSpell,
            json!({ "silenceAndTapNearbyMinionThenMayDrawSpell": true }),
        ),
        (
            MagicEffect::AllyStrikesEachEnemyAtItsLocation,
            json!({ "allyStrikesEachEnemyAtItsLocation": true }),
        ),
        (
            MagicEffect::AllySubmergesTargetNearbyMinion,
            json!({ "allySubmergesTargetNearbyMinion": true }),
        ),
        (
            MagicEffect::AllyTakesUpToTwoSteps,
            json!({ "allyTakesUpToTwoSteps": true }),
        ),
        (
            MagicEffect::TeleportTargetMinionArtifactOrAuraOneDiagonal,
            json!({ "teleportTargetMinionArtifactOrAuraOneDiagonal": true }),
        ),
        (
            MagicEffect::BurrowTargetAdjacentMinion,
            json!({ "burrowTargetAdjacentMinion": true }),
        ),
        (
            MagicEffect::ReturnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell,
            json!({ "returnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell": true }),
        ),
        (
            MagicEffect::GrantPowerTwoToAllyThisTurnThenDrawSpell,
            json!({ "grantPowerTwoToAllyThisTurnThenDrawSpell": true }),
        ),
        (
            MagicEffect::GrantLethalToAllyThisTurnThenDrawSpell,
            json!({ "grantLethalToAllyThisTurnThenDrawSpell": true }),
        ),
        (
            MagicEffect::GrantDoubleDamageToAllyNextStrikeThisTurn,
            json!({ "grantDoubleDamageToAllyNextStrikeThisTurn": true }),
        ),
        (
            MagicEffect::GrantAirborneToAllyThisTurnThenDrawSpell,
            json!({ "grantAirborneToAllyThisTurnThenDrawSpell": true }),
        ),
        (
            MagicEffect::GrantMovementOneToAllyThisTurnThenDrawSpell,
            json!({ "grantMovementOneToAllyThisTurnThenDrawSpell": true }),
        ),
        (
            MagicEffect::GrantStealthToAlliedMinionsThenDrawSpell,
            json!({ "grantStealthToAlliedMinionsThenDrawSpell": true }),
        ),
        (
            MagicEffect::GrantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell,
            json!({ "grantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell": true }),
        ),
        (
            MagicEffect::SummonTokenToAlliedMinionThenDrawSpell("selfplay-frog-token".into()),
            json!({ "summonTokenToAlliedMinionThenDrawSpell": "selfplay-frog-token" }),
        ),
        (
            MagicEffect::TapTargetMinion,
            json!({ "tapTargetMinion": true }),
        ),
        (
            MagicEffect::UntapTargetMinion,
            json!({ "untapTargetMinion": true }),
        ),
        (
            MagicEffect::HealTargetMinion(1),
            json!({ "healTargetMinion": 1 }),
        ),
        (
            MagicEffect::HealController(1),
            json!({ "healController": 1 }),
        ),
        (
            MagicEffect::DisableTargetNearbyMinionUntilNextTurn,
            json!({ "disableTargetNearbyMinionUntilNextTurn": true }),
        ),
        (
            MagicEffect::GrantChargeToAllyThisTurn,
            json!({ "grantChargeToAllyThisTurn": true }),
        ),
        (
            MagicEffect::GrantFirstStrikeToAllyThisTurn,
            json!({ "grantFirstStrikeToAllyThisTurn": true }),
        ),
        (
            MagicEffect::GrantRangedToAllyThisTurn,
            json!({ "grantRangedToAllyThisTurn": true }),
        ),
        (
            MagicEffect::GrantAirborneToAllyThisTurn,
            json!({ "grantAirborneToAllyThisTurn": true }),
        ),
        (
            MagicEffect::GrantPowerTwoToAllyThisTurn,
            json!({ "grantPowerToAllyThisTurn": 2 }),
        ),
        (
            MagicEffect::GrantLethalToAllyThisTurn,
            json!({ "grantLethalToAllyThisTurn": true }),
        ),
        (
            MagicEffect::GainControlOfTargetEnemyMinionThisTurn,
            json!({ "gainControlOfTargetEnemyMinionThisTurn": true }),
        ),
        (
            MagicEffect::GainControlOfTargetNearbyMinion,
            json!({ "gainControlOfTargetNearbyMinion": true }),
        ),
        (
            MagicEffect::GainControlOfTargetEnemyMinionUntilStealthLost,
            json!({ "gainControlOfTargetEnemyMinionUntilStealthLost": true }),
        ),
        (
            MagicEffect::KillTargetWoundedMinion,
            json!({ "killTargetWoundedMinion": true }),
        ),
        (
            MagicEffect::SummonRandomMinionFromAnyCemetery,
            json!({ "summonRandomMinionFromAnyCemetery": true }),
        ),
        (
            MagicEffect::SummonTokenToEachControlledSiteBorderingEnemySite(
                "selfplay-soldier-token".into(),
            ),
            json!({ "summonTokenToEachControlledSiteBorderingEnemySite": "selfplay-soldier-token" }),
        ),
        (
            MagicEffect::TeleportAllyToTargetSite,
            json!({ "teleportAllyToTargetSite": true }),
        ),
        (
            MagicEffect::TeleportNearbyAllyThenDrawCard,
            json!({ "teleportNearbyAllyThenDrawCard": true }),
        ),
        (
            MagicEffect::BurrowTargetMinionOrArtifact,
            json!({ "burrowTargetMinionOrArtifact": true }),
        ),
        (
            MagicEffect::BurrowAllMinionsAndArtifactsAtTargetLandSite,
            json!({ "burrowAllMinionsAndArtifactsAtTargetLandSite": true }),
        ),
        (
            MagicEffect::SubmergeTargetMinion,
            json!({ "submergeTargetMinion": true }),
        ),
        (
            MagicEffect::DamageRandomUnitAtLocation(1),
            json!({ "damageRandomUnitAtLocation": 1 }),
        ),
        (
            MagicEffect::ReturnMinionFromOwnCemetery,
            json!({ "returnMinionFromOwnCemetery": true }),
        ),
        (
            MagicEffect::DamageTargetUnit {
                amount: 1,
                target_nearby: false,
                untap_target_minion_after_damage: false,
            },
            json!({ "damageTargetUnit": 1 }),
        ),
        (
            MagicEffect::DamageTargetUnit {
                amount: 1,
                target_nearby: true,
                untap_target_minion_after_damage: false,
            },
            json!({ "damageTargetUnit": 1, "targetNearby": true }),
        ),
        (
            MagicEffect::DamageTargetUnit {
                amount: 1,
                target_nearby: true,
                untap_target_minion_after_damage: true,
            },
            json!({
                "damageTargetUnit": 1,
                "targetNearby": true,
                "untapTargetMinionAfterDamage": true,
            }),
        ),
    ] {
        assert_eq!(unsupported_magic_effect(&effect), None);
        let manifest = selfplay_manifest_with(31, |manifest| {
            for ordinal in 1..=50 {
                let card = &mut manifest["cards"][format!("north-spell-{ordinal}")];
                *card = json!({
                    "cardType": "magic",
                    "manaCost": 0,
                    "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
                });
                for (field, value) in facts.as_object().expect("supported Magic facts") {
                    card[field.as_str()] = value.clone();
                }
            }
            let token_id = facts
                .get("summonTokenToAlliedMinionThenDrawSpell")
                .or_else(|| facts.get("summonTokenToEachControlledSiteBorderingEnemySite"));
            if let Some(token_id) = token_id {
                manifest["cards"][token_id.as_str().expect("token card identity")] = json!({
                    "attack": 0,
                    "cardType": "minion",
                    "defense": 0,
                    "manaCost": 0,
                    "thresholds": { "air": 0, "earth": 0, "fire": 0, "water": 0 },
                    "token": true,
                });
            }
        });
        Game::from_manifest_json(&manifest)
            .expect("valid supported Magic manifest")
            .ensure_selfplay_supported()
            .expect("supported Magic effect is self-play safe");
    }
}
