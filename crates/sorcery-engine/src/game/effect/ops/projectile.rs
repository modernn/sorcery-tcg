//! Projectiles shot by a composed ability: a direction chosen once, then one or more flights.
//!
//! A projectile never targets. It leaves from the shooter's location, stays in that region and
//! ends at the first location without one. Hits are picked while the flight is followed, and the
//! whole flight then deals its damage as one group.

use super::super::{
    AbilityEntry, EffectFrame, EffectSettlement, Game, GameError, IdentityHash, Location,
    OutcomeLog, RealmReference, ResolutionContinuation, Seat, UnitKind, UnitQuery, UnitTarget,
    Value, json,
};
use crate::ability::ProjectileAmount;
use crate::action::ProjectileDirection;
use crate::board::Cell;
use crate::facts::ElementSet;
use crate::game::choices::{AbilityChoiceSpec, PendingAbilityChoice};
use crate::game::{
    DamageCasualties, DamageOrigin, EngineRandomDraw, IssuedAction, Phase, TemporaryControlExpiry,
};

/// The direction every later projectile of the program takes, and the shooter's location it
/// leaves from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::game) struct ShotDirection {
    pub(in crate::game) origin: Cell,
    pub(in crate::game) direction: ProjectileDirection,
}

impl ShotDirection {
    pub(in crate::game) fn value(self) -> Value {
        json!({ "origin": self.origin, "direction": self.direction })
    }
}

/// A projectile in flight: where it is, and what it has hit on the way.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::game) struct ProjectileFlight {
    /// The location still to be resolved, or `None` once the flight has ended.
    location: Option<Location>,
    /// The locations already passed, which index an amount listed by location.
    passed: usize,
    /// Every unit hit so far. None is hit twice, whether or not it was damaged.
    struck: Vec<RealmReference>,
    /// The unit just hit, while its damage may still be declined.
    deciding: Option<RealmReference>,
    /// Hits whose damage is still to be dealt, as one group.
    undealt: Vec<(RealmReference, u16)>,
}

impl ProjectileFlight {
    pub(in crate::game) fn value(&self) -> Value {
        json!({
            "location": self.location,
            "passed": self.passed,
            "struck": self.struck.iter().map(RealmReference::value).collect::<Vec<_>>(),
            "deciding": self.deciding.as_ref().map(RealmReference::value),
            "undealt": self.undealt.iter().map(|(reference, amount)| {
                json!({ "object": reference.value(), "amount": amount })
            }).collect::<Vec<_>>(),
        })
    }
}

/// What the runner does after a projectile operation.
pub(in crate::game) enum ProjectileStep {
    /// The flight waits for its controller to pick which of several units it hits.
    ChooseHit,
    /// The flight is over and its deaths, if any, are to be settled.
    Landed(DamageCasualties),
}

/// The operands of the projectile operation being executed.
#[derive(Clone)]
struct ProjectileOperands {
    amount: ProjectileAmount,
    piercing: bool,
    optional_damage: bool,
    element: Option<crate::ability::DamageElement>,
}

impl ProjectileOperands {
    /// Amounts listed by location are dealt one location at a time, deaths included.
    const fn settles_each_location(&self) -> bool {
        matches!(self.amount, ProjectileAmount::ByLocation(_))
    }
}

impl Game {
    /// The operation just before the cursor, which stays there while a flight is open.
    fn projectile_operands(&self, frame: &EffectFrame) -> Result<ProjectileOperands, GameError> {
        let effect = self
            .compiled_ability(frame.card_id, frame.entry)
            .zip(frame.cursor.checked_sub(1))
            .and_then(|(program, index)| program.effects.get(index));
        let Some(crate::ability::Effect::Projectile {
            amount,
            piercing,
            optional_damage,
            element,
        }) = effect
        else {
            return Err(GameError::IllegalAction);
        };
        Ok(ProjectileOperands {
            amount: amount.clone(),
            piercing: *piercing,
            optional_damage: *optional_damage,
            element: *element,
        })
    }

