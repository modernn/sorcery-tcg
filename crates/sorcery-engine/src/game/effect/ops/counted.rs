//! Draws, losses and looks whose size the board decides, and ends of a program.

use std::collections::BTreeSet;

use super::super::{EffectFrame, Game, GameError, OutcomeLog};
use crate::ability::{DeckEnd, SpatialRelation, Special};
use crate::action::DeckZone;
use crate::deck::Rarity;
use crate::game::{CardFacts, Region, Seat, json, other_seat, seat_index, shuffle};

const BOTH: [Seat; 2] = [Seat::North, Seat::South];

impl Game {
    pub(in crate::game) fn end_program(&self, frame: &mut EffectFrame) -> Result<(), GameError> {
        frame.cursor = self
            .compiled_ability(frame.card_id, frame.entry)
            .ok_or(GameError::IllegalAction)?
            .effects
            .len();
        Ok(())
    }

    fn named_subtype(&self, card: crate::game::CardId, wanted: &str) -> Result<bool, GameError> {
        let card = &self.rules.cards[usize::from(card.0)];
        let (subtypes, known) = match &card.facts {
            CardFacts::Minion(facts) => (&facts.subtypes, facts.undead && wanted == "Undead"),
            CardFacts::Artifact(facts) => (&facts.subtypes, false),
            _ => return Ok(false),
        };
        if known {
            return Ok(true);
        }
        let subtypes = subtypes.as_ref().ok_or_else(|| {
            GameError::UnsupportedMechanic(format!("{} lists no subtypes", card.id))
        })?;
        Ok(subtypes.iter().any(|own| own == wanted))
    }

    /// How many cards the controller draws, each from the deck they like.
    pub(in crate::game) fn counted_draws(
        &self,
        frame: &EffectFrame,
        what: Special,
    ) -> Result<u8, GameError> {
        let count = match what {
            Special::DrawPerUniqueAlly | Special::DrawPerRarity => {
                let mut rarities = Vec::new();
                for unit in &self.position.units {
                    if unit.controller != frame.source.controller {
                        continue;
                    }
                    if let CardFacts::Minion(facts) =
                        &self.rules.cards[usize::from(unit.card.card_id.0)].facts
                    {
                        // A token has no rarity.
                        rarities
                            .extend(facts.rarity.or(facts.ordinary.then_some(Rarity::Ordinary)));
                    }
                }
                if what == Special::DrawPerUniqueAlly {
                    rarities
                        .iter()
                        .filter(|own| **own == Rarity::Unique)
                        .count()
                } else {
                    [
                        Rarity::Ordinary,
                        Rarity::Exceptional,
                        Rarity::Elite,
                        Rarity::Unique,
                    ]
                    .iter()
                    .filter(|wanted| rarities.contains(wanted))
                    .count()
                }
            }
            Special::DrawPerUndeadOrInstrument => {
                let (region, cells) = self.effect_anchor(&frame.source)?;
                let mut names = BTreeSet::new();
                for unit in &self.position.units {
                    if unit.region == region
                        && Self::footprints_nearby(&cells, &Self::unit_occupied_cells(unit))
                        && self.named_subtype(unit.card.card_id, "Undead")?
                    {
                        names.insert(unit.card.card_id.0);
                    }
                }
                let near = self.selected_artifacts(region, &cells, SpatialRelation::Nearby);
                for artifact in &self.position.artifacts {
                    if near.contains(&artifact.card.instance_id)
                        && self.named_subtype(artifact.card.card_id, "Instrument")?
                    {
                        names.insert(artifact.card.card_id.0);
                    }
                }
                names.len()
            }
            _ => return Err(GameError::IllegalAction),
        };
        u8::try_from(count).map_err(|_| GameError::IllegalAction)
    }

