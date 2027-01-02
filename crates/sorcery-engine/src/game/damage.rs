//! Damage transactions, prevention and region settlement.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

impl Game {
    pub(super) fn apply_simultaneous_unit_damage(
        &mut self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
        sources: &[(u16, UnitDamageSource)],
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<DamageResult, GameError> {
        let status = self.unit_damage_status(kind, seat, instance_id)?;
        self.apply_unit_damage_transaction(kind, seat, instance_id, sources, status, outcomes)
    }

    pub(super) fn apply_simple_damage(
        &mut self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
        amount: u16,
        source: UnitDamageSource,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<DamageResult, GameError> {
        let status = self.unit_damage_status(kind, seat, instance_id)?;
        self.apply_simple_damage_with_status(
            kind,
            seat,
            instance_id,
            amount,
            source,
            status,
            outcomes,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "single-source callers preserve the simultaneous target snapshot"
    )]
    pub(super) fn apply_simple_damage_with_status(
        &mut self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
        amount: u16,
        source: UnitDamageSource,
        status: UnitDamageStatus,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<DamageResult, GameError> {
        self.apply_unit_damage_transaction(
            kind,
            seat,
            instance_id,
            &[(amount, source)],
            status,
            outcomes,
        )
    }

    pub(super) fn damage_after_prevention(
        sources: &[(u16, UnitDamageSource)],
        prevention: DamagePreventionSnapshot,
    ) -> Result<(u16, bool, Vec<u16>), GameError> {
        let mut total = 0_u16;
        let mut lethal_dealt = false;
        let mut dealt_by_source = Vec::with_capacity(sources.len());
        for (amount, source) in sources {
            let dealt = if prevention.prevents(*source) {
                0
            } else {
                amount.saturating_sub(prevention.reduction)
            };
            total = total.checked_add(dealt).ok_or(GameError::IllegalAction)?;
            lethal_dealt |= source.lethal && dealt > 0;
            dealt_by_source.push(dealt);
        }
        Ok((total, lethal_dealt, dealt_by_source))
    }

    /// Whether this damage is of an element: that of the card dealing it, or the one its
    /// ability names.
    fn damage_has_element(
        &self,
        source: UnitDamageSource,
        element: Element,
    ) -> Result<bool, GameError> {
        if let DamageOrigin::Ability(named) = source.origin
            && named.contains(element)
        {
            return Ok(true);
        }
        self.rules.cards[usize::from(source.card.0)]
            .facts
            .deals_element(element)
            .ok_or(GameError::IllegalAction)
    }

    /// Turns damage of one element into power, once for each source, before a Ward or any
    /// prevention sees it. Replaced damage is never dealt. The power counts at once, so it can
    /// save the minion from the rest of the same damage; strikes made at that moment were
    /// already measured. Damage that something would first raise from zero counts as replaced
    /// too (assumed).
    fn after_replacement<'a>(
        &mut self,
        index: usize,
        sources: &'a [(u16, UnitDamageSource)],
        replaced: Option<(Element, u8)>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<std::borrow::Cow<'a, [(u16, UnitDamageSource)]>, GameError> {
        let mut remaining = std::borrow::Cow::Borrowed(sources);
        let Some((element, power)) = replaced else {
            return Ok(remaining);
        };
        let (instance_id, seat) = {
            let unit = &self.position.units[index];
            (unit.card.instance_id.clone(), unit.controller)
        };
        for (position, (amount, source)) in sources.iter().enumerate() {
            if *amount == 0 || !self.damage_has_element(*source, element)? {
                continue;
            }
            remaining.to_mut()[position].0 = 0;
            outcomes.push(
                "damage-replaced",
                || json!({"amount": amount, "instanceId": instance_id, "seat": seat}),
            );
            self.grant_unit_modifier(
                (instance_id.clone(), UnitKind::Minion, seat),
                TemporaryModifierKind::Power,
                u16::from(power),
                &instance_id,
                None,
                outcomes,
            )?;
        }
        Ok(remaining)
    }

    /// Takes out what the minion's own continuous effect prevents, and records that it was dealt
    /// damage or would have been. That counts while the effect is suppressed too.
    fn after_own_prevention<'a>(
        &mut self,
        index: usize,
        sources: &'a [(u16, UnitDamageSource)],
        prevention: DamagePreventionSnapshot,
    ) -> Result<std::borrow::Cow<'a, [(u16, UnitDamageSource)]>, GameError> {
        let mut remaining = std::borrow::Cow::Borrowed(sources);
        if let Some(subtype) = prevention.site_subtype {
            for (amount, source) in remaining.to_mut() {
                let DamageOrigin::Site(card_id) = source.origin else {
                    continue;
                };
                let CardFacts::Site(facts) = &self.rules.cards[usize::from(card_id.0)].facts else {
                    return Err(GameError::IllegalAction);
                };
                let printed = facts.subtypes.as_deref().ok_or(GameError::IllegalAction)?;
                if printed.iter().any(|name| name == subtype.as_str()) {
                    *amount = 0;
                }
            }
        }
        if sources.iter().all(|(amount, _)| *amount == 0) {
            return Ok(remaining);
        }
        if prevention.everything {
            // Damage that something else prevents altogether leaves the first time for later:
            // the minion's controller would have it in that order.
            if Self::damage_after_prevention(sources, prevention)?.0 == 0 {
                return Ok(remaining);
            }
            for (amount, _) in remaining.to_mut() {
                *amount = 0;
            }
        }
        let turn = self.position.turn_number;
        let unit = &mut self.position.units[index];
        if matches!(&self.rules.cards[usize::from(unit.card.card_id.0)].facts,
            CardFacts::Minion(facts) if facts.static_program.as_ref()
                .and_then(|program| program.damage_prevention())
                .is_some_and(|(_, limit)| limit.is_some()))
        {
            unit.last_damaged_turn = Some(turn);
        }
        Ok(remaining)
    }

