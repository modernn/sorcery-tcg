//! Bodies of water: current water sites joined edge to edge.

use std::collections::BTreeSet;

use super::{Game, GameError};
use crate::board::Cell;

impl Game {
    /// Every cell of the body of water that contains `cell`, whoever controls its sites, or
    /// nothing when `cell` is not a water site now. Flooded Rubble joins and counts; diagonal
    /// neighbours do not touch.
    pub(super) fn body_of_water(&self, cell: Cell) -> BTreeSet<Cell> {
        Self::joined_cells(cell, |cell| self.is_water_site(cell))
    }

    /// Every cell of the land that contains `cell`, whoever controls its sites, dry Rubble
    /// included, or nothing when `cell` is not a land site now.
    pub(super) fn connected_land(&self, cell: Cell) -> BTreeSet<Cell> {
        Self::joined_cells(cell, |cell| {
            self.surface_location_exists(cell) && !self.is_water_site(cell)
        })
    }

    fn joined_cells(start: Cell, belongs: impl Fn(Cell) -> bool) -> BTreeSet<Cell> {
        let mut found = BTreeSet::new();
        let mut pending = vec![start];
        while let Some(cell) = pending.pop() {
            if belongs(cell) && found.insert(cell) {
                pending.extend(cell.bordering(crate::board::JoinedEdges::default()));
            }
        }
        found
    }

    /// The one body of water a unit on `cells` is in, or nothing. A large unit is in it once,
    /// whatever its squares; what being in two at once means is unresolved.
    pub(super) fn body_of_water_under(&self, cells: &[Cell]) -> Result<BTreeSet<Cell>, GameError> {
        let mut found = BTreeSet::new();
        for cell in cells {
            let body = self.body_of_water(*cell);
            if !found.is_empty() && !body.is_empty() && found != body {
                return Err(GameError::UnsupportedMechanic(
                    "a unit in two bodies of water is unresolved".to_owned(),
                ));
            }
            if !body.is_empty() {
                found = body;
            }
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canonical::identity_hash;
    use crate::game::{AuraPosition, Seat, SitePosition};
    use crate::synthetic::selfplay_manifest_with;
    use serde_json::json;

    fn cells(names: &[&str]) -> BTreeSet<Cell> {
        names
            .iter()
            .map(|name| Cell::parse(name).unwrap())
            .collect()
    }

    /// Water sites of alternating controllers at `water`, a land site at A2.
    fn game(water: &[&str]) -> Game {
        let zero = json!({"earth":0,"fire":0,"water":0,"air":0});
        let encoded = selfplay_manifest_with(402, |manifest| {
            manifest["cards"] = json!({
                "avatar":{"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false},
                "land":{"cardType":"site","elements":["earth"]},
                "water":{"cardType":"site","elements":["water"]},
                "flood":{"cardType":"aura","manaCost":0,"thresholds":zero,"affectedSitesAreFlooded":true},
                "drought":{"cardType":"aura","manaCost":0,"thresholds":zero,"affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold":true},
            });
            manifest["decks"] = json!({
                "north":{"avatar":"avatar","atlas":vec!["water";6],"spellbook":["flood","drought","flood"]},
                "south":{"avatar":"avatar","atlas":vec!["land";6],"spellbook":["flood","drought","flood"]},
            });
        });
        let mut game = Game::from_manifest_json(&encoded).unwrap();
        let mut place = |name: &str, deck: usize, controller| {
            let card = game.position.players[deck].hand_atlas[0].clone();
            game.position.sites[Cell::parse(name).unwrap().index()] = Some(SitePosition {
                card,
                controller,
                last_flight_turn: None,
                warded: false,
            });
        };
        for (index, name) in water.iter().enumerate() {
            place(name, 0, [Seat::North, Seat::South][index % 2]);
        }
        place("A2", 1, Seat::North);
        game
    }

    fn cover(game: &mut Game, aura: &str, names: &[&str]) {
        let card = game.position.players[0]
            .hand_spellbook
            .iter()
            .find(|card| game.rules.cards[usize::from(card.card_id.0)].id == aura)
            .unwrap()
            .clone();
        game.position.auras.push(AuraPosition {
            card,
            cells: cells(names).into_iter().collect(),
            controller: Seat::North,
            turn_counters: 0,
            visited_cells: BTreeSet::new(),
        });
    }

    #[test]
    fn a_body_is_joined_by_edges_and_ignores_controllers() {
        let game = game(&["C4", "C3", "B3", "D2", "A1"]);
        let body = cells(&["C4", "C3", "B3"]);
        for name in ["C4", "C3", "B3"] {
            assert_eq!(game.body_of_water(Cell::parse(name).unwrap()), body);
        }
        assert_eq!(
            game.body_of_water(Cell::parse("D2").unwrap()),
            cells(&["D2"]),
            "C3 touches D2 only diagonally"
        );
        for dry in ["A2", "E4"] {
            assert!(game.body_of_water(Cell::parse(dry).unwrap()).is_empty());
        }
    }

    #[test]
    fn flooded_rubble_joins_two_bodies_and_drought_splits_one() {
        let mut game = game(&["C4", "C2"]);
        let start = Cell::parse("C4").unwrap();
        let bridge = Cell::parse("C3").unwrap();
        cover(&mut game, "flood", &["C3"]);
        assert_eq!(
            game.body_of_water(start),
            cells(&["C4"]),
            "flooded void is no site"
        );
        game.position.rubble[bridge.index()] =
            Some(identity_hash(&json!({ "fixture": "rubble" })).unwrap());
        assert_eq!(game.body_of_water(start), cells(&["C4", "C3", "C2"]));
        cover(&mut game, "drought", &["C3"]);
        assert_eq!(game.body_of_water(start), cells(&["C4"]));
    }

    #[test]
    fn a_large_unit_is_in_one_body_once_and_never_in_two() {
        let square = ["B3", "B4", "C3", "C4"].map(|name| Cell::parse(name).unwrap());
        let joined = game(&["C4", "C3", "C2"]);
        assert_eq!(
            joined.body_of_water_under(&square).unwrap(),
            cells(&["C4", "C3", "C2"])
        );
        assert!(joined.body_of_water_under(&square[..2]).unwrap().is_empty());
        // Diagonal neighbours do not touch.
        assert!(matches!(
            game(&["C4", "B3"]).body_of_water_under(&square),
            Err(GameError::UnsupportedMechanic(_))
        ));
    }
}
