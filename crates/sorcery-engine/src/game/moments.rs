//! Abilities that trigger when something happens anywhere they watch.
//!
//! What happens in the middle of an action is only noted. The triggers go one after another, in
//! the order they were set off, once the action and everything it started is over.

use super::effect::{EffectSource, RealmReference};
use super::triggers::GenesisTrigger;
use super::{
    AbilityEntry, ActionDescriptor, CardId, Cell, DamageOrigin, FightOrigin, Game, GameError,
    IdentityHash, IssuedAction, Location, OutcomeLog, PendingCombat, Phase, Region, Seat,
    UnitDamageSource, UnitPosition, UnitTarget,
};
use crate::ability::Moment;
use crate::facts::MinionFacts;

/// A card whose ability works now.
struct Watcher {
    card_id: CardId,
    source: EffectSource,
    when: Moment,
    /// A site watches every level near it, anything else only its own.
    every_level: bool,
    bearer: Option<IdentityHash>,
}

impl Game {
    fn watchers(&self) -> Result<Vec<Watcher>, GameError> {
        let mut found = Vec::new();
        let when = |card_id: CardId| {
            self.rules.cards[usize::from(card_id.0)]
                .facts
                .moment()
                .map(|ability| ability.when)
        };
        for (seat, player) in [Seat::North, Seat::South]
            .into_iter()
            .zip(&self.position.players)
        {
            let card = &player.avatar.card;
            if let Some(when) = when(card.card_id) {
                found.push(Watcher {
                    card_id: card.card_id,
                    source: self.unit_effect_source(&UnitTarget::Avatar {
                        instance_id: card.instance_id.clone(),
                        seat,
                    })?,
                    when,
                    every_level: false,
                    bearer: None,
                });
            }
        }
        for unit in &self.position.units {
            if let Some(when) = when(unit.card.card_id)
                && !self.minion_abilities_lost(unit)
            {
                found.push(Watcher {
                    card_id: unit.card.card_id,
                    source: self.unit_effect_source(&UnitTarget::Minion {
                        instance_id: unit.card.instance_id.clone(),
                        seat: unit.controller,
                    })?,
                    when,
                    every_level: false,
                    bearer: None,
                });
            }
        }
        for cell in Cell::ALL {
            if let Some(site) = &self.position.sites[cell.index()]
                && let Some(when) = when(site.card.card_id)
                && !self.site_abilities_lost(cell)
            {
                found.push(Watcher {
                    card_id: site.card.card_id,
                    source: Self::site_effect_source(site, cell, site.controller),
                    when,
                    every_level: true,
                    bearer: None,
                });
            }
        }
        for artifact in &self.position.artifacts {
            // Nobody controls an artifact that lies loose, so nobody uses it.
            if let Some(when) = when(artifact.card.card_id)
                && let Some(bearer) = artifact.bearer()
                && self.artifact_source_active(artifact)
            {
                let place = self.artifact_location(artifact)?;
                found.push(Watcher {
                    card_id: artifact.card.card_id,
                    source: EffectSource {
                        instance_id: artifact.card.instance_id.clone(),
                        owner: artifact.card.owner,
                        controller: bearer.seat(),
                        realm: Some(RealmReference::from_card(&artifact.card)),
                        actor: None,
                        region: place.region,
                        cells: vec![place.cell],
                        damage: UnitDamageSource {
                            card: artifact.card.card_id,
                            origin: DamageOrigin::Other,
                            current_power: 0,
                            lethal: false,
                        },
                    },
                    when,
                    every_level: false,
                    bearer: Some(bearer.instance_id().clone()),
                });
            }
        }
        Ok(found)
    }

    /// Notes the trigger of every watcher the event answers to.
    fn note_moment(
        &mut self,
        place: Option<Location>,
        chosen: Option<&UnitTarget>,
        sets_off: impl Fn(&Watcher) -> bool,
    ) -> Result<(), GameError> {
        for watcher in self.watchers()? {
            if !sets_off(&watcher) {
                continue;
            }
            let mut frame = self.effect_frame(
                watcher.card_id,
                AbilityEntry::Moment,
                watcher.source,
                None,
                None,
                None,
            )?;
            frame.chosen_location = place;
            frame.chosen = chosen.map(|unit| self.unit_reference(unit)).transpose()?;
            self.position.waiting_moments.push(frame);
        }
        Ok(())
    }

    /// A minion is about to leave the realm as a corpse; it is no longer among the units.
    pub(super) fn note_minion_death(&mut self, corpse: &UnitPosition) -> Result<(), GameError> {
        if !self.rules.has_moments {
            return Ok(());
        }
        let facts: &MinionFacts = self.minion_facts_of(corpse);
        let in_water = corpse.region == Region::Underwater && !facts.submerge;
        let cells = Self::unit_occupied_cells(corpse).to_vec();
        let (controller, region) = (corpse.controller, corpse.region);
        // Where one drowned, the top of the site is the place.
        for wanted in [false, true] {
            self.note_moment(
                Some(Location {
                    cell: corpse.location,
                    region: if wanted { Region::Surface } else { region },
                }),
                None,
                |watcher| {
                    matches!(watcher.when, Moment::MinionDiesNearby { enemy, drowned }
                        if drowned == wanted
                            && (!drowned || in_water)
                            && (!enemy || watcher.source.controller != controller))
                        && (watcher.every_level || watcher.source.region == region)
                        && Self::footprints_nearby(&watcher.source.cells, &cells)
                },
            )?;
        }
        Ok(())
    }

