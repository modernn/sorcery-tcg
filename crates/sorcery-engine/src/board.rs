//! Compact realm geometry shared by authoritative actions and transitions.

use std::error::Error;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

const RANK_COUNT: u8 = 4;
const LAST_FILE: i8 = 4;
const LAST_RANK: i8 = 3;

/// One canonical two-by-two surface footprint in file-major cell order.
pub type SquareArea = [Cell; 4];

/// One of the realm's 20 cells, stored in file-major canonical order.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Cell(u8);

/// Opposite edges of the realm that a unit may move between as if they bordered each other.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct JoinedEdges {
    /// The top edge and the bottom edge.
    pub top_bottom: bool,
    /// The left edge and the right edge.
    pub sides: bool,
}

impl Cell {
    /// Every cell from A1 through E4 in file-major canonical order.
    pub const ALL: [Self; 20] = [
        Self(0),
        Self(1),
        Self(2),
        Self(3),
        Self(4),
        Self(5),
        Self(6),
        Self(7),
        Self(8),
        Self(9),
        Self(10),
        Self(11),
        Self(12),
        Self(13),
        Self(14),
        Self(15),
        Self(16),
        Self(17),
        Self(18),
        Self(19),
    ];

    /// The squares along the edge of the realm.
    pub const OUTER_SQUARES: [Self; 14] = [
        Self(0),
        Self(1),
        Self(2),
        Self(3),
        Self(4),
        Self(7),
        Self(8),
        Self(11),
        Self(12),
        Self(15),
        Self(16),
        Self(17),
        Self(18),
        Self(19),
    ];

    /// Every in-bounds two-by-two area, ordered by its file-major anchor.
    pub const SQUARE_AREAS: [SquareArea; 12] = [
        [Self(0), Self(1), Self(4), Self(5)],
        [Self(1), Self(2), Self(5), Self(6)],
        [Self(2), Self(3), Self(6), Self(7)],
        [Self(4), Self(5), Self(8), Self(9)],
        [Self(5), Self(6), Self(9), Self(10)],
        [Self(6), Self(7), Self(10), Self(11)],
        [Self(8), Self(9), Self(12), Self(13)],
        [Self(9), Self(10), Self(13), Self(14)],
        [Self(10), Self(11), Self(14), Self(15)],
        [Self(12), Self(13), Self(16), Self(17)],
        [Self(13), Self(14), Self(17), Self(18)],
        [Self(14), Self(15), Self(18), Self(19)],
    ];

    /// Every top/bottom-wrapped two-by-two area, ordered by its file-major anchor.
    pub const WRAPPED_SQUARE_AREAS: [SquareArea; 4] = [
        [Self(0), Self(3), Self(4), Self(7)],
        [Self(4), Self(7), Self(8), Self(11)],
        [Self(8), Self(11), Self(12), Self(15)],
        [Self(12), Self(15), Self(16), Self(19)],
    ];

    /// Parses an exact uppercase cell name from A1 through E4.
    ///
    /// # Errors
    ///
    /// Returns [`CellParseError`] for any other string.
    pub fn parse(value: &str) -> Result<Self, CellParseError> {
        let [file @ b'A'..=b'E', rank @ b'1'..=b'4'] = value.as_bytes() else {
            return Err(CellParseError);
        };
        Ok(Self((file - b'A') * RANK_COUNT + (rank - b'1')))
    }

    /// Returns the zero-based file-major index used by compact board arrays.
    #[must_use]
    pub const fn index(self) -> usize {
        self.0 as usize
    }

    pub(crate) const fn file_index(self) -> i8 {
        self.file()
    }

    pub(crate) const fn rank_index(self) -> i8 {
        self.rank()
    }

    /// Translates this cell by the displacement between two anchors.
    #[must_use]
    pub(crate) fn translated(self, from: Self, to: Self) -> Option<Self> {
        Self::from_coordinates(
            self.file() + to.file() - from.file(),
            self.rank() + to.rank() - from.rank(),
        )
    }

    /// Returns bordering cells in west, south, east, north order.
    ///
    /// Joined edges append the cells across them: top or bottom first, then the side.
    pub fn bordering(self, joined: JoinedEdges) -> impl Iterator<Item = Self> {
        let (file, rank) = (self.file(), self.rank());
        let (across_file, across_rank) = self.across(joined);
        [
            Self::from_coordinates(file - 1, rank),
            Self::from_coordinates(file, rank - 1),
            Self::from_coordinates(file + 1, rank),
            Self::from_coordinates(file, rank + 1),
            across_rank.and_then(|rank| Self::from_coordinates(file, rank)),
            across_file.and_then(|file| Self::from_coordinates(file, rank)),
        ]
        .into_iter()
        .flatten()
    }

