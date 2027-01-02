//! The collection: up to ten spells outside the decks that only a card can reach. Its owner sees
//! it, the opponent sees how many cards are left in it.

use super::effect::EffectFrame;
use super::{
    ActionDescriptor, ArtifactEffect, ArtifactPlacement, ArtifactPosition, CardFacts, CardId,
    CardInstance, CardSource, Cell, DamageCasualties, DamageOrigin, Game, GameError, IdentityHash,
    IssuedAction, Location, OutcomeLog, Phase, Region, Seat, UnitDamageSource, UnitKind,
    UnitTarget, Value, held_spells, json, seat_index,
};
use crate::ability::{CardFilter, CardZone, CollectionRequirement};
use crate::deck::Rarity;

/// Which cards of the collection may be cast.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Wanted {
    Ordinary,
    Named(CardId),
    /// A marked minion of this subtype, which arrives disabled.
    Marked(String),
    /// Whatever a card's own ability names.
    Filter(CardFilter),
}

/// One cast from the collection, offered before anything else the player could do.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct CollectionCast {
    seat: Seat,
    source: IdentityHash,
    /// The unit that casts it, a Spellcaster for this spell. Without one any Spellcaster may.
    caster: Option<IdentityHash>,
    /// The only square the minion may be summoned to.
    cell: Option<Cell>,
    wanted: Wanted,
    from: CardZone,
    /// The Magic is banished once it is spent.
    banished: bool,
    /// The spell on its way, when its cast waits for another answer.
    casting: Option<IdentityHash>,
}

fn unresolved(what: &str) -> GameError {
    GameError::UnsupportedMechanic(format!("{what} is unresolved"))
}

impl Game {
    pub(super) fn collection_cast_value(&self, cast: &CollectionCast) -> Value {
        json!({
            "card": match &cast.wanted {
                Wanted::Ordinary => Value::Null,
                Wanted::Marked(subtype) => json!({"marked": subtype}),
                Wanted::Filter(cards) => {
                    json!({"banished": cast.banished, "cards": cards, "from": cast.from})
                }
                Wanted::Named(card_id) => json!(self.rules.cards[usize::from(card_id.0)].id),
            },
            "casterInstanceId": cast.caster,
            "casting": cast.casting,
            "cell": cast.cell,
            "seat": cast.seat,
            "sourceInstanceId": cast.source,
        })
    }

    fn begin_collection_cast(&mut self, cast: CollectionCast) -> Result<(), GameError> {
        if self.position.collection_cast.is_some() {
            return Err(unresolved("a second cast from the collection meanwhile"));
        }
        if self.position.active_seat != cast.seat {
            return Err(unresolved(
                "a cast from the collection on the opponent's turn",
            ));
        }
        self.position.collection_cast = Some(cast);
        Ok(())
    }

    /// Whether this minion casts the spell of the open offer, whatever else it can do.
    pub(super) fn casts_from_collection(&self, instance_id: &IdentityHash) -> bool {
        self.position
            .collection_cast
            .as_ref()
            .is_some_and(|cast| cast.caster.as_ref() == Some(instance_id))
    }

    fn is_wanted(&self, card: &CardInstance, wanted: &Wanted) -> bool {
        match wanted {
            Wanted::Named(card_id) => card.card_id == *card_id,
            Wanted::Filter(cards) => self.card_passes(card, cards),
            Wanted::Marked(subtype) => {
                matches!(&self.rules.cards[usize::from(card.card_id.0)].facts,
                    CardFacts::Minion(facts)
                        if facts.collection_mark && facts.subtypes.as_ref().is_some_and(|own| own.contains(subtype)))
            }
            Wanted::Ordinary => match &self.rules.cards[usize::from(card.card_id.0)].facts {
                CardFacts::Minion(facts) => facts.ordinary,
                CardFacts::Magic(facts) => facts.ordinary,
                CardFacts::Aura(facts) => facts.ordinary,
                CardFacts::Artifact(facts) => facts.rarity == Some(Rarity::Ordinary),
                CardFacts::Avatar(_) | CardFacts::Site(_) => false,
            },
        }
    }