    /// Every damage to a unit near a square that raises it, before anything prevents it. No damage
    /// stays no damage.
    fn raised_damage<'a>(
        &self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
        sources: &'a [(u16, UnitDamageSource)],
    ) -> Result<std::borrow::Cow<'a, [(u16, UnitDamageSource)]>, GameError> {
        let avatar = &self.position.players[seat_index(seat)].avatar;
        let (region, cells) = match kind {
            UnitKind::Avatar => (Region::Surface, std::slice::from_ref(&avatar.location)),
            UnitKind::Minion => {
                let unit = self
                    .position
                    .units
                    .iter()
                    .find(|unit| unit.card.instance_id == *instance_id)
                    .ok_or(GameError::IllegalAction)?;
                (unit.region, Self::unit_occupied_cells(unit))
            }
        };
        let standing = (region, cells, seat);
        let is_magic = |source: &UnitDamageSource| {
            matches!(
                self.rules.cards[usize::from(source.card.0)].facts,
                CardFacts::Magic(_)
            )
        };
        let no_magic = sources.iter().any(|(_, source)| is_magic(source))
            && self.combatant_cannot(
                kind,
                seat,
                instance_id,
                crate::ability::StaticAct::BeDamagedByMagic,
            )?;
        let reached: Vec<_> = sources
            .iter()
            .map(|(_, source)| {
                !self.shielded_from(source.card, standing)
                    && !(no_magic && is_magic(source))
                    && !self.minion_shuns(source.card, instance_id)
            })
            .collect();
        let more: u16 = self
            .position
            .damage_raises
            .iter()
            .filter(|raise| {
                region != Region::Void
                    && Self::footprints_nearby(std::slice::from_ref(&raise.cell), cells)
                    && !self.shielded_from_sites(standing)
            })
            .map(|raise| u16::from(raise.amount))
            .sum();
        let mut sources = std::borrow::Cow::Borrowed(sources);
        if self.rules.suppressors.specials
            && kind == UnitKind::Minion
            && self
                .position
                .units
                .iter()
                .any(|unit| unit.card.instance_id == *instance_id && self.minion_is_evil(unit))
        {
            for index in 0..sources.len() {
                if self.slays_evil(sources[index].1.card)? {
                    sources.to_mut()[index].1.lethal = true;
                }
            }
        }
        if more > 0 {
            for (amount, _) in sources.to_mut() {
                if *amount > 0 {
                    *amount = amount.saturating_add(more);
                }
            }
        }
        if reached.contains(&false) {
            for ((amount, _), reached) in sources.to_mut().iter_mut().zip(reached) {
                if !reached {
                    *amount = 0;
                }
            }
        }
        Ok(sources)
    }

    /// Applies one recipient's snapshotted incoming damage. Prevention applies to each source;
    /// one Ward protects against all simultaneous sources, and only dealt damage can be Lethal.
    /// The caller finalizes power casualties after every recipient and concurrent mutation.
    #[expect(
        clippy::too_many_lines,
        reason = "one damage transaction keeps prevention, mutation, and ordered events together"
    )]
    pub(super) fn apply_unit_damage_transaction(
        &mut self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
        sources: &[(u16, UnitDamageSource)],
        status: UnitDamageStatus,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<DamageResult, GameError> {
        let mut sources = self.raised_damage(kind, seat, instance_id, sources)?;
        if self.stopped_at_barricade((kind, seat, instance_id), &sources, outcomes) {
            for (amount, _) in sources.to_mut() {
                *amount = 0;
            }
        }
        let sources = &*sources;
        let amount = sources
            .iter()
            .try_fold(0_u16, |total, (amount, _)| total.checked_add(*amount))
            .ok_or(GameError::IllegalAction)?;
        match kind {
            UnitKind::Minion => {
                let index = status.minion.ok_or(GameError::IllegalAction)?;
                if self
                    .position
                    .units
                    .get(index)
                    .is_none_or(|unit| unit.card.instance_id != *instance_id)
                {
                    return Err(GameError::IllegalAction);
                }
                let sources =
                    self.after_replacement(index, sources, status.prevention.replaced, outcomes)?;
                if amount > 0 && sources.iter().all(|(left, _)| *left == 0) {
                    return Ok(DamageResult {
                        lethal_damage_dealt: false,
                        avatar_defeated: false,
                        dealt_by_source: vec![0; sources.len()],
                    });
                }
                let amount = sources
                    .iter()
                    .try_fold(0_u16, |total, (left, _)| total.checked_add(*left))
                    .ok_or(GameError::IllegalAction)?;
                let remaining = self.after_own_prevention(index, &sources, status.prevention)?;
                let (unwarded, lethal_dealt, mut dealt_by_source) =
                    Self::damage_after_prevention(&remaining, status.prevention)?;
                // Codex Damage lets the controller order prevention. If innate prevention
                // can save the Ward but Ward-first would consume it, no fixed order is valid
                // for every player choice. Reject this interaction until that choice is issued.
                if amount > 0 && unwarded == 0 && self.position.units[index].warded {
                    return Err(GameError::UnsupportedMechanic(
                        "ordering Ward and other damage prevention".to_owned(),
                    ));
                }
                let keeper = self.disable_keeper(&self.position.units[index]).cloned();
                let unit = &mut self.position.units[index];
                let ward_broken = unwarded > 0 && unit.warded;
                if ward_broken {
                    unit.warded = false;
                }
                let dealt = if ward_broken { 0 } else { unwarded };
                if ward_broken {
                    dealt_by_source.fill(0);
                }
                let prevented = dealt < amount;
                unit.damage = unit.damage.saturating_add(dealt);
                let accumulated = unit.damage;
                let mut awakened = dealt > 0 && unit.disabled_until_damaged;
                if awakened {
                    unit.disabled_until_damaged = false;
                    if let Some(source_instance_id) = keeper {
                        awakened = false;
                        unit.disable_effects.push(crate::game::DisableEffect {
                            expires_at_seat: seat,
                            overstayed: true,
                            source_instance_id,
                        });
                    }
                }
                let untaps = matches!(
                    &self.rules.cards[usize::from(unit.card.card_id.0)].facts,
                    CardFacts::Minion(facts) if facts.untaps_at_first_damage_each_turn
                );
                let turn = self.position.turn_number;
                let first = !untaps || unit.last_damaged_turn != Some(turn);
                if untaps && dealt > 0 {
                    unit.last_damaged_turn = Some(turn);
                }
                if status.recovers && first && dealt > 0 {
                    self.position.damage_to_recover.push(instance_id.clone());
                }
                outcomes.push("damage-dealt", || {
                    let mut payload = json!({
                        "amount": dealt,
                        "direct": true,
                        "instanceId": instance_id,
                        "seat": seat,
                    });
                    if !ward_broken {
                        payload["accumulated"] = json!(accumulated);
                    }
                    if prevented {
                        payload["attemptedAmount"] = json!(amount);
                        payload["prevented"] = json!(true);
                    }
                    payload
                });
                if ward_broken {
                    outcomes.push(
                        "ward-broken",
                        || json!({ "instanceId": instance_id, "seat": seat }),
                    );
                }
                if awakened {
                    outcomes.push(
                        "minion-awakened",
                        || json!({ "instanceId": instance_id, "seat": seat }),
                    );
                }
                if dealt > 0 {
                    self.note_minion_damaged(instance_id)?;
                }
                Ok(DamageResult {
                    lethal_damage_dealt: lethal_dealt && dealt > 0,
                    avatar_defeated: false,
                    dealt_by_source,
                })
            }
            UnitKind::Avatar => {
                let avatar = &mut self.position.players[seat_index(seat)].avatar;
                let attempted = amount;
                let (amount, _, dealt_by_source) =
                    Self::damage_after_prevention(sources, status.prevention)?;
                if avatar.card.instance_id != *instance_id {
                    return Err(GameError::IllegalAction);
                }
                if amount == 0 && attempted > 0 {
                    outcomes.push("damage-dealt", || {
                        json!({
                            "amount": 0, "attemptedAmount": attempted, "direct": true,
                            "instanceId": instance_id, "prevented": true, "seat": seat,
                        })
                    });
                    return Ok(DamageResult {
                        lethal_damage_dealt: false,
                        avatar_defeated: false,
                        dealt_by_source,
                    });
                }
                let damage_event = || {
                    let mut event = json!({"amount": amount, "direct": true,
                        "instanceId": instance_id, "seat": seat});
                    if amount < attempted {
                        event["attemptedAmount"] = json!(attempted);
                        event["prevented"] = json!(true);
                    }
                    event
                };
                if avatar.life == 0 {
                    if amount == 0 {
                        return Ok(DamageResult {
                            lethal_damage_dealt: false,
                            avatar_defeated: false,
                            dealt_by_source,
                        });
                    }
                    if avatar.death_door_turn != Some(self.position.turn_number) {
                        outcomes.push("damage-dealt", damage_event);
                        outcomes.push(
                            "death-blow",
                            || json!({ "instanceId": instance_id, "seat": seat }),
                        );
                        return Ok(DamageResult {
                            lethal_damage_dealt: false,
                            avatar_defeated: true,
                            dealt_by_source,
                        });
                    }
                    outcomes.push("damage-dealt", || {
                        json!({
                            "amount": 0,
                            "attemptedAmount": attempted,
                            "direct": true,
                            "instanceId": instance_id,
                            "prevented": true,
                            "seat": seat,
                        })
                    });
                    return Ok(DamageResult {
                        lethal_damage_dealt: false,
                        avatar_defeated: false,
                        dealt_by_source: vec![0; dealt_by_source.len()],
                    });
                }
                if amount == 0 {
                    return Ok(DamageResult {
                        lethal_damage_dealt: false,
                        avatar_defeated: false,
                        dealt_by_source,
                    });
                }
                let old_life = avatar.life;
                avatar.life = avatar.life.saturating_sub(amount);
                let lost = old_life - avatar.life;
                let reached_deaths_door = avatar.life == 0;
                if reached_deaths_door {
                    avatar.death_door_turn = Some(self.position.turn_number);
                }
                let life = avatar.life;
                outcomes.push("damage-dealt", damage_event);
                outcomes.push(
                    "avatar-life-lost",
                    || json!({ "amount": lost, "life": life, "seat": seat }),
                );
                if reached_deaths_door {
                    let turn_number = self.position.turn_number;
                    outcomes.push(
                        "avatar-reached-deaths-door",
                        || json!({ "seat": seat, "turnNumber": turn_number }),
                    );
                }
                self.note_life_lost(seat);
                Ok(DamageResult {
                    lethal_damage_dealt: false,
                    avatar_defeated: false,
                    dealt_by_source,
                })
            }
        }
    }

    /// Current admitted minion subtype membership. Subtype-changing effects must extend
    /// this shared query when admitted; missing legacy metadata is not a negative match.
    pub(super) fn minion_has_subtype(
        &self,
        unit: &UnitPosition,
        required: &str,
    ) -> Result<bool, GameError> {
        self.minion_subtype_membership(unit, required, false)
    }

    /// As [`Self::minion_has_subtype`], except that with `legacy_flags` a minion without a
    /// subtype list answers Demon, Mortal and Undead from its legacy flags, where an absent
    /// flag means no. Only the lowering of a legacy fact may ask this way.
    pub(super) fn minion_subtype_membership(
        &self,
        unit: &UnitPosition,
        required: &str,
        legacy_flags: bool,
    ) -> Result<bool, GameError> {
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        Self::facts_subtype_membership(facts, required, legacy_flags)
    }

    /// [`Self::minion_subtype_membership`] for printed facts, which also answers for a minion
    /// that is not in the realm yet.
    pub(super) fn facts_subtype_membership(
        facts: &crate::facts::MinionFacts,
        required: &str,
        legacy_flags: bool,
    ) -> Result<bool, GameError> {
        let Some(subtypes) = facts.subtypes.as_deref() else {
            return match required {
                "Demon" if legacy_flags => Ok(facts.demon),
                "Mortal" if legacy_flags => Ok(facts.mortal),
                "Undead" if legacy_flags => Ok(facts.undead),
                _ => Err(GameError::UnsupportedMechanic(
                    "subtype predicate requires complete minion subtype metadata".to_owned(),
                )),
            };
        };
        // Evil is no printed type: it stands for three of them.
        if required == "Evil" {
            return Ok(Self::facts_are_evil(facts));
        }
        Ok(subtypes
            .binary_search_by(|name| name.as_str().cmp(required))
            .is_ok())
    }

    /// Demon, Monster and Undead minions are Evil, so they can never have a Ward.
    pub(super) fn facts_are_evil(facts: &crate::facts::MinionFacts) -> bool {
        facts.is_evil()
    }

    pub(super) fn minion_is_evil(&self, unit: &UnitPosition) -> bool {
        matches!(
            &self.rules.cards[usize::from(unit.card.card_id.0)].facts,
            CardFacts::Minion(facts) if Self::facts_are_evil(facts)
        )
    }

    /// Whether a minion with these printed facts enters the realm with a Ward.
    pub(super) fn facts_start_warded(facts: &crate::facts::MinionFacts) -> bool {
        facts.damage_prevention == Some(crate::facts::DamagePrevention::Ward)
            && !Self::facts_are_evil(facts)
    }

    pub(super) fn unit_damage_status(
        &self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> Result<UnitDamageStatus, GameError> {
        let avatar_cell;
        let (minion, printed, region, cells) = match kind {
            UnitKind::Minion => {
                let (index, unit) = self
                    .position
                    .units
                    .iter()
                    .enumerate()
                    .find(|(_, unit)| unit.card.instance_id == *instance_id)
                    .ok_or(GameError::IllegalAction)?;
                let CardFacts::Minion(facts) =
                    &self.rules.cards[usize::from(unit.card.card_id.0)].facts
                else {
                    return Err(GameError::IllegalAction);
                };
                if unit.controller != seat {
                    return Err(GameError::IllegalAction);
                }
                (
                    Some(index),
                    if self.minion_abilities_lost(unit) {
                        None
                    } else {
                        facts.damage_prevention
                    },
                    unit.region,
                    Self::unit_occupied_cells(unit),
                )
            }
            UnitKind::Avatar => {
                let avatar = &self.position.players[seat_index(seat)].avatar;
                if avatar.card.instance_id != *instance_id {
                    return Err(GameError::IllegalAction);
                }
                let CardFacts::Avatar(facts) =
                    &self.rules.cards[usize::from(avatar.card.card_id.0)].facts
                else {
                    return Err(GameError::IllegalAction);
                };
                avatar_cell = avatar.location;
                (
                    None,
                    facts.damage_prevention,
                    Region::Surface,
                    std::slice::from_ref(&avatar_cell),
                )
            }
        };
        let mut prevention = DamagePreventionSnapshot::default();
        if let Some(printed) = printed {
            prevention.add(printed)?;
        }
        if let Some(unit) = minion.map(|index| &self.position.units[index])
            && let CardFacts::Minion(facts) =
                &self.rules.cards[usize::from(unit.card.card_id.0)].facts
            && let Some(program) = facts.static_program.as_ref()
            && !self.minion_abilities_lost(unit)
        {
            prevention.replaced = program.damage_replacement();
            let applies =
                program.condition.is_none() || self.minion_is_attacking(&unit.card.instance_id);
            if applies && let Some((from, limit)) = program.damage_prevention() {
                prevention.site_subtype = from.map(|from| from.site.subtype);
                prevention.everything = from.is_none()
                    && (limit.is_none()
                        || unit.last_damaged_turn != Some(self.position.turn_number));
            }
        }
        // Not an ability of the minion, so losing its abilities changes nothing.
        prevention.everything |= minion.is_some_and(|index| {
            self.position.units[index]
                .temporary_modifiers
                .has(TemporaryModifierKind::TakesNoDamage)
        });
        if self.rules.has_nearby_damage_prevention {
            for source in &self.position.units {
                let CardFacts::Minion(facts) =
                    &self.rules.cards[usize::from(source.card.card_id.0)].facts
                else {
                    return Err(GameError::IllegalAction);
                };
                let Some(grant) = &facts.nearby_damage_prevention else {
                    continue;
                };
                if source.region == region
                    && (!grant.allied_only || source.controller == seat)
                    && Self::footprints_nearby(Self::unit_occupied_cells(source), cells)
                    && !self.minion_abilities_lost(source)
                {
                    if let Some(required) = &grant.recipient_subtype {
                        let Some(index) = minion else {
                            continue;
                        };
                        if !self.minion_has_subtype(&self.position.units[index], required)? {
                            continue;
                        }
                    }
                    prevention.add(grant.prevention)?;
                }
            }
        }
        let recovers =
            minion.is_some_and(|index| self.recovers_from_damage(&self.position.units[index]));
        Ok(UnitDamageStatus {
            prevention,
            minion,
            recovers,
        })
    }

    pub(super) fn make_deathrite_batch(
        &self,
        sources: Vec<PendingDeathriteSource>,
    ) -> Option<PendingDeathriteBatch> {
        TriggerBatch::new(sources, self.position.active_seat)
    }

    pub(super) fn collect_minion_deaths(
        &mut self,
        instance_ids: &[IdentityHash],
    ) -> Result<(Vec<PendingDeathriteSource>, Vec<RealmReference>), GameError> {
        self.reject_late_turn_triggers()?;
        let mut seen = BTreeSet::new();
        let mut sources = Vec::new();
        let mut marked = Vec::new();
        for instance_id in instance_ids {
            if !seen.insert(instance_id.clone()) {
                continue;
            }
            let unit = self
                .position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == *instance_id)
                .ok_or(GameError::IllegalAction)?;
            if unit.death_marked {
                continue;
            }
            let has_deathrite = self
                .compiled_ability(unit.card.card_id, AbilityEntry::Deathrite)
                .is_some();
            if has_deathrite && !self.minion_abilities_lost(unit) {
                let (_, damage_source) = self.minion_damage_stats(unit)?;
                sources.push(PendingDeathriteSource {
                    controller: unit.controller,
                    current_power: damage_source.current_power,
                    instance_id: unit.card.instance_id.clone(),
                    lethal: damage_source.lethal,
                    unit: unit.clone(),
                });
            }
            marked.push(RealmReference::from_card(&unit.card));
        }
        for reference in &marked {
            let unit = self
                .position
                .units
                .iter_mut()
                .find(|unit| reference.matches(&unit.card))
                .ok_or(GameError::IllegalAction)?;
            unit.death_marked = true;
        }
        Ok((sources, marked))
    }

    /// Finish the entire simultaneous event before testing current defense. Recipient
    /// transactions retain only positive Lethal evidence, never a frozen power verdict.
    /// Closes a group of damage once every change that came with it is made: names its dead, and
    /// lets the survivors that heal do so.
    ///
    /// Stealth, Ward and control that end because of the event end first: a minion that woke up
    /// can strip Stealth, and whoever goes home for that takes its power bonus along.
    pub(super) fn finish_damage_group(
        &mut self,
        lethal_recipients: Vec<IdentityHash>,
        avatars: Vec<Seat>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<DamageCasualties, GameError> {
        self.settle_marks_and_controls(outcomes)?;
        self.break_barricades(outcomes)?;
        let mut minions = self.static_power_death_ids()?;
        for instance_id in lethal_recipients {
            if !minions.contains(&instance_id) && !self.minion_endures(&instance_id) {
                minions.push(instance_id);
            }
        }
        self.spare_bearers(&mut minions, outcomes)?;
        self.recover_from_damage(&minions, outcomes)?;
        Ok(DamageCasualties { minions, avatars })
    }

    /// Applies lost Stealth and Ward, and the control that ends with Stealth, until nothing more
    /// changes. Begins no deaths.
    fn settle_marks_and_controls(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        loop {
            // A minion that goes home can strip others, and every one of them is home before
            // anything else resolves.
            let marks = self.settle_lost_ability_marks_without_settlement(outcomes)?;
            let stealth = self.settle_nearby_enemy_stealth_without_settlement(outcomes)?;
            if !marks && !stealth {
                return Ok(());
            }
        }
    }

    /// Whether the minion now has an ability for surviving damage. One that is only awake again
    /// because of the damage, its own or a neighbour's, did not have it when it was hurt.
    fn recovers_from_damage(&self, unit: &UnitPosition) -> bool {
        matches!(
            &self.rules.cards[usize::from(unit.card.card_id.0)].facts,
            CardFacts::Minion(facts) if facts.after_surviving_damage_program.is_some()
                || facts.untaps_at_first_damage_each_turn
        ) && !self.minion_abilities_lost(unit)
    }

    /// Heals each hurt minion of all its damage, or untaps it, when it survived the group and
    /// has an ability for that.
    fn recover_from_damage(
        &mut self,
        dead: &[IdentityHash],
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        for instance_id in std::mem::take(&mut self.position.damage_to_recover) {
            let Some(unit) = self
                .position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == instance_id)
            else {
                continue;
            };
            if unit.death_marked || dead.contains(&instance_id) || !self.recovers_from_damage(unit)
            {
                continue;
            }
            let (seat, damage) = (unit.controller, unit.damage);
            if matches!(
                &self.rules.cards[usize::from(unit.card.card_id.0)].facts,
                CardFacts::Minion(facts) if facts.untaps_at_first_damage_each_turn
            ) {
                self.apply_untap_minion(&instance_id, seat, &instance_id, outcomes)?;
                continue;
            }
            self.apply_heal_target_minion(&instance_id, seat, damage, &instance_id, outcomes)?;
        }
        Ok(())
    }

    pub(super) fn static_power_death_ids(&self) -> Result<Vec<IdentityHash>, GameError> {
        self.require_settled_control()?;
        Ok(self
            .position
            .units
            .iter()
            .map(|unit| {
                self.minion_current_stats(unit).map(|(_, defense, _)| {
                    (!unit.death_marked
                        && unit.damage > 0
                        && unit.damage >= defense
                        && !self.prints_enduring(unit))
                    .then(|| unit.card.instance_id.clone())
                })
            })
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect::<Vec<_>>())
    }

    pub(super) fn settle_static_power_deaths(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.settle_continuous_control(outcomes)?;
        if self.position.pending_deathrites.is_some() {
            return Ok(());
        }
        if self.position.terminal.is_some() {
            return Ok(());
        }
        let deaths = self.static_power_death_ids()?;
        if deaths.is_empty() {
            return Ok(());
        }
        self.begin_minion_deaths(
            &deaths,
            &[],
            self.position.phase,
            self.position.decision_seat,
            outcomes,
        )
    }

    /// Disabled minions permanently lose Stealth and Ward marks. Silence leaves existing
    /// marks in place (October 2026 rulebook, p. 35).
    pub(super) fn settle_lost_ability_marks(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.settle_lost_ability_marks_without_settlement(outcomes)? {
            self.settle_static_power_deaths(outcomes)?;
        }
        Ok(())
    }

    pub(super) fn settle_lost_ability_marks_without_settlement(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let mut affected: Vec<_> = self
            .position
            .units
            .iter()
            .filter(|unit| (unit.stealthed || unit.warded) && self.minion_is_disabled(unit))
            .map(|unit| (unit.card.instance_id.clone(), unit.controller))
            .collect();
        affected.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        for (instance_id, seat) in affected {
            let unit = self
                .position
                .units
                .iter_mut()
                .find(|unit| unit.card.instance_id == instance_id)
                .expect("snapshotted realm unit");
            for (mark, event) in [
                (&mut unit.stealthed, "stealth-lost"),
                (&mut unit.warded, "ward-lost"),
            ] {
                if std::mem::take(mark) {
                    outcomes.push(event, || json!({ "instanceId": instance_id, "seat": seat }));
                }
            }
        }
        self.revert_matching_temporary_controls_without_settlement(outcomes, |effect, stealthed| {
            effect.expiry == TemporaryControlExpiry::UntilStealthLost && !stealthed
        })
    }

    /// Destroys minions together: a Ward breaks instead, and the rest are returned for the
    /// caller to put into one death event, with any minion whose power the broken Ward held up.
    /// A minion already dying is not destroyed again.
    pub(super) fn destroy_minions(
        &mut self,
        mut instance_ids: Vec<IdentityHash>,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<Vec<IdentityHash>, GameError> {
        instance_ids.retain(|id| !self.minion_endures(id));
        instance_ids.sort_unstable();
        let mut destroyed = Vec::new();
        for instance_id in instance_ids {
            let unit = self
                .position
                .units
                .iter_mut()
                .find(|unit| unit.card.instance_id == instance_id)
                .ok_or(GameError::IllegalAction)?;
            if unit.death_marked {
                continue;
            }
            let seat = unit.controller;
            if std::mem::take(&mut unit.warded) {
                outcomes.push(
                    "ward-broken",
                    || json!({ "instanceId": instance_id, "seat": seat }),
                );
                continue;
            }
            outcomes.push("minion-killed", || {
                json!({
                    "cardId": self.rules.cards[usize::from(unit.card.card_id.0)].id,
                    "instanceId": instance_id,
                    "owner": unit.card.owner,
                    "seat": seat,
                    "sourceInstanceId": source_instance_id,
                })
            });
            destroyed.push(instance_id);
        }
        Ok(self
            .finish_damage_group(destroyed, Vec::new(), outcomes)?
            .minions)
    }

    /// Settles every unit whose own region stopped holding it, killing or banishing it.
    ///
    /// Banished units leave before the deaths resolve, but their outcomes follow the death
    /// outcomes so a lethal settlement still reports the deaths first.
    pub(super) fn settle_region_occupancy(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.position.terminal.is_some() || self.position.pending_deathrites.is_some() {
            return Ok(());
        }
        self.settle_unchangeable_minions();
        self.carry_swallowed()?;
        self.settle_riders();
        self.settle_gazes();
        // A lost mark can end a control and with it a power bonus. Whatever that kills dies
        // together with what its region no longer holds.
        let control_ended = self.settle_lost_ability_marks_without_settlement(outcomes)?;
        if control_ended {
            self.settle_continuous_control(outcomes)?;
        }
        self.settle_carried_flood_layers();
        let raw = self.region_settlement_removals();
        let (raw_deaths, raw_banishments) = &raw;
        if !raw_deaths.is_empty()
            && (!raw_banishments.is_empty()
                || self.position.units.iter().any(|unit| unit.death_marked))
        {
            return Err(GameError::UnsupportedMechanic(
                "mixed regional settlement during marked minion work".to_owned(),
            ));
        }
        let (mut deaths, banishments) = self.collect_region_settlement_removals(outcomes, raw);
        if deaths.is_empty() && banishments.is_empty() {
            return if control_ended {
                self.settle_static_power_deaths(outcomes)
            } else {
                Ok(())
            };
        }
        let mut banished = Vec::new();
        self.banish_units(&banishments, &mut OutcomeLog::Record(&mut banished))?;
        if control_ended || !deaths.is_empty() {
            // The same change may have cost a hurt minion the power that kept it alive. Both
            // die together, so the player orders their Deathrites (e598f1a7, 56de42f7).
            self.settle_continuous_control(outcomes)?;
            for instance_id in self.static_power_death_ids()? {
                if !deaths.contains(&instance_id) {
                    deaths.push(instance_id);
                }
            }
        }
        let deaths_start = outcomes.len();
        if !deaths.is_empty() {
            self.begin_minion_deaths(
                &deaths,
                &[],
                self.position.phase,
                self.position.decision_seat,
                outcomes,
            )?;
        }
        outcomes.splice_before_game_end(deaths_start, banished);
        Ok(())
    }

    /// Splits every unit its region no longer holds into deaths and void banishments.
    pub(super) fn region_settlement_removals(&self) -> (Vec<IdentityHash>, Vec<IdentityHash>) {
        let mut deaths = Vec::new();
        let mut banishments = Vec::new();
        for unit in &self.position.units {
            match self.region_disposition(unit) {
                RegionDisposition::Survives => {}
                RegionDisposition::Dies => deaths.push(unit.card.instance_id.clone()),
                RegionDisposition::Banished => banishments.push(unit.card.instance_id.clone()),
            }
        }
        (deaths, banishments)
    }

    pub(super) fn collect_region_settlement_removals(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
        raw: (Vec<IdentityHash>, Vec<IdentityHash>),
    ) -> (Vec<IdentityHash>, Vec<IdentityHash>) {
        let (mut deaths, banishments) = raw;
        if deaths.is_empty() {
            return (deaths, banishments);
        }
        let mut warded = deaths
            .iter()
            .filter_map(|instance_id| {
                self.position
                    .units
                    .iter()
                    .enumerate()
                    .find(|(_, unit)| unit.card.instance_id == *instance_id)
                    .filter(|(_, unit)| !unit.death_marked && unit.warded)
                    .map(|(index, unit)| (instance_id.clone(), unit.controller, index))
            })
            .collect::<Vec<_>>();
        warded.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        for (instance_id, controller, index) in warded {
            let Some(unit) = self.position.units.get_mut(index) else {
                continue;
            };
            if unit.card.instance_id != instance_id || !unit.warded || unit.death_marked {
                continue;
            }
            unit.warded = false;
            outcomes.push(
                "ward-broken",
                || json!({ "instanceId": instance_id, "seat": controller }),
            );
            if let Some(unit) = self.position.units.get(index)
                && self.region_disposition(unit) == RegionDisposition::Dies
                && !deaths.contains(&instance_id)
            {
                deaths.push(instance_id);
            }
        }
        (deaths, banishments)
    }

    /// Whether a unit's own region still sustains it, kills it, or banishes it from the void.
    ///
    /// A void occupant is never killed: losing the void or the ability to walk it banishes the
    /// unit outright, exactly as a lost lower location kills a burrowed or submerged one.
    pub(super) fn region_disposition(&self, unit: &UnitPosition) -> RegionDisposition {
        if unit.rings_realm {
            return RegionDisposition::Survives;
        }
        let banishes = unit.region == Region::Void;
        let stranded = Self::unit_occupied_cells(unit)
            .iter()
            .any(|cell| !self.location_exists_in_region(*cell, unit.region));
        if stranded {
            return if banishes {
                RegionDisposition::Banished
            } else {
                RegionDisposition::Dies
            };
        }
        if unit.region == Region::Surface {
            return RegionDisposition::Survives;
        }
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return RegionDisposition::Dies;
        };
        if !banishes
            && self
                .static_special(crate::ability::StaticSpecial::KillBelowNear)
                .iter()
                .any(|source| {
                    Self::footprints_nearby(source.cells, Self::unit_occupied_cells(unit))
                })
        {
            return RegionDisposition::Dies;
        }
        let sustained = match unit.region {
            Region::Surface => true,
            Region::Underground => self.minion_has_region_keyword(
                unit,
                facts.burrowing,
                crate::ability::StaticKeyword::Burrowing,
            ),
            Region::Underwater => self.minion_has_region_keyword(
                unit,
                facts.submerge,
                crate::ability::StaticKeyword::Submerge,
            ),
            Region::Void => self.minion_can_voidwalk(unit),
        };
        if sustained {
            RegionDisposition::Survives
        } else if banishes {
            RegionDisposition::Banished
        } else {
            RegionDisposition::Dies
        }
    }

    /// Removes units from the game without a death, dropping whatever they carried where they were.
    pub(super) fn banish_units(
        &mut self,
        instance_ids: &[IdentityHash],
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if !instance_ids.is_empty() {
            self.reject_late_turn_triggers()?;
        }
        for instance_id in instance_ids {
            let Some(index) = self.position.units.iter().position(|unit| {
                unit.card.instance_id == *instance_id && !self.prints_enduring(unit)
            }) else {
                continue;
            };
            if self.position.units[index].death_marked {
                return Err(GameError::UnsupportedMechanic(
                    "banishment would move a death-marked minion".to_owned(),
                ));
            }
            let unit = self.position.units.remove(index);
            let card_id = self.rules.cards[usize::from(unit.card.card_id.0)]
                .id
                .clone();
            self.release_carried_artifacts(
                UnitKind::Minion,
                unit.controller,
                instance_id,
                Location {
                    cell: unit.location,
                    region: unit.region,
                },
                outcomes,
            );
            outcomes.push("minion-banished", || {
                json!({
                    "cardId": card_id,
                    "instanceId": unit.card.instance_id,
                    "owner": unit.card.owner,
                })
            });
        }
        self.revert_source_bound_controls(outcomes)
    }
}