    pub(super) fn note_minion_damaged(
        &mut self,
        instance_id: &IdentityHash,
    ) -> Result<(), GameError> {
        if !self.rules.has_moments {
            return Ok(());
        }
        self.note_moment(None, None, |watcher| {
            matches!(watcher.when, Moment::SourceDamaged {})
                && watcher.source.instance_id == *instance_id
        })
    }

    pub(super) fn note_spellcast(&mut self, caster: &IdentityHash) -> Result<(), GameError> {
        if !self.rules.has_moments {
            return Ok(());
        }
        self.note_moment(None, None, |watcher| {
            matches!(watcher.when, Moment::CasterCasts {})
                && watcher
                    .bearer
                    .as_ref()
                    .unwrap_or(&watcher.source.instance_id)
                    == caster
        })
    }

    pub(super) fn note_surfacing(&mut self, instance_id: &IdentityHash) -> Result<(), GameError> {
        if !self.rules.has_moments {
            return Ok(());
        }
        self.note_moment(None, None, |watcher| {
            matches!(watcher.when, Moment::ComesUp {}) && watcher.source.instance_id == *instance_id
        })
    }

    /// Notes a fight that is over, before its dead leave.
    pub(super) fn note_fight(
        &mut self,
        combat: &PendingCombat,
        dead: &[IdentityHash],
        defeated: &[Seat],
    ) -> Result<(), GameError> {
        if !self.rules.has_moments {
            return Ok(());
        }
        let attacker = &combat.attacker_instance_id;
        let killed = combat.origin == FightOrigin::Attack
            && combat.combatants.iter().any(|enemy| {
                enemy.seat() != combat.attacking_seat
                    && match enemy {
                        UnitTarget::Avatar { seat, .. } => defeated.contains(seat),
                        UnitTarget::Minion { instance_id, .. } => dead.contains(instance_id),
                    }
            });
        if killed {
            self.note_moment(None, None, |watcher| {
                matches!(watcher.when, Moment::KillsInAttack {})
                    && watcher.source.instance_id == *attacker
            })?;
        }
        let turn = self.position.turn_number;
        let fighters: Vec<_> = combat
            .combatants
            .iter()
            .map(|unit| unit.instance_id().clone())
            .chain([attacker.clone()])
            .collect();
        let fought = self
            .position
            .moments
            .fought
            .take()
            .filter(|(then, _)| *then == turn)
            .map_or_else(Vec::new, |(_, fought)| fought);
        self.note_moment(None, None, |watcher| {
            matches!(watcher.when, Moment::FirstFight {})
                && fighters.contains(&watcher.source.instance_id)
                && !fought.contains(&watcher.source.instance_id)
        })?;
        self.position.moments.fought = Some((turn, fought.into_iter().chain(fighters).collect()));
        Ok(())
    }

    pub(super) fn note_draw(&mut self, seat: Seat) {
        // Nothing that draws can fail, so a failure waits for the end of the action.
        if self.rules.has_moments && self.note_draw_now(seat).is_err() {
            self.position.drawn_by.push(seat);
        }
    }

    fn note_draw_now(&mut self, seat: Seat) -> Result<(), GameError> {
        self.note_moment(None, None, |watcher| {
            matches!(watcher.when, Moment::PlayerDraws { opponent }
                if !opponent || watcher.source.controller != seat)
        })
    }

    /// Notes a Magic whose one pick is an allied minion, before it is cast.
    pub(super) fn note_magic_on_ally(&mut self, action: &IssuedAction) -> Result<(), GameError> {
        if !self.rules.has_moments {
            return Ok(());
        }
        let ActionDescriptor::CastMagic {
            ally,
            caster_instance_id,
            target,
            target_artifact_instance_id: None,
            target_aura_instance_id: None,
            ..
        } = &action.descriptor
        else {
            return Ok(());
        };
        let picked: Vec<_> = ally.iter().chain(target).collect();
        let [picked @ UnitTarget::Minion { seat, .. }] = picked[..] else {
            return Ok(());
        };
        if *seat != action.seat {
            return Ok(());
        }
        self.note_moment(None, Some(picked), |watcher| {
            matches!(watcher.when, Moment::BearerCastsMagicOnAlly {})
                && watcher.bearer.as_ref() == Some(caster_instance_id)
        })
    }

    /// Lets the waiting triggers go while nothing else is under way.
    pub(super) fn release_moments(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        loop {
            for seat in std::mem::take(&mut self.position.drawn_by) {
                self.note_draw_now(seat)?;
            }
            let quiet = matches!(
                self.position.phase,
                Phase::Main
                    | Phase::Draw
                    | Phase::Movement
                    | Phase::Attack
                    | Phase::Defend
                    | Phase::Intercept
            );
            if self.position.terminal.is_some() {
                self.position.waiting_moments.clear();
            }
            if self.position.waiting_moments.is_empty() || !quiet || self.resolution_is_paused() {
                return Ok(());
            }
            let frame = self.position.waiting_moments.remove(0);
            self.begin_genesis_triggers(vec![GenesisTrigger::Compiled(frame)], outcomes)?;
        }
    }
}
