//! Pulls toward a site, run as the start-of-turn trigger that no card can carry yet.

use super::*;
use crate::canonical::identity_hash;
use crate::game::choices::AbilityChoiceSpec;
use crate::game::{CardSource, Phase, SitePosition, SummonPlacement};
use crate::synthetic::selfplay_manifest_with;

type Events = Vec<(String, Value)>;

pub(super) fn at(name: &str) -> Cell {
    Cell::parse(name).unwrap()
}

/// Water sites at `water` and land at `land`, no two of them alike in who controls them.
pub(super) fn realm(water: &[&str], land: &[&str]) -> Game {
    let zero = json!({"earth":0,"fire":0,"water":0,"air":0});
    let minion = |extra: Value| {
        let mut card = json!({"cardType":"minion","manaCost":0,"thresholds":zero,
            "attack":1,"defense":3});
        card.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        card
    };
    let encoded = selfplay_manifest_with(402, |manifest| {
        manifest["cards"] = json!({
            "avatar":{"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false},
            "land":{"cardType":"site","elements":["earth"]},
            "water":{"cardType":"site","elements":["water"]},
            "plain":minion(json!({})),
            "rock":minion(json!({"immobile":true})),
            "swimmer":minion(json!({"submerge":true})),
            "whale":minion(json!({"occupiesSquareArea":2})),
        });
        let spells = ["plain", "rock", "swimmer", "whale"];
        manifest["decks"] = json!({
            "north":{"avatar":"avatar","atlas":vec!["water";12],"spellbook":spells},
            "south":{"avatar":"avatar","atlas":vec!["land";12],"spellbook":spells},
        });
    });
    let mut game = Game::from_manifest_json(&encoded).unwrap();
    game.position.phase = Phase::Main;
    for (owner, cells) in [(0, water), (1, land)] {
        for (index, name) in cells.iter().enumerate() {
            let player = &game.position.players[owner];
            let mut card = player
                .hand_atlas
                .iter()
                .chain(&player.atlas)
                .nth(index)
                .unwrap()
                .clone();
            card.enter_realm().unwrap();
            game.position.sites[at(name).index()] = Some(SitePosition {
                card,
                controller: [Seat::North, Seat::South][index % 2],
                last_flight_turn: None,
                warded: false,
            });
        }
    }
    game
}

/// Adds a minion; a large one covers the square whose lowest square is `cell`.
pub(super) fn add(
    game: &mut Game,
    card: &str,
    seat: Seat,
    cell: &str,
    region: Region,
) -> IdentityHash {
    let instance_id = identity_hash(&json!([card, game.position.units.len()])).unwrap();
    let card_id = game.rules.cards.iter().position(|c| c.id == card).unwrap();
    let start = at(cell);
    let square = (card == "whale").then(|| {
        let east = start
            .bordering(crate::board::JoinedEdges::default())
            .find(|c| c.index() != start.index() && c.file_index() > start.file_index())
            .unwrap();
        let north = |cell: Cell| {
            cell.bordering(crate::board::JoinedEdges::default())
                .find(|c| c.rank_index() > cell.rank_index())
                .unwrap()
        };
        [start, north(start), east, north(east)]
    });
    let mut unit = SummonPlacement {
        card: CardInstance {
            card_id: CardId(u16::try_from(card_id).unwrap()),
            instance_id: instance_id.clone(),
            owner: seat,
            realm_entry: 0,
            source: CardSource::Spellbook,
        },
        controller: seat,
        lance_count: 0,
        location: start,
        occupied_cells: square,
        region,
        stealthed: false,
        warded: false,
    }
    .into_unit();
    unit.card.enter_realm().unwrap();
    game.position.units.push(unit);
    instance_id
}

/// Every minion in the water of the site at `cell` is pulled toward it.
fn pull(game: &mut Game, cell: &str) -> Result<Events, GameError> {
    run(game, cell, &[])
}

/// The same pull after the given operations.
fn run(game: &mut Game, cell: &str, before: &[Value]) -> Result<Events, GameError> {
    let mut effects = before.to_vec();
    effects.push(
        json!({"op":"pull","toward":"source","through":"region","recipients":
        {"query":{"area":"source-body-of-water","kind":"minion"}}}),
    );
    let program: AbilityProgram = serde_json::from_value(json!({ "effects": effects })).unwrap();
    program.validate().unwrap();
    let site = game.position.sites[at(cell).index()].clone().unwrap();
    std::sync::Arc::get_mut(&mut game.rules).unwrap().cards[usize::from(site.card.card_id.0)]
        .abilities
        .start_of_controller_turn = Some(std::sync::Arc::new(program));
    let source = Game::site_effect_source(&site, at(cell), site.controller);
    let frame = game.effect_frame(
        site.card.card_id,
        AbilityEntry::StartOfControllerTurn,
        source,
        None,
        None,
        None,
    )?;
    let mut events = Vec::new();
    game.run_effect_frame(frame, &mut OutcomeLog::Record(&mut events))?;
    Ok(events
        .into_iter()
        .map(|(kind, payload)| (kind.to_owned(), payload))
        .collect())
}

pub(super) fn stands(game: &Game, id: &IdentityHash) -> (Cell, Region) {
    let unit = game
        .position
        .units
        .iter()
        .find(|unit| unit.card.instance_id == *id)
        .unwrap();
    (unit.location, unit.region)
}

/// The landing squares offered now, by the site's controller.
fn offered(game: &Game) -> Vec<Cell> {
    let pending = game.position.pending_ability_choice.as_ref().unwrap();
    assert_eq!(pending.spec, AbilityChoiceSpec::PullLanding);
    assert_eq!(game.position.decision_seat, pending.frame.source.controller);
    let landings = game.pull_landing_choices(&pending.frame).unwrap();
    landings.into_iter().map(|landing| landing.cell).collect()
}

fn choose(game: &mut Game, cell: &str, region: Region) {
    let pending = game.position.pending_ability_choice.as_ref().unwrap();
    let source = pending.frame.source.clone();
    game.apply_ability_location_choice_action(
        source.controller,
        &source.instance_id,
        Location {
            cell: at(cell),
            region,
        },
        &mut OutcomeLog::Ignore,
        None,
    )
    .unwrap();
}

#[test]
fn everyone_in_the_water_moves_one_square_together() {
    let mut game = realm(&["C4", "C3", "C2", "C1"], &["B3"]);
    let surface = Region::Surface;
    let rock = add(&mut game, "rock", Seat::North, "C4", surface);
    let below = add(&mut game, "swimmer", Seat::South, "C4", Region::Underwater);
    let near = add(&mut game, "plain", Seat::North, "C3", surface);
    let asleep = add(&mut game, "plain", Seat::South, "C1", surface);
    game.position.units[3].disabled_until_damaged = true;
    let there = add(&mut game, "plain", Seat::North, "C2", surface);
    let ashore = add(&mut game, "plain", Seat::North, "B3", surface);
    let events = pull(&mut game, "C2").unwrap();
    let pulled = events.iter().filter(|(kind, _)| kind == "unit-pulled");
    assert_eq!(pulled.count(), 4);
    assert_eq!(stands(&game, &rock), (at("C3"), surface), "Immobile too");
    let deep = Region::Underwater;
    assert_eq!(stands(&game, &below), (at("C3"), deep), "in its own layer");
    for id in [&near, &asleep, &there] {
        assert_eq!(stands(&game, id), (at("C2"), surface));
    }
    assert_eq!(stands(&game, &ashore), (at("B3"), surface));
}

#[test]
fn equally_close_squares_are_chosen_before_anyone_moves() {
    let mut game = realm(&["C4", "C3", "B4", "B3"], &[]);
    let first = add(&mut game, "plain", Seat::North, "C4", Region::Surface);
    let second = add(&mut game, "plain", Seat::South, "C4", Region::Surface);
    pull(&mut game, "B3").unwrap();
    for cell in ["B4", "C3"] {
        assert_eq!(offered(&game), [at("B4"), at("C3")]);
        for id in [&first, &second] {
            assert_eq!(stands(&game, id).0, at("C4"));
        }
        choose(&mut game, cell, Region::Surface);
    }
    assert!(game.position.pending_ability_choice.is_none());
    let mut cells = [stands(&game, &first).0, stands(&game, &second).0];
    cells.sort_unstable();
    assert_eq!(cells, [at("B4"), at("C3")]);
}

#[test]
fn a_pull_the_controller_may_decline_asks_first_and_then_for_each_square() {
    for accept in [false, true] {
        let mut game = realm(&["C4", "C3", "B4", "B3"], &[]);
        let id = add(&mut game, "plain", Seat::South, "C4", Region::Surface);
        run(&mut game, "B3", &[json!({"op":"may","then":1})]).unwrap();
        let pending = game.position.pending_ability_choice.as_ref().unwrap();
        assert_eq!(pending.spec, AbilityChoiceSpec::May);
        let source = pending.frame.source.clone();
        game.apply_ability_may_choice_action(
            source.controller,
            &source.instance_id,
            accept,
            &mut OutcomeLog::Ignore,
            None,
        )
        .unwrap();
        if accept {
            choose(&mut game, "B4", Region::Surface);
        }
        assert!(game.position.pending_ability_choice.is_none());
        assert_eq!(stands(&game, &id).0, at(if accept { "B4" } else { "C4" }));
    }
}

#[test]
fn a_large_minion_is_pulled_by_a_square_the_controller_picks() {
    // It covers B2, B3, C2 and C3. C3 is already there, B3 leads east, C2 north, and B2 either.
    let water = ["B2", "B3", "C2", "C3", "D2", "D3", "B4", "C4"];
    let mut game = realm(&water, &[]);
    let whale = add(&mut game, "whale", Seat::South, "B2", Region::Surface);
    pull(&mut game, "C3").unwrap();
    assert_eq!(offered(&game), [at("B2"), at("B3"), at("C2")]);
    choose(&mut game, "C2", Region::Surface);
    assert_eq!(stands(&game, &whale).0, at("C2"));
    let unit = &game.position.units[0];
    let covers = [at("C2"), at("C3"), at("D2"), at("D3")];
    assert_eq!(unit.occupied_cells.unwrap(), covers);

    // Without the eastern sites it does not fit there, so that pick moves nothing.
    let mut game = realm(&["B2", "B3", "C2", "C3", "B4", "C4"], &[]);
    add(&mut game, "whale", Seat::South, "B2", Region::Surface);
    pull(&mut game, "C3").unwrap();
    assert_eq!(offered(&game), [at("B2"), at("B3")]);
}

#[test]
fn a_way_round_that_the_straight_way_does_not_take_is_refused() {
    // From B2 the straight way leads over land at C2 or up through B3; the water only up.
    for (water, land, unit) in [
        (vec!["B2", "B3", "C3"], vec!["C2"], "B2"),
        (
            vec!["A1", "B1", "C1", "C2", "C3", "B3", "A3"],
            vec!["A2"],
            "A1",
        ),
    ] {
        let mut game = realm(&water, &land);
        add(&mut game, "plain", Seat::North, unit, Region::Surface);
        let before = game.position.clone();
        let target = if unit == "A1" { "A3" } else { "C3" };
        let error = pull(&mut game, target).unwrap_err();
        assert!(
            matches!(error, GameError::UnsupportedMechanic(_)),
            "{error}"
        );
        assert_eq!(game.position.units, before.units);
    }
}