    pub(super) fn op_counted(
        &mut self,
        frame: &mut EffectFrame,
        what: Special,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let seat = frame.source.controller;
        let source = frame.source.instance_id.clone();
        match what {
            Special::Done => self.end_program(frame)?,
            Special::DoneIfChosen | Special::DoneUnlessChosen => {
                if frame.chosen.is_some() == (what == Special::DoneIfChosen) {
                    self.end_program(frame)?;
                }
            }
            Special::DoneUnlessThreeDead => {
                let dead = self.position.players[seat_index(seat)]
                    .cemetery
                    .iter()
                    .filter(|card| {
                        matches!(
                            self.rules.cards[usize::from(card.card_id.0)].facts,
                            CardFacts::Minion(_)
                        )
                    })
                    .count();
                if dead < 3 {
                    self.end_program(frame)?;
                }
            }
            Special::DrawPerVoidMinion | Special::EachDrawsPerFaerie => {
                let mut count = 0;
                for unit in &self.position.units {
                    count += usize::from(if what == Special::DrawPerVoidMinion {
                        unit.region == Region::Void
                    } else {
                        self.named_subtype(unit.card.card_id, "Faerie")?
                    });
                }
                let count = u8::try_from(count).map_err(|_| GameError::IllegalAction)?;
                let seats = if what == Special::DrawPerVoidMinion {
                    vec![seat]
                } else {
                    vec![seat, other_seat(seat)]
                };
                for seat in seats {
                    let from = (DeckZone::Spellbook, DeckEnd::Top);
                    self.apply_draws_from(seat, &source, from, count, outcomes);
                }
            }
            Special::LosePerEvil => {
                let losses = BOTH.map(|seat| {
                    let realm = self
                        .position
                        .units
                        .iter()
                        .filter(|unit| unit.controller == seat && self.minion_is_evil(unit));
                    let dead = self.position.players[seat_index(seat)]
                        .cemetery
                        .iter()
                        .filter(|card| {
                            matches!(&self.rules.cards[usize::from(card.card_id.0)].facts,
                                CardFacts::Minion(facts) if facts.is_evil())
                        });
                    u16::try_from(realm.count() + dead.count()).unwrap_or(u16::MAX)
                });
                for (seat, loss) in BOTH.into_iter().zip(losses) {
                    self.apply_avatar_life_loss(seat, loss, &source, outcomes);
                }
            }
            Special::FillLife => {
                for seat in BOTH {
                    self.heal_avatar(seat, u64::from(u16::MAX), &source, outcomes)?;
                }
            }
            Special::HalveMostLife => self.halve_most_life(&source, outcomes)?,
            Special::ShuffleSpellbook => shuffle(
                &mut self.position.players[seat_index(seat)].spellbook,
                &mut self.position.prng,
                "program_shuffle",
                &mut self.program_draws,
            )?,
            Special::RevealOpponentHand => {
                let player = &self.position.players[seat_index(other_seat(seat))];
                let shown: Vec<_> = player
                    .hand_spellbook
                    .iter()
                    .chain(&player.hand_atlas)
                    .map(|card| self.rules.cards[usize::from(card.card_id.0)].id.clone())
                    .collect();
                outcomes.push("hand-revealed", || {
                    json!({"cardIds": shown, "seat": other_seat(seat), "sourceInstanceId": source})
                });
            }
            Special::PayOne => {
                let player = &mut self.position.players[seat_index(seat)];
                player.mana = player.mana.checked_sub(1).ok_or(GameError::IllegalAction)?;
                outcomes.push(
                    "mana-paid",
                    || json!({"amount": 1, "seat": seat, "sourceInstanceId": source}),
                );
            }
            Special::LifePaysNextSpell => {
                self.life_pays_next_spell(seat);
                outcomes.push(
                    "spell-deal-made",
                    || json!({"deal": "life-for-mana", "seat": seat, "sourceInstanceId": source}),
                );
            }
            Special::HostNextDragon => {
                let host = frame.source.realm.clone().ok_or(GameError::IllegalAction)?;
                self.host_next_dragon(seat, host);
                outcomes.push(
                    "spell-deal-made",
                    || json!({"deal": "free-dragon", "seat": seat, "sourceInstanceId": source}),
                );
            }
            Special::GainOneMana => {
                let player = &mut self.position.players[seat_index(seat)];
                player.mana = player.mana.checked_add(1).ok_or(GameError::IllegalAction)?;
                outcomes.push(
                    "mana-gained",
                    || json!({"amount": 1, "seat": seat, "sourceInstanceId": source}),
                );
            }
            Special::DiscardBoth => {
                let both = [frame.held_card.take(), frame.chosen_card.take()];
                for card in both.into_iter().flatten() {
                    if let Some(card) = self.take_from_zones(&card) {
                        self.discard_card(frame, card, outcomes);
                    }
                }
            }
            Special::BanishChosenArtifact => self.banish_chosen_artifact(frame, outcomes)?,
            Special::SetOffGenesis => self.set_off_chosen_genesis(frame)?,
            Special::RandomBoon
            | Special::UntapSource
            | Special::DoubleNextStrike
            | Special::WitchingHour
            | Special::TakeWardedNear => self.boon_or_theft(frame, what, outcomes)?,
            Special::HoldUnit => frame.held_unit.clone_from(&frame.chosen),
            Special::FightHeld | Special::WardChosenSite | Special::TransformChosenSite => {
                self.fight_or_transform(frame, what, outcomes)?
            }
            _ => self.look(frame, what, outcomes)?,
        }
        Ok(())
    }

