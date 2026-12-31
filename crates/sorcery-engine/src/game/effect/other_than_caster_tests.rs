use super::*;
use crate::ability::UnitCohort;
use crate::canonical::identity_hash;
use crate::game::{CardSource, SummonPlacement};
use crate::synthetic::selfplay_manifest_with;

fn fixture() -> (Game, EffectFrame) {
    let manifest = selfplay_manifest_with(701, |manifest| {
        manifest["cards"]["north-spell-2"] = json!({"cardType":"minion","manaCost":0,
            "attack":1,"defense":3,"spellcaster":true,
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0}});
        manifest["cards"]["north-spell-1"] = json!({"cardType":"magic","manaCost":0,
            "thresholds":{"air":0,"earth":0,"fire":0,"water":0},
            "effectProgram":{"effects":[{"op":"damage","amount":1,
                "recipients":{"query":{"area":{"realm":{}},"excludeCaster":true}}}]}});
    });
    let mut game = Game::from_manifest_json(&manifest).unwrap();
    game.position.phase = crate::game::Phase::Main;
    let mut site = game.position.players[0].hand_atlas[0].clone();
    site.enter_realm().unwrap();
    game.position.sites[Cell::parse("C4").unwrap().index()] = Some(crate::game::SitePosition {
        card: site,
        controller: Seat::North,
        last_flight_turn: None,
        warded: false,
    });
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
    for label in ["caster", "other"] {
        game.position.units.push(
            SummonPlacement {
                card: CardInstance {
                    card_id: minion_id,
                    instance_id: identity_hash(&json!(label)).unwrap(),
                    owner: Seat::North,
                    realm_entry: 1,
                    source: CardSource::Spellbook,
                },
                controller: Seat::North,
                lance_count: 0,
                location: Cell::parse("C4").unwrap(),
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
                cell: Cell::parse("C4").unwrap(),
                region: Region::Surface,
            }),
            None,
        )
        .unwrap();
    (game, frame)
}

fn cohort(area: &Value) -> UnitSet {
    UnitSet::Query(
        serde_json::from_value::<UnitCohort>(json!({"area":area,"excludeCaster":true})).unwrap(),
    )
}

#[test]
fn other_than_caster_uses_the_recorded_identity_after_movement_region_and_controller_changes() {
    let (mut game, mut frame) = fixture();
    let caster = game.position.units[0].card.instance_id.clone();
    let other = game.position.units[1].card.instance_id.clone();
    let realm = cohort(&json!({"realm":{}}));
    let bound = game
        .effect_recipients(&frame, realm)
        .unwrap()
        .iter()
        .map(|(id, kind, seat)| {
            game.unit_reference(&match kind {
                UnitKind::Minion => UnitTarget::Minion {
                    instance_id: id.clone(),
                    seat: *seat,
                },
                UnitKind::Avatar => UnitTarget::Avatar {
                    instance_id: id.clone(),
                    seat: *seat,
                },
            })
            .unwrap()
        })
        .collect();
    frame.bound_sets.push((0, bound));
    for region in [
        Region::Surface,
        Region::Underwater,
        Region::Underground,
        Region::Void,
    ] {
        game.position.units[0].location = Cell::parse("B2").unwrap();
        game.position.units[0].region = region;
        game.position.units[0].controller = Seat::South;
        for set in [realm, UnitSet::Bound(0)] {
            let found = game.effect_recipients(&frame, set).unwrap();
            assert!(found.iter().all(|(id, _, _)| *id != caster));
            assert!(found.iter().any(|(id, _, _)| *id == other));
        }
        let found = game
            .effect_recipients(&frame, cohort(&json!("location")))
            .unwrap();
        assert!(found.iter().all(|(id, _, _)| *id != caster));
        assert!(found.iter().any(|(id, _, _)| *id == other));
        assert!(matches!(
            game.effect_recipients(&frame, cohort(&json!("source"))),
            Err(GameError::UnsupportedMechanic(_))
        ));
    }
    let departed = game.position.units.remove(0);
    let found = game.effect_recipients(&frame, realm).unwrap();
    assert!(found.iter().any(|(id, _, _)| *id == other));
    assert_eq!(found.len(), 3);
    // A new realm entry is a different unit even when it reuses the card instance.
    let mut returned = departed;
    returned.card.enter_realm().unwrap();
    game.position.units.push(returned);
    assert!(
        game.effect_recipients(&frame, realm)
            .unwrap()
            .iter()
            .any(|(id, _, _)| *id == caster)
    );
    assert!(
        game.effect_recipients(&frame, UnitSet::Bound(0))
            .unwrap()
            .iter()
            .all(|(id, _, _)| *id != caster)
    );
}

#[test]
fn other_than_caster_refuses_missing_actor_and_non_magic_frames_even_for_protected_locations() {
    let (game, mut frame) = fixture();
    frame.source.actor = None;
    frame.location.as_mut().unwrap().state = BindingState::Protected;
    for set in [cohort(&json!({"realm":{}})), cohort(&json!("location"))] {
        assert!(matches!(
            game.effect_recipients(&frame, set),
            Err(GameError::IllegalAction)
        ));
    }
    let (game, mut frame) = fixture();
    frame.entry = AbilityEntry::Activated;
    assert!(matches!(
        game.effect_recipients(&frame, cohort(&json!({"realm":{}}))),
        Err(GameError::IllegalAction)
    ));
}

#[test]
fn other_than_caster_keeps_identity_through_silence_and_pending_settlement() {
    let (mut game, mut frame) = fixture();
    frame.started = true;
    frame.pending_settlement = Some(EffectSettlement::Region);
    let caster = game.position.units[0].card.instance_id.clone();
    game.position.units[0].temporary_modifiers.grant(
        crate::ability::TemporaryModifierKind::Silence,
        1,
        caster,
    );
    game.run_effect_frame(frame, &mut OutcomeLog::Ignore)
        .unwrap();
    assert_eq!(game.position.units[0].damage, 0);
    assert_eq!(game.position.units[1].damage, 1);
}