    /// Follows one projectile until it needs a choice, deals damage or ends.
    pub(in crate::game) fn op_projectile(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<ProjectileStep, GameError> {
        let operands = self.projectile_operands(frame)?;
        if frame.flight.is_none() {
            self.launch_projectile(frame, outcomes)?;
        }
        loop {
            let flight = frame.flight.as_ref().ok_or(GameError::IllegalAction)?;
            let ended = flight.location.is_none();
            if ended || (operands.settles_each_location() && !flight.undealt.is_empty()) {
                let casualties = self.deal_projectile_damage(frame, &operands, outcomes)?;
                if ended {
                    frame.flight = None;
                } else {
                    frame.cursor -= 1;
                }
                return Ok(ProjectileStep::Landed(casualties));
            }
            if let Some(reference) = &flight.deciding {
                if self.referenced_unit(reference).is_some() {
                    return Ok(ProjectileStep::ChooseHit);
                }
                self.pass_projectile_location(frame, &operands, None)?;
                continue;
            }
            let mut candidates = self.projectile_hit_candidates(frame)?;
            if candidates.len() > 1 {
                return Ok(ProjectileStep::ChooseHit);
            }
            match candidates.pop() {
                Some(target) => self.hit_with_projectile(frame, &operands, &target)?,
                None => self.pass_projectile_location(frame, &operands, None)?,
            }
        }
    }

    fn launch_projectile(
        &self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let shot = frame.shot.ok_or(GameError::IllegalAction)?;
        // The rules do not say where a further projectile leaves from once its shooter has
        // moved or gone, so that case is refused rather than guessed.
        let (region, cells) = self.effect_anchor(&frame.source)?;
        if !cells.contains(&shot.origin) {
            return Err(GameError::UnsupportedMechanic(
                "a further projectile after its shooter moved is unresolved".to_owned(),
            ));
        }
        outcomes.push("projectile-shot", || {
            json!({
                "direction": shot.direction,
                "origin": shot.origin,
                "region": region,
                "seat": frame.source.controller,
                "sourceInstanceId": frame.source.instance_id,
            })
        });
        frame.flight = Some(ProjectileFlight {
            location: Some(Location {
                cell: shot.origin,
                region,
            }),
            passed: 0,
            struck: Vec::new(),
            deciding: None,
            undealt: Vec::new(),
        });
        Ok(())
    }

    /// The units the projectile can hit at its current location, in instance order.
    fn projectile_hit_candidates(&self, frame: &EffectFrame) -> Result<Vec<UnitTarget>, GameError> {
        let shot = frame.shot.ok_or(GameError::IllegalAction)?;
        let flight = frame.flight.as_ref().ok_or(GameError::IllegalAction)?;
        let Some(location) = flight.location else {
            return Ok(Vec::new());
        };
        let shooter = frame.source.realm.as_ref().or(frame.source.actor.as_ref());
        let mut candidates = Vec::new();
        for (instance_id, kind, seat) in self.query_units(UnitQuery {
            region: Some(location.region),
            cells: Some(&[location.cell]),
            kind: None,
            controller: None,
            exclude: shooter.map(RealmReference::instance_id),
        }) {
            // Allies beside the shooter are passed; allies further along are hit.
            if (location.cell == shot.origin && seat == frame.source.controller)
                || flight
                    .struck
                    .iter()
                    .any(|hit| *hit.instance_id() == instance_id)
            {
                continue;
            }
            if kind == UnitKind::Minion {
                let unit = self
                    .position
                    .units
                    .iter()
                    .find(|unit| unit.card.instance_id == instance_id)
                    .ok_or(GameError::IllegalAction)?;
                if self.minion_has_active_stealth(unit) {
                    continue;
                }
            }
            candidates.push(match kind {
                UnitKind::Avatar => UnitTarget::Avatar { instance_id, seat },
                UnitKind::Minion => UnitTarget::Minion { instance_id, seat },
            });
        }
        candidates.sort_unstable_by(|left, right| left.instance_id().cmp(right.instance_id()));
        Ok(candidates)
    }

    /// Hits the unit. Its damage waits for a decision when the controller may decline it.
    fn hit_with_projectile(
        &self,
        frame: &mut EffectFrame,
        operands: &ProjectileOperands,
        target: &UnitTarget,
    ) -> Result<(), GameError> {
        let reference = self.unit_reference(target)?;
        let flight = frame.flight.as_mut().ok_or(GameError::IllegalAction)?;
        flight.struck.push(reference.clone());
        if operands.optional_damage {
            flight.deciding = Some(reference);
            return Ok(());
        }
        self.pass_projectile_location(frame, operands, Some(reference))
    }

    /// Ends the current location, recording the unit to damage there, and moves on.
    fn pass_projectile_location(
        &self,
        frame: &mut EffectFrame,
        operands: &ProjectileOperands,
        damaged: Option<RealmReference>,
    ) -> Result<(), GameError> {
        let shot = frame.shot.ok_or(GameError::IllegalAction)?;
        let passed = frame
            .flight
            .as_ref()
            .map(|flight| flight.passed)
            .ok_or(GameError::IllegalAction)?;
        let undealt = damaged
            .map(|reference| {
                let amount = match &operands.amount {
                    ProjectileAmount::Each(quantity) => {
                        self.effect_quantity(frame, *quantity, frame.source.controller)?
                    }
                    ProjectileAmount::ByLocation(amounts) => {
                        u16::from(*amounts.get(passed).ok_or(GameError::IllegalAction)?)
                    }
                };
                Ok::<_, GameError>((reference, amount))
            })
            .transpose()?;
        let flight = frame.flight.as_mut().ok_or(GameError::IllegalAction)?;
        let location = flight.location.ok_or(GameError::IllegalAction)?;
        let stopped = undealt.is_some() && !operands.piercing;
        flight.undealt.extend(undealt);
        flight.deciding = None;
        flight.passed += 1;
        let spent = matches!(&operands.amount, ProjectileAmount::ByLocation(amounts)
            if flight.passed >= amounts.len());
        flight.location = (!stopped && !spent)
            .then(|| Self::projectile_step(location.cell, shot.direction))
            .flatten()
            .filter(|cell| self.location_exists_in_region(*cell, location.region))
            .map(|cell| Location {
                cell,
                region: location.region,
            });
        Ok(())
    }

    /// Deals the waiting damage as one group against one snapshot of defenses.
    fn deal_projectile_damage(
        &mut self,
        frame: &mut EffectFrame,
        operands: &ProjectileOperands,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<DamageCasualties, GameError> {
        let undealt = std::mem::take(
            &mut frame
                .flight
                .as_mut()
                .ok_or(GameError::IllegalAction)?
                .undealt,
        );
        if undealt.is_empty() {
            return Ok(DamageCasualties::default());
        }
        if let Some(reference) = &frame.source.realm
            && let Some((kind, seat)) = self.referenced_unit(reference)
        {
            frame.source.damage = self
                .combatant_damage_stats(kind, seat, &reference.instance_id)?
                .1;
        }
        let mut source = frame.source.damage;
        if let Some(element) = operands.element {
            source.origin = DamageOrigin::Ability(ElementSet::only(element.element()));
        }
        let mut hits = Vec::new();
        for (reference, amount) in undealt {
            // A counted amount can be zero: the unit is hit but no damage is dealt.
            let Some((kind, seat)) = self.referenced_unit(&reference).filter(|_| amount > 0) else {
                continue;
            };
            let id = reference.instance_id().clone();
            let status = self.unit_damage_status(kind, seat, &id)?;
            hits.push((id, kind, seat, amount, status));
        }
        for (id, _, _, amount, _) in &hits {
            outcomes.push("projectile-damage-allocated", || {
                let mut event = json!({
                    "amount": amount,
                    "sourceInstanceId": frame.source.instance_id,
                    "targetInstanceId": id,
                });
                if let Some(element) = operands.element {
                    event["element"] = json!(element);
                }
                event
            });
        }
        let mut casualties = DamageCasualties::default();
        for (id, kind, seat, amount, status) in hits {
            let result = self.apply_simple_damage_with_status(
                kind, seat, &id, amount, source, status, outcomes,
            )?;
            if result.lethal_damage_dealt {
                casualties.minions.push(id);
            }
            if result.avatar_defeated && !casualties.avatars.contains(&seat) {
                casualties.avatars.push(seat);
            }
        }
        let casualties = self.finish_damage_group(casualties.minions, casualties.avatars)?;
        // Hitting something is an interaction even when the damage is prevented; a miss is not.
        // A caster's own interaction belongs to casting the Magic. What its Stealth held under
        // control goes back now and is settled with the deaths, not before them.
        if let Some(reference) = &frame.source.realm
            && let Some((kind, seat)) = self.referenced_unit(reference)
            && self.mark_unit_interaction(kind, seat, reference.instance_id())?
        {
            outcomes.push(
                "stealth-lost",
                || json!({ "instanceId": reference.instance_id(), "seat": seat }),
            );
            if self.revert_matching_temporary_controls_without_settlement(
                outcomes,
                |effect, stealthed| {
                    effect.expiry == TemporaryControlExpiry::UntilStealthLost && !stealthed
                },
            )? {
                frame.pending_settlement = Some(EffectSettlement::Region);
            }
        }
        Ok(casualties)
    }

    /// Pauses for a direction, or for the unit hit among several at one location.
    pub(in crate::game) fn begin_projectile_choice(
        &mut self,
        mut frame: EffectFrame,
        spec: AbilityChoiceSpec,
    ) -> Result<(), GameError> {
        if spec == AbilityChoiceSpec::Direction {
            frame.shot = None;
            (frame.source.region, frame.source.cells) = self.effect_anchor(&frame.source)?;
            // A caster on several locations casts from one of them. Whether its projectile must
            // leave from that one is not settled.
            if frame.entry == AbilityEntry::Magic && frame.source.cells.len() > 1 {
                return Err(GameError::UnsupportedMechanic(
                    "a projectile from a caster on several locations is unresolved".to_owned(),
                ));
            }
        }
        let controller = frame.source.controller;
        self.position.pending_ability_choice = Some(Box::new(PendingAbilityChoice {
            frame: Box::new(frame),
            spec,
            continuation: None,
            interrupted: self.position.pending_ability_choice.take(),
            return_phase: self.position.phase,
            return_decision_seat: self.position.decision_seat,
        }));
        self.position.phase = Phase::AbilityChoice;
        self.position.decision_seat = controller;
        Ok(())
    }

    pub(in crate::game) fn append_projectile_direction_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
        frame: &EffectFrame,
    ) {
        for origin in &frame.source.cells {
            for direction in [
                ProjectileDirection::East,
                ProjectileDirection::North,
                ProjectileDirection::South,
                ProjectileDirection::West,
            ] {
                let descriptor = crate::action::ActionDescriptor::ChooseAbilityDirection {
                    origin: *origin,
                    shot_direction: direction,
                    source_instance_id: frame.source.instance_id.clone(),
                };
                let label = descriptor
                    .state_independent_label()
                    .expect("direction choice label");
                self.push_action(actions, descriptor, label);
            }
        }
    }

    /// The units offered while a flight waits: several that could be hit, or the one that was
    /// hit and may be left undamaged.
    pub(in crate::game) fn projectile_hit_choices(
        &self,
        frame: &EffectFrame,
    ) -> Result<Vec<UnitTarget>, GameError> {
        let deciding = frame
            .flight
            .as_ref()
            .and_then(|flight| flight.deciding.as_ref());
        let Some(reference) = deciding else {
            return self.projectile_hit_candidates(frame);
        };
        Ok(self
            .referenced_unit(reference)
            .map(|(kind, seat)| {
                let instance_id = reference.instance_id().clone();
                match kind {
                    UnitKind::Avatar => UnitTarget::Avatar { instance_id, seat },
                    UnitKind::Minion => UnitTarget::Minion { instance_id, seat },
                }
            })
            .into_iter()
            .collect())
    }

    /// Whether the open choice is about damage that the controller may decline.
    pub(in crate::game) fn projectile_damage_may_be_declined(frame: &EffectFrame) -> bool {
        frame
            .flight
            .as_ref()
            .is_some_and(|flight| flight.deciding.is_some())
    }

    /// Commits an answer and puts the operation back so that the flight goes on.
    pub(in crate::game) fn answer_projectile_choice(
        &self,
        frame: &mut EffectFrame,
        target: Option<&UnitTarget>,
    ) -> Result<(), GameError> {
        let operands = self.projectile_operands(frame)?;
        if Self::projectile_damage_may_be_declined(frame) {
            let damaged = target
                .map(|target| self.unit_reference(target))
                .transpose()?;
            self.pass_projectile_location(frame, &operands, damaged)?;
        } else {
            self.hit_with_projectile(frame, &operands, target.ok_or(GameError::IllegalAction)?)?;
        }
        frame.cursor -= 1;
        Ok(())
    }

    /// Settlement emptied the location the flight waited at: the operation simply goes on.
    pub(in crate::game) fn reopen_projectile(frame: &mut EffectFrame) {
        frame.cursor -= 1;
    }

    pub(in crate::game) fn apply_ability_direction_choice_action(
        &mut self,
        seat: Seat,
        source: &IdentityHash,
        shot: ShotDirection,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        let pending = self
            .position
            .pending_ability_choice
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        if self.position.phase != Phase::AbilityChoice
            || seat != pending.frame.source.controller
            || source != &pending.frame.source.instance_id
            || pending.spec != AbilityChoiceSpec::Direction
            || !pending.frame.source.cells.contains(&shot.origin)
        {
            return Err(GameError::IllegalAction);
        }
        let mut pending = self
            .position
            .pending_ability_choice
            .take()
            .expect("pending direction choice");
        pending.frame.shot = Some(shot);
        outcomes.push("ability-direction-choice-committed", || {
            json!({
                "seat": seat,
                "sourceInstanceId": source,
                "direction": shot.direction,
                "origin": shot.origin,
            })
        });
        self.resume_ability_choice(*pending, outcomes, random_draws)?;
        self.position.state_version += 1;
        Ok(())
    }

    /// Settles a projectile's deaths before the program's next operation.
    pub(in crate::game) fn settle_projectile_deaths(
        &mut self,
        frame: EffectFrame,
        casualties: &DamageCasualties,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.begin_minion_deaths_with_continuation(
            &casualties.minions,
            &casualties.avatars,
            self.position.phase,
            self.position.active_seat,
            Some(ResolutionContinuation::Effect(Box::new(frame))),
            outcomes,
            None,
        )
    }
}