    /// The casts of the open offer. Each card is looked at as if it were in the hand.
    fn collection_casts(&self, cast: &CollectionCast) -> Result<Vec<IssuedAction>, GameError> {
        let mut actions = Vec::new();
        for card in self.zone_cards(cast.seat, cast.from) {
            if !self.is_wanted(card, &cast.wanted) {
                continue;
            }
            let mut projected = self.clone();
            projected.take_from_zones(&card.instance_id);
            projected.position.players[seat_index(cast.seat)]
                .hand_spellbook
                .push(card.clone());
            let mut offered = Vec::new();
            projected.append_main_actions(&mut offered)?;
            actions.extend(offered.into_iter().filter(|action| {
                held_spells::cast_parts(&action.descriptor).is_some_and(|(spell, caster)| {
                    *spell == card.instance_id
                        && cast.caster.as_ref().is_none_or(|only| only == caster)
                }) && cast.cell.is_none_or(|only| {
                    matches!(&action.descriptor,
                        ActionDescriptor::SummonMinion { cell, .. } if *cell == only)
                })
            }));
        }
        Ok(actions)
    }

    /// Offers the open cast and nothing else. Returns whether one is open.
    pub(super) fn append_collection_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<bool, GameError> {
        let Some(cast) = &self.position.collection_cast else {
            return Ok(false);
        };
        actions.extend(self.collection_casts(cast)?);
        let descriptor = ActionDescriptor::ChooseAbilityMay {
            accept: false,
            source_instance_id: cast.source.clone(),
        };
        let label = descriptor
            .state_independent_label()
            .ok_or(GameError::IllegalAction)?;
        self.push_action(actions, descriptor, label);
        Ok(true)
    }

    /// Takes the answer to an open offer. Returns whether the action was a refusal, which needs
    /// nothing more; a cast goes on from the hand.
    pub(super) fn answer_collection_cast(
        &mut self,
        action: &IssuedAction,
    ) -> Result<bool, GameError> {
        if self.position.phase != Phase::Main {
            return Ok(false);
        }
        let Some(cast) = self.position.collection_cast.clone() else {
            return Ok(false);
        };
        if action.seat != self.acting_controller()
            || action.state_version != self.position.state_version
        {
            return Err(GameError::IllegalAction);
        }
        if let ActionDescriptor::ChooseAbilityMay {
            accept: false,
            source_instance_id,
        } = &action.descriptor
            && *source_instance_id == cast.source
        {
            self.position.collection_cast = None;
            self.position.state_version += 1;
            return Ok(true);
        }
        if !self
            .collection_casts(&cast)?
            .iter()
            .any(|offered| offered.descriptor == action.descriptor)
        {
            return Err(GameError::IllegalAction);
        }
        let (spell, _) =
            held_spells::cast_parts(&action.descriptor).ok_or(GameError::IllegalAction)?;
        let card = self
            .take_from_zones(spell)
            .ok_or(GameError::IllegalAction)?;
        self.position.players[seat_index(cast.seat)]
            .hand_spellbook
            .push(card);
        if let Some(open) = &mut self.position.collection_cast {
            open.casting = Some(spell.clone());
        }
        Ok(false)
    }

    /// Ends the offer once its spell has left the hand, or when nothing in it can be cast.
    pub(super) fn settle_collection_cast(&mut self) -> Result<(), GameError> {
        let Some(cast) = &self.position.collection_cast else {
            return Ok(());
        };
        if let Some(spell) = &cast.casting {
            if !self.position.players[seat_index(cast.seat)]
                .hand_spellbook
                .iter()
                .any(|card| card.instance_id == *spell)
            {
                if cast.banished {
                    self.position.banished_when_spent.push(spell.clone());
                }
                self.position.collection_cast = None;
            } else if self.position.phase == Phase::Main {
                return Err(unresolved("a cast from the collection that was given up"));
            }
            return Ok(());
        }
        if self.position.phase != Phase::Main {
            return Ok(());
        }
        if self.position.active_seat != cast.seat || self.position.decision_seat != cast.seat {
            return Err(unresolved("a cast from the collection after the turn"));
        }
        if self.collection_casts(cast)?.is_empty() {
            self.position.collection_cast = None;
        }
        Ok(())
    }

    /// A site lets its controller cast one named minion onto it.
    pub(super) fn op_cast_from_collection(
        &mut self,
        frame: &EffectFrame,
        card: &str,
        requires: Option<CollectionRequirement>,
    ) -> Result<(), GameError> {
        let seat = frame.source.controller;
        if requires.is_some_and(|needed| {
            self.elemental_affinities(seat)[needed.affinity as usize] < u64::from(needed.at_least)
        }) {
            return Ok(());
        }
        let Some(card_id) = self.named_in_collection(seat, card) else {
            return Ok(());
        };
        let (_, cells) = self.effect_anchor(&frame.source)?;
        let [cell] = cells[..] else {
            return Err(GameError::IllegalAction);
        };
        self.begin_collection_cast(CollectionCast {
            seat,
            source: frame.source.instance_id.clone(),
            caster: None,
            cell: Some(cell),
            wanted: Wanted::Named(card_id),
            from: CardZone::Collection,
            banished: false,
            casting: None,
        })
    }