    /// Returns diagonal cells in northwest, southwest, northeast, southeast order.
    ///
    /// Joined edges append the diagonals across them: across top or bottom from west to east,
    /// across a side from south to north, and last the opposite corner when both are joined.
    pub fn diagonals(self, joined: JoinedEdges) -> impl Iterator<Item = Self> {
        let (file, rank) = (self.file(), self.rank());
        let (across_file, across_rank) = self.across(joined);
        [
            Self::from_coordinates(file - 1, rank - 1),
            Self::from_coordinates(file - 1, rank + 1),
            Self::from_coordinates(file + 1, rank - 1),
            Self::from_coordinates(file + 1, rank + 1),
            across_rank.and_then(|rank| Self::from_coordinates(file - 1, rank)),
            across_rank.and_then(|rank| Self::from_coordinates(file + 1, rank)),
            across_file.and_then(|file| Self::from_coordinates(file, rank - 1)),
            across_file.and_then(|file| Self::from_coordinates(file, rank + 1)),
            across_file
                .zip(across_rank)
                .and_then(|(file, rank)| Self::from_coordinates(file, rank)),
        ]
        .into_iter()
        .flatten()
    }

    /// The file and the rank this cell borders across a joined edge.
    const fn across(self, joined: JoinedEdges) -> (Option<i8>, Option<i8>) {
        const fn opposite(index: i8, last: i8) -> Option<i8> {
            if index == 0 {
                Some(last)
            } else if index == last {
                Some(0)
            } else {
                None
            }
        }
        (
            if joined.sides {
                opposite(self.file(), LAST_FILE)
            } else {
                None
            },
            if joined.top_bottom {
                opposite(self.rank(), LAST_RANK)
            } else {
                None
            },
        )
    }

    /// Whether this cell sits in the westmost or eastmost file.
    pub(crate) const fn in_outer_file(self) -> bool {
        self.file() == 0 || self.file() == LAST_FILE
    }

    /// Whether this cell is one of the four corners of the realm.
    pub(crate) const fn is_realm_corner(self) -> bool {
        self.in_outer_file() && (self.rank() == 0 || self.rank() == LAST_RANK)
    }

    /// Returns the non-wrapping Manhattan distance between two cells.
    #[must_use]
    pub const fn manhattan_distance(self, other: Self) -> u8 {
        self.file().abs_diff(other.file()) + self.rank().abs_diff(other.rank())
    }

    const fn file(self) -> i8 {
        (self.0 / RANK_COUNT).cast_signed()
    }

    const fn rank(self) -> i8 {
        (self.0 % RANK_COUNT).cast_signed()
    }

    fn from_coordinates(file: i8, rank: i8) -> Option<Self> {
        if (0..=LAST_FILE).contains(&file) && (0..=LAST_RANK).contains(&rank) {
            Some(Self(
                file.cast_unsigned() * RANK_COUNT + rank.cast_unsigned(),
            ))
        } else {
            None
        }
    }
}

/// Translates a complete square footprint without allocating.
#[must_use]
pub(crate) fn translated_square(area: SquareArea, from: Cell, to: Cell) -> Option<SquareArea> {
    Some([
        area[0].translated(from, to)?,
        area[1].translated(from, to)?,
        area[2].translated(from, to)?,
        area[3].translated(from, to)?,
    ])
}

/// Translates a square footprint, falling back to rank wraparound when needed.
#[must_use]
pub(crate) fn translated_square_connecting(
    area: SquareArea,
    from: Cell,
    to: Cell,
    joined: JoinedEdges,
) -> Option<SquareArea> {
    translated_square(area, from, to).or_else(|| {
        if !joined.top_bottom {
            return None;
        }
        let file_delta = to.file() - from.file();
        let rank_delta = to.rank() - from.rank();
        let mut translated = [from; 4];
        for (index, cell) in area.into_iter().enumerate() {
            let file = cell.file() + file_delta;
            let mut rank = cell.rank() + rank_delta;
            if !(0..=LAST_FILE).contains(&file) {
                return None;
            }
            while rank < 0 {
                rank += RANK_COUNT.cast_signed();
            }
            while rank > LAST_RANK {
                rank -= RANK_COUNT.cast_signed();
            }
            translated[index] = Cell::from_coordinates(file, rank)?;
        }
        Some(translated)
    })
}

