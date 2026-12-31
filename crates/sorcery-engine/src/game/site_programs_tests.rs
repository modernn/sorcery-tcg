//! Site Genesis programs that wait while the realm changes. No card reaches most of these states
//! yet, so the tests edit the position between two programs of one batch.

use serde_json::json;

use super::effect::{EffectSource, RealmReference};
#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;
use crate::synthetic::selfplay_manifest_with;

fn cell(name: &str) -> Cell {
    Cell::parse(name).unwrap()
}

fn card(game: &Game, id: &str, label: &str, source: CardSource) -> CardInstance {
    let index = game.rules.cards.iter().position(|card| card.id == id);
    let mut card = CardInstance {
        card_id: CardId(u16::try_from(index.unwrap()).unwrap()),
        instance_id: identity_hash(&json!({"label": label})).unwrap(),
        owner: Seat::North,
        realm_entry: 0,
        source,
    };
    card.enter_realm().unwrap();
    card
}

fn put(game: &mut Game, id: &str, label: &str, at: &str) {
    let card = card(game, id, label, CardSource::Atlas);
    game.position.sites[cell(at).index()] = Some(SitePosition {
        card,
        controller: Seat::North,
        last_flight_turn: None,
        warded: false,
    });
}

fn minion(game: &Game, id: &str, at: &str) -> UnitPosition {
    SummonPlacement {
        card: card(game, id, id, CardSource::Spellbook),
        controller: Seat::North,
        lance_count: 0,
        location: cell(at),
        occupied_cells: None,
        region: Region::Surface,
        stealthed: false,
        warded: false,
    }
    .into_unit()
}

fn trigger(game: &Game, at: &str) -> GenesisTrigger {
    let site = game.position.sites[cell(at).index()].as_ref().unwrap();
    let source = EffectSource {
        instance_id: site.card.instance_id.clone(),
        owner: site.card.owner,
        controller: site.controller,
        realm: Some(RealmReference::from_card(&site.card)),
        actor: None,
        region: Region::Surface,
        cells: vec![cell(at)],
        damage: UnitDamageSource {
            card: site.card.card_id,
            origin: DamageOrigin::Other,
            current_power: 0,
            lethal: false,
        },
    };
    GenesisTrigger::Compiled(
        game.effect_frame(
            site.card.card_id,
            AbilityEntry::Genesis,
            source,
            None,
            None,
            None,
        )
        .unwrap(),
    )
}

fn choose(game: &mut Game, from: &str, target: &str) {
    let source = game.position.sites[cell(from).index()]
        .as_ref()
        .map(|site| site.card.instance_id.clone())
        .unwrap();
    let action = game
        .legal_actions()
        .unwrap()
        .into_iter()
        .find(|action| {
            matches!(&action.descriptor,
                ActionDescriptor::ChooseAbilityLocation { source_instance_id, location }
                    if *source_instance_id == source && location.cell == cell(target))
        })
        .expect("offered");
    game.apply_action_recorded(&action).unwrap();
}

/// The Desert at C3 kills a minion whose Deathrite pauses the batch, with the Desert at B3
/// already aimed at the minion on B4. Then `change` happens and the batch goes on.
fn damage_after(change: impl Fn(&mut Game)) -> Result<Option<u16>, GameError> {
    let thresholds = json!({"air":0,"earth":0,"fire":0,"water":0});
    let desert = json!({"cardType":"site","elements":["fire"],"genesisProgram":{
        "selection":{"kind":"site","relation":"nearby"},
        "effects":[{"op":"damage","amount":1,"recipients":{"query":
            {"area":"location","kind":"minion"}}}]}});
    let manifest = selfplay_manifest_with(7, |manifest| {
        let cards = &mut manifest["cards"];
        cards["north-site-1"] = desert.clone();
        cards["north-site-2"] = json!({"cardType":"site","elements":["earth"]});
        cards["north-spell-1"] = json!({"attack":0,"cardType":"minion","defense":1,"manaCost":0,
            "thresholds":thresholds,"deathriteProgram":{"effects":[{"op":"draw-card"}]}});
        cards["north-spell-2"] = json!({"attack":0,"cardType":"minion","defense":5,"manaCost":0,
            "thresholds":thresholds});
    });
    let mut game = Game::from_manifest_json(&manifest).unwrap();
    game.position.phase = Phase::Main;
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    for (id, label, at) in [
        ("north-site-1", "first", "C3"),
        ("north-site-1", "second", "B3"),
        ("north-site-2", "third", "C4"),
        ("north-site-2", "target", "B4"),
    ] {
        put(&mut game, id, label, at);
    }
    let target = minion(&game, "north-spell-2", "B4");
    let id = target.card.instance_id.clone();
    game.position.units = vec![minion(&game, "north-spell-1", "C4"), target];
    let batch = vec![trigger(&game, "C3"), trigger(&game, "B3")];
    game.begin_genesis_triggers(batch, &mut OutcomeLog::Ignore)?;
    choose(&mut game, "C3", "C4");
    choose(&mut game, "B3", "B4");
    assert!(game.position.pending_deathrites.is_some());
    change(&mut game);
    let draw = game.legal_actions()?.into_iter().next().unwrap();
    game.apply_action_recorded(&draw)?;
    Ok(game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == id)
        .map(|unit| unit.damage))
}

#[test]
fn a_waiting_program_needs_its_own_site() {
    assert_eq!(damage_after(|_| {}).unwrap(), Some(1));
    let gone = |game: &mut Game| game.position.sites[cell("B3").index()] = None;
    assert_eq!(damage_after(gone).unwrap(), Some(0));
    let replaced = |game: &mut Game| put(game, "north-site-1", "another copy", "B3");
    assert_eq!(damage_after(replaced).unwrap(), Some(0));
}

#[test]
fn a_waiting_program_misses_a_target_that_left() {
    let gone = |game: &mut Game| game.position.sites[cell("B4").index()] = None;
    // The minion itself falls into the void and dies.
    assert_eq!(damage_after(gone).unwrap(), None);
    let rubble = |game: &mut Game| {
        gone(game);
        game.position.rubble[cell("B4").index()] = Some(identity_hash(&json!("rubble")).unwrap());
    };
    assert_eq!(damage_after(rubble).unwrap(), Some(0));
    let replaced = |game: &mut Game| put(game, "north-site-2", "another copy", "B4");
    assert_eq!(damage_after(replaced).unwrap(), Some(0));
}

#[test]
fn a_waiting_site_that_changes_controller_fails_closed() {
    let stolen = |game: &mut Game| {
        let site = game.position.sites[cell("B3").index()].as_mut().unwrap();
        site.controller = Seat::South;
    };
    assert!(matches!(
        damage_after(stolen),
        Err(GameError::UnsupportedMechanic(_))
    ));
}
