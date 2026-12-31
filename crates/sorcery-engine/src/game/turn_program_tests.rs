//! Settling between turn triggers when a token takes the place of the dead.

use serde_json::{Value, json};

use super::{
    CardId, CardInstance, CardSource, Cell, Game, OutcomeLog, Phase, Region, Seat, SitePosition,
    SummonPlacement, TemporaryModifierKind,
};
use crate::canonical::{IdentityHash, identity_hash};
use crate::synthetic::selfplay_manifest_with;

const PROVIDER: &str = "north-spell-1";
const GUARD: &str = "north-spell-2";
const MAKER: &str = "north-spell-3";
const TOKEN: &str = "north-spell-4";

fn id(label: &str) -> IdentityHash {
    identity_hash(&json!({"turn-program-test": label})).expect("test identity")
}

fn minion(extra: &Value) -> Value {
    let mut facts = json!({"cardType": "minion", "attack": 1, "defense": 1, "manaCost": 0,
        "thresholds": {"air": 0, "earth": 0, "fire": 0, "water": 0}});
    facts
        .as_object_mut()
        .expect("facts")
        .extend(extra.as_object().expect("extra facts").clone());
    facts
}

fn card(game: &Game, name: &str, source: CardSource) -> CardInstance {
    let index = game
        .rules
        .cards
        .iter()
        .position(|card| card.id == name)
        .expect("fixture card");
    let mut card = CardInstance {
        card_id: CardId(u16::try_from(index).expect("card index")),
        instance_id: id(name),
        owner: Seat::North,
        realm_entry: 0,
        source,
    };
    card.enter_realm().expect("realm entry");
    card
}

/// The token has the controller and marks of the dead maker, and the guard keeps its place in the
/// realm, so only the units' identities show that the realm changed. The guard has lost its last
/// spellcaster by then and with it its Ward.
#[test]
fn settling_repeats_when_a_token_replaces_the_dead() {
    let manifest = selfplay_manifest_with(9218, |manifest| {
        let cards = &mut manifest["cards"];
        cards[PROVIDER] = minion(&json!({"defense": 5, "otherNearbyAlliesPowerBonus": 1}));
        cards[GUARD] =
            minion(&json!({"ward": true, "disabledUnlessAdjacentAlliedSpellcaster": true}));
        cards[MAKER] = minion(
            &json!({"spellcaster": true, "deathriteProgram": {"effects": [
            {"op": "summon-token", "token": TOKEN, "count": 1, "destination": "source"}]}}),
        );
        cards[TOKEN] = minion(&json!({"manaCost": null, "token": true}));
        manifest["decks"]["north"]["spellbook"]
            .as_array_mut()
            .expect("north spellbook")
            .retain(|card| card != TOKEN);
    });
    let mut game = Game::from_manifest_json(&manifest).expect("fixture");
    game.position.phase = Phase::Main;
    game.position.active_seat = Seat::North;
    game.position.decision_seat = Seat::North;
    // Away from the avatar, which is a spellcaster too.
    let cell = Cell::parse("A2").expect("fixture cell");
    let site = card(&game, "north-site-1", CardSource::Atlas);
    game.position.sites[cell.index()] = Some(SitePosition {
        card: site,
        controller: Seat::North,
        last_flight_turn: None,
        warded: false,
    });
    for name in [GUARD, MAKER, PROVIDER] {
        let unit = SummonPlacement {
            card: card(&game, name, CardSource::Spellbook),
            controller: Seat::North,
            lance_count: 0,
            location: cell,
            occupied_cells: None,
            region: Region::Surface,
            stealthed: false,
            warded: name == GUARD,
        }
        .into_unit();
        game.position.units.push(unit);
    }
    game.position.units[1].damage = 1;
    let mut events = Vec::new();
    let opened = game
        .settle_turn_trigger_consequences(&mut OutcomeLog::Record(&mut events))
        .expect("settled fixture");
    assert!(!opened && events.is_empty(), "nothing to settle yet");

    game.position.units[2].temporary_modifiers.grant(
        TemporaryModifierKind::Silence,
        1,
        id("silence"),
    );
    game.settle_turn_trigger_consequences(&mut OutcomeLog::Record(&mut events))
        .expect("settlement");

    let names = game
        .position
        .units
        .iter()
        .map(|unit| {
            game.rules.cards[usize::from(unit.card.card_id.0)]
                .id
                .as_str()
        })
        .collect::<Vec<_>>();
    assert_eq!(names, [GUARD, PROVIDER, TOKEN]);
    assert!(!game.position.units[0].warded);
}