impl fmt::Display for Cell {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let file = char::from(b'A' + self.0 / RANK_COUNT);
        let rank = char::from(b'1' + self.0 % RANK_COUNT);
        write!(formatter, "{file}{rank}")
    }
}

impl FromStr for Cell {
    type Err = CellParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl Serialize for Cell {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Cell {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(de::Error::custom)
    }
}

/// A string was not an exact realm cell name from A1 through E4.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CellParseError;

impl fmt::Display for CellParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("cell must be an uppercase name from A1 through E4")
    }
}

impl Error for CellParseError {}

/// A realm occupancy layer.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[repr(u8)]
#[serde(rename_all = "lowercase")]
pub enum Region {
    /// The normal surface layer.
    Surface,
    /// The burrowed layer.
    Underground,
    /// The submerged layer.
    Underwater,
    /// The Void layer.
    Void,
}

/// A realm layer a minion can reach only through a region ability.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LowerRegion {
    /// The burrowed layer.
    Underground,
    /// The submerged layer.
    Underwater,
    /// The Void layer.
    Void,
}

impl From<LowerRegion> for Region {
    fn from(region: LowerRegion) -> Self {
        match region {
            LowerRegion::Underground => Self::Underground,
            LowerRegion::Underwater => Self::Underwater,
            LowerRegion::Void => Self::Void,
        }
    }
}

/// A cell and occupancy layer at the JSON boundary.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    /// Realm cell.
    pub cell: Cell,
    /// Occupancy layer.
    pub region: Region,
}

#[cfg(test)]
mod tests {
    use super::{Cell, JoinedEdges, translated_square, translated_square_connecting};

    #[test]
    fn square_areas_are_the_twelve_canonical_file_major_footprints() {
        let values = Cell::SQUARE_AREAS.map(|area| area.map(|cell| cell.to_string()));
        assert_eq!(
            values,
            [
                ["A1", "A2", "B1", "B2"],
                ["A2", "A3", "B2", "B3"],
                ["A3", "A4", "B3", "B4"],
                ["B1", "B2", "C1", "C2"],
                ["B2", "B3", "C2", "C3"],
                ["B3", "B4", "C3", "C4"],
                ["C1", "C2", "D1", "D2"],
                ["C2", "C3", "D2", "D3"],
                ["C3", "C4", "D3", "D4"],
                ["D1", "D2", "E1", "E2"],
                ["D2", "D3", "E2", "E3"],
                ["D3", "D4", "E3", "E4"],
            ]
        );
    }

    #[test]
    fn square_translation_preserves_order_and_rejects_off_board_destinations() {
        let area = Cell::SQUARE_AREAS[5];
        assert_eq!(
            translated_square(area, area[0], Cell::parse("B2").expect("cell")),
            Some(Cell::SQUARE_AREAS[4])
        );
        assert_eq!(
            translated_square(area, area[0], Cell::parse("A4").expect("cell")),
            None
        );
    }

    #[test]
    fn wrapped_square_areas_are_the_four_top_bottom_wrapped_footprints() {
        let values = Cell::WRAPPED_SQUARE_AREAS.map(|area| area.map(|cell| cell.to_string()));
        assert_eq!(
            values,
            [
                ["A1", "A4", "B1", "B4"],
                ["B1", "B4", "C1", "C4"],
                ["C1", "C4", "D1", "D4"],
                ["D1", "D4", "E1", "E4"],
            ]
        );
    }

    #[test]
    fn connecting_translation_wraps_a_canonical_footprint_across_the_top_edge() {
        let area = Cell::SQUARE_AREAS[3];
        let anchor = Cell::parse("B1").expect("anchor");
        let wrapped = Cell::parse("B4").expect("wrapped anchor");
        let mut translated = translated_square_connecting(
            area,
            anchor,
            wrapped,
            JoinedEdges {
                top_bottom: true,
                sides: false,
            },
        )
        .expect("wrapped translation")
        .map(Cell::index);
        translated.sort_unstable();
        let mut expected = Cell::WRAPPED_SQUARE_AREAS[1].map(Cell::index);
        expected.sort_unstable();
        assert_eq!(translated, expected);
        assert_eq!(
            translated_square_connecting(area, anchor, wrapped, JoinedEdges::default()),
            None
        );
    }
}