    fn halve_most_life(
        &mut self,
        source: &crate::game::IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        for seat in BOTH {
            if self.avatar_is_trapped(seat) {
                continue;
            }
            let avatar = &mut self.position.players[seat_index(seat)].avatar;
            let CardFacts::Avatar(facts) =
                &self.rules.cards[usize::from(avatar.card.card_id.0)].facts
            else {
                return Err(GameError::IllegalAction);
            };
            let most = avatar
                .life_limit
                .unwrap_or(u16::from(facts.life))
                .div_ceil(2);
            avatar.life_limit = Some(most);
            avatar.life = avatar.life.min(most);
            let life = avatar.life;
            outcomes.push(
                "avatar-most-life-halved",
                || json!({"life": life, "most": most, "seat": seat, "sourceInstanceId": source}),
            );
        }
        Ok(())
    }

    fn look(
        &mut self,
        frame: &mut EffectFrame,
        what: Special,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let seat = frame.source.controller;
        let source = frame.source.instance_id.clone();
        match what {
            Special::RevealTopSpell => {
                frame.chosen_card = None;
                let victim = other_seat(seat);
                let spellbook = &mut self.position.players[seat_index(victim)].spellbook;
                let Some(card) = spellbook.first().cloned() else {
                    return Ok(());
                };
                let definition = &self.rules.cards[usize::from(card.card_id.0)];
                outcomes.push("spell-revealed", || {
                    json!({"cardId": definition.id, "instanceId": card.instance_id,
                        "seat": victim, "sourceInstanceId": source})
                });
                if matches!(definition.facts, CardFacts::Minion(_)) {
                    frame.chosen_card = Some(card.instance_id);
                } else {
                    spellbook.rotate_left(1);
                }
            }
            Special::LookTopSeven | Special::LookNextFive => {
                let count = if what == Special::LookNextFive { 5 } else { 7 };
                frame.looked = self.position.players[seat_index(seat)]
                    .spellbook
                    .iter()
                    .take(count)
                    .map(|card| card.instance_id.clone())
                    .collect();
            }
            Special::TakeLooked => {
                let Some(card) = frame
                    .chosen_card
                    .take()
                    .and_then(|card| self.take_from_zones(&card))
                else {
                    self.end_program(frame)?;
                    frame.cursor -= 1;
                    return Ok(());
                };
                outcomes.push(
                    "looked-card-taken",
                    || json!({"seat": seat, "sourceInstanceId": source}),
                );
                // Of several with the same name only one may be taken; the rest stay looked at.
                frame.taken_names.push(card.card_id);
                self.position.players[seat_index(seat)]
                    .hand_spellbook
                    .push(card);
            }
            Special::LookedToBottom | Special::LookedToBottomShuffled => {
                let spellbook = &mut self.position.players[seat_index(seat)].spellbook;
                let (mut looked, kept): (Vec<_>, Vec<_>) = std::mem::take(spellbook)
                    .into_iter()
                    .partition(|card| frame.looked.contains(&card.instance_id));
                if what == Special::LookedToBottomShuffled {
                    shuffle(
                        &mut looked,
                        &mut self.position.prng,
                        "program_shuffle",
                        &mut self.program_draws,
                    )?;
                }
                *spellbook = kept;
                spellbook.extend(looked);
                frame.looked.clear();
            }
            Special::TradeHeldCard => {
                let (Some(given), Some(taken)) = (frame.held_card.take(), frame.chosen_card.take())
                else {
                    return Ok(());
                };
                let (Some(given), Some(taken)) =
                    (self.take_from_zones(&given), self.take_from_zones(&taken))
                else {
                    return Err(GameError::IllegalAction);
                };
                outcomes.push("cards-traded", || {
                    json!({"given": self.rules.cards[usize::from(given.card_id.0)].id,
                        "seat": seat, "sourceInstanceId": source,
                        "taken": self.rules.cards[usize::from(taken.card_id.0)].id})
                });
                let player = &mut self.position.players[seat_index(seat)];
                player.collection.push(given);
                player.hand_spellbook.push(taken);
            }
            _ => return Err(GameError::IllegalAction),
        }
        Ok(())
    }
}