    /// Lets the controller cast one card a filter names from a collection or cemetery.
    pub(super) fn op_cast_card(
        &mut self,
        frame: &EffectFrame,
        (from, cards): (CardZone, &CardFilter),
        (by_source, at_source, banished): (bool, bool, bool),
    ) -> Result<(), GameError> {
        let seat = frame.source.controller;
        if self.cards_in_zone(seat, from, cards).is_empty() {
            return Ok(());
        }
        let cell = if at_source {
            let (_, cells) = self.effect_anchor(&frame.source)?;
            let [cell] = cells[..] else {
                return Err(unresolved("a cast onto the squares of a large unit"));
            };
            Some(cell)
        } else {
            None
        };
        self.begin_collection_cast(CollectionCast {
            seat,
            source: frame.source.instance_id.clone(),
            caster: by_source.then(|| frame.source.instance_id.clone()),
            cell,
            wanted: Wanted::Filter(cards.clone()),
            from,
            banished,
            casting: None,
        })
    }

    /// The same for any marked minion of a subtype, which arrives disabled.
    pub(super) fn op_cast_marked_from_collection(
        &mut self,
        frame: &EffectFrame,
        subtype: &str,
    ) -> Result<(), GameError> {
        let (_, cells) = self.effect_anchor(&frame.source)?;
        let [cell] = cells[..] else {
            return Err(GameError::IllegalAction);
        };
        self.begin_collection_cast(CollectionCast {
            seat: frame.source.controller,
            source: frame.source.instance_id.clone(),
            caster: None,
            cell: Some(cell),
            wanted: Wanted::Marked(subtype.to_owned()),
            from: CardZone::Collection,
            banished: false,
            casting: None,
        })
    }

    /// Disables a minion that the open offer lets in disabled, before anything else sees it.
    pub(super) fn disable_marked_arrival(
        &mut self,
        instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some(cast) = &self.position.collection_cast else {
            return Ok(());
        };
        if !matches!(cast.wanted, Wanted::Marked(_)) || cast.casting.as_ref() != Some(instance_id) {
            return Ok(());
        }
        let (seat, source) = (cast.seat, cast.source.clone());
        self.apply_disable_minions_until_next_turn(
            &[(instance_id.clone(), UnitKind::Minion, seat)],
            seat,
            &source,
            outcomes,
        )
    }

    fn named_in_collection(&self, seat: Seat, name: &str) -> Option<CardId> {
        self.position.players[seat_index(seat)]
            .collection
            .iter()
            .map(|card| card.card_id)
            .find(|card_id| self.rules.cards[usize::from(card_id.0)].id == name)
    }

