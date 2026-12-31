//! Steps inside a body of water by large and stranded units, which no short game sets up.

use super::pull_tests::{add, at, realm, stands};
use super::*;
use crate::canonical::IdentityHash;

/// Runs the step for `target` as the Genesis of the site at `cell`.
fn step(game: &mut Game, cell: &str, target: &IdentityHash) -> Result<(), GameError> {
    let program: AbilityProgram = serde_json::from_value(json!({
        "selection":{"kind":"unit","relation":"source-body-of-water"},
        "effects":[{"op":"step","recipients":"target","within":"body-of-water","layer":"same"}]}))
    .unwrap();
    let selection = program.selection;
    let site = game.position.sites[at(cell).index()].clone().unwrap();
    std::sync::Arc::get_mut(&mut game.rules).unwrap().cards[usize::from(site.card.card_id.0)]
        .abilities
        .genesis = Some(std::sync::Arc::new(program));
    let source = Game::site_effect_source(&site, at(cell), site.controller);
    let choice = game
        .selection_choices(
            site.controller,
            None,
            (Region::Surface, &[at(cell)]),
            selection,
        )
        .into_iter()
        .find_map(|choice| choice.target.filter(|unit| unit.instance_id() == target))
        .expect("a legal target");
    let frame = game.effect_frame(
        site.card.card_id,
        AbilityEntry::Genesis,
        source,
        Some(&choice),
        None,
        None,
    )?;
    game.run_effect_frame(frame, &mut OutcomeLog::Ignore)
}

#[test]
fn a_large_unit_steps_only_where_all_of_it_is_in_the_water() {
    let mut game = realm(&["B1", "B2", "B3", "C1", "C2", "C3"], &["D1", "D2"]);
    let whale = add(&mut game, "whale", Seat::North, "B1", Region::Surface);
    step(&mut game, "B1", &whale).unwrap();
    // East would put half of it on land, so north is its only step and nothing is asked.
    assert_eq!(stands(&game, &whale), (at("B2"), Region::Surface));
}

#[test]
fn a_large_unit_partly_on_land_stops_as_unsupported() {
    let mut game = realm(&["B1", "B2", "B3"], &["C1", "C2", "C3"]);
    let whale = add(&mut game, "whale", Seat::North, "B1", Region::Surface);
    assert!(matches!(
        step(&mut game, "B1", &whale),
        Err(GameError::UnsupportedMechanic(_))
    ));
    assert_eq!(stands(&game, &whale), (at("B1"), Region::Surface));
}

#[test]
fn a_disabled_unit_stays() {
    let mut game = realm(&["B1", "B2"], &[]);
    let asleep = add(&mut game, "plain", Seat::South, "B1", Region::Surface);
    game.position.units[0].disabled_until_damaged = true;
    step(&mut game, "B1", &asleep).unwrap();
    assert_eq!(stands(&game, &asleep), (at("B1"), Region::Surface));
    game.position.units[0].disabled_until_damaged = false;
    step(&mut game, "B1", &asleep).unwrap();
    assert_eq!(stands(&game, &asleep), (at("B2"), Region::Surface));
}