    /// Puts one named artifact from the collection on the source's site and rolls it as far as it
    /// goes in the chosen direction. It damages every unit it passes and stays where it stops.
    pub(super) fn op_roll_from_collection(
        &mut self,
        frame: &EffectFrame,
        name: &str,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<DamageCasualties, GameError> {
        let none = DamageCasualties {
            minions: Vec::new(),
            avatars: Vec::new(),
        };
        let seat = frame.source.controller;
        let Some(card_id) = self.named_in_collection(seat, name) else {
            return Ok(none);
        };
        if !matches!(&self.rules.cards[usize::from(card_id.0)].facts,
            CardFacts::Artifact(facts) if facts.effect
                == ArtifactEffect::TapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPathFour)
        {
            return Err(unresolved(
                "rolling an artifact that doesn't roll by itself",
            ));
        }
        let direction = frame.shot.ok_or(GameError::IllegalAction)?.direction;
        let (_, cells) = self.effect_anchor(&frame.source)?;
        let [cell] = cells[..] else {
            return Err(GameError::IllegalAction);
        };
        let path = self.maximal_roll_path(
            Location {
                cell,
                region: Region::Surface,
            },
            direction,
        );
        let destination = *path.last().ok_or(GameError::IllegalAction)?;
        let player = &mut self.position.players[seat_index(seat)];
        let index = player
            .collection
            .iter()
            .position(|card| card.card_id == card_id)
            .ok_or(GameError::IllegalAction)?;
        let mut card = player.collection.remove(index);
        card.enter_realm()?;
        let artifact = card.instance_id.clone();
        outcomes.push("artifact-rolled-from-collection", || {
            json!({
                "cardId": name,
                "direction": direction,
                "instanceId": artifact,
                "owner": card.owner,
                "path": path,
                "seat": seat,
                "sourceInstanceId": frame.source.instance_id,
            })
        });
        self.position.artifacts.push(ArtifactPosition {
            card,
            placement: ArtifactPlacement::Loose {
                location: destination.cell,
                region: destination.region,
            },
        });
        let amount = u16::from(super::ARTIFACT_ROLL_DAMAGE_AMOUNT);
        let targets: Vec<_> = self
            .rolling_boulder_damage_targets(&path, destination, None, amount)?
            .into_iter()
            .map(|(target, _)| {
                let kind = match target {
                    UnitTarget::Avatar { .. } => UnitKind::Avatar,
                    UnitTarget::Minion { .. } => UnitKind::Minion,
                };
                (target.instance_id().clone(), kind, target.seat())
            })
            .collect();
        if targets.is_empty() {
            return Ok(none);
        }
        let casualties = self.apply_area_damage(
            targets,
            amount,
            UnitDamageSource {
                card: card_id,
                origin: DamageOrigin::Other,
                current_power: 0,
                lethal: false,
            },
            ("artifact-roll-damage-allocated", &artifact),
            outcomes,
        )?;
        self.finish_damage_group(casualties.minions, casualties.avatars, outcomes)
    }

    /// The carried artifacts `seat` may give up for an Ordinary spell of the collection, each
    /// only while there is one its bearer could cast.
    pub(super) fn artifact_collection_descriptors(
        &self,
        seat: Seat,
    ) -> Result<Vec<ActionDescriptor>, GameError> {
        let mut descriptors = Vec::new();
        if !self.artifact_activation_window(seat)
            || self.position.collection_cast.is_some()
            || self.position.players[seat_index(seat)]
                .collection
                .is_empty()
        {
            return Ok(descriptors);
        }
        for artifact in &self.position.artifacts {
            if self.artifact_facts(artifact)?.effect
                != ArtifactEffect::SacrificeToCastOrdinaryFromCollection
                || !self.artifact_source_active(artifact)
            {
                continue;
            }
            let Some(bearer) = artifact.bearer() else {
                continue;
            };
            if bearer.seat() != seat || !self.granted_unit_ability_available(bearer)? {
                continue;
            }
            let source = artifact.card.instance_id.clone();
            let cast = CollectionCast {
                seat,
                source: source.clone(),
                caster: Some(bearer.instance_id().clone()),
                cell: None,
                wanted: Wanted::Ordinary,
                from: CardZone::Collection,
                banished: false,
                casting: None,
            };
            let mut after = self.clone();
            after.take_targeted_artifact(&source)?;
            after.position.collection_cast = Some(cast.clone());
            if !after.collection_casts(&cast)?.is_empty() {
                descriptors.push(ActionDescriptor::ActivateProgram {
                    source_instance_id: source,
                    target: None,
                    target_location: None,
                    banished_instance_id: None,
                    user_instance_id: None,
                });
            }
        }
        Ok(descriptors)
    }

    pub(super) fn apply_artifact_collection_cast_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::ActivateProgram {
            source_instance_id: artifact_instance_id,
            ..
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let seat = action.seat;
        if !self
            .artifact_collection_descriptors(seat)?
            .contains(&action.descriptor)
        {
            return Err(GameError::IllegalAction);
        }
        let bearer = self
            .position
            .artifacts
            .iter()
            .find(|artifact| artifact.card.instance_id == *artifact_instance_id)
            .and_then(ArtifactPosition::bearer)
            .ok_or(GameError::IllegalAction)?
            .instance_id()
            .clone();
        let artifact = self.take_targeted_artifact(artifact_instance_id)?;
        let owner = artifact.card.owner;
        let token = artifact.card.source == CardSource::Token;
        let card_id = self.rules.cards[usize::from(artifact.card.card_id.0)]
            .id
            .clone();
        outcomes.push("artifact-sacrificed", || {
            json!({
                "cardId": card_id,
                "instanceId": artifact_instance_id,
                "owner": owner,
                "seat": seat,
                "sourceInstanceId": bearer,
            })
        });
        if !token {
            self.position.players[seat_index(owner)]
                .cemetery
                .push(artifact.card);
        }
        self.begin_collection_cast(CollectionCast {
            seat,
            source: artifact_instance_id.clone(),
            caster: Some(bearer),
            cell: None,
            wanted: Wanted::Ordinary,
            from: CardZone::Collection,
            banished: false,
            casting: None,
        })?;
        self.position.state_version += 1;
        Ok(())
    }
}
