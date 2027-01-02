//! Activated abilities of units, artifacts and sites.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;
use effect::EffectSource;

/// What decides whether a unit or site can use its printed ability.
struct ActivationSource<'a> {
    card: &'a CardInstance,
    controller: Seat,
    region: Region,
    cells: &'a [Cell],
    abilities_lost: bool,
    cannot_tap: bool,
    stealthed: bool,
    last_activated_turn: Option<u64>,
    /// How much less mana it costs now.
    discount: u8,
    /// Whether the card is in its owner's cemetery.
    dead: bool,
}

impl Game {
    /// The ability printed on `source` when its controller may use it right now, whatever it costs.
    fn usable_activated_ability(
        &self,
        source: &ActivationSource<'_>,
    ) -> Option<&crate::facts::ActivatedAbility> {
        let ability = match &self.rules.cards[usize::from(source.card.card_id.0)].facts {
            CardFacts::Minion(facts) => facts.activated_program.as_ref(),
            CardFacts::Avatar(facts) => facts.activated_program.as_ref(),
            CardFacts::Site(facts) => facts.activated_program.as_ref(),
            _ => None,
        }?;
        let seat = source.controller;
        (self.position.phase == Phase::Main
            && self.position.active_seat == seat
            && self.position.decision_seat == seat
            && !source.abilities_lost
            && ability.banishes_self == source.dead
            && !(ability.taps && source.cannot_tap)
            && ability
                .requires_affinity
                .canonical()
                .iter()
                .zip(self.elemental_affinities(seat))
                .all(|(required, has)| has >= *required)
            && u16::from(ability.mana.saturating_sub(source.discount))
                <= self.position.players[seat_index(seat)].mana
            && !(ability.breaks_stealth && !source.stealthed)
            && !(ability.once_per_game && source.last_activated_turn.is_some())
            && !(ability.once_per_turn
                && source.last_activated_turn == Some(self.position.turn_number)))
        .then_some(ability)
    }

    /// The minions in `seat`'s own cemetery that count as `element`, by threshold or by frame.
    fn dead_minions_of(
        &self,
        seat: Seat,
        element: Element,
    ) -> impl Iterator<Item = (&CardInstance, Thresholds)> {
        self.position.players[seat_index(seat)]
            .cemetery
            .iter()
            .filter_map(move |card| {
                let CardFacts::Minion(facts) = &self.rules.cards[usize::from(card.card_id.0)].facts
                else {
                    return None;
                };
                let framed = facts.elements.is_some_and(|set| set.contains(element));
                (framed || facts.thresholds.get(element) > 0).then_some((card, facts.thresholds))
            })
    }

    /// Every dead minion, whoever's cemetery it is in.
    fn dead_minions(&self) -> impl Iterator<Item = &CardInstance> {
        self.position
            .players
            .iter()
            .flat_map(|player| &player.cemetery)
            .filter(|card| {
                matches!(
                    self.rules.cards[usize::from(card.card_id.0)].facts,
                    CardFacts::Minion(_)
                )
            })
    }

    /// Banishes one dead minion as a cost.
    fn banish_one_dead_minion(
        &mut self,
        instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let card = self
            .dead_minions()
            .find(|card| card.instance_id == *instance_id)
            .cloned()
            .ok_or(GameError::IllegalAction)?;
        for player in &mut self.position.players {
            player
                .cemetery
                .retain(|other| other.instance_id != *instance_id);
        }
        let card_id = &self.rules.cards[usize::from(card.card_id.0)].id;
        outcomes.push("minion-banished", || {
            json!({
                "cardId": card_id,
                "from": "cemetery",
                "instanceId": card.instance_id,
                "owner": card.owner,
            })
        });
        Ok(())
    }

    /// Banishes every dead minion of `element` as a cost, returning their total thresholds.
    fn banish_dead_minions(
        &mut self,
        seat: Seat,
        element: Element,
        outcomes: &mut OutcomeLog<'_>,
    ) -> [u64; 4] {
        let mut total = [0_u64; 4];
        let mut banished = Vec::new();
        for (card, thresholds) in self.dead_minions_of(seat, element) {
            for (sum, threshold) in total.iter_mut().zip(thresholds.canonical()) {
                *sum += threshold;
            }
            banished.push(card.clone());
        }
        self.position.players[seat_index(seat)]
            .cemetery
            .retain(|card| {
                !banished
                    .iter()
                    .any(|gone| gone.instance_id == card.instance_id)
            });
        for card in banished {
            let card_id = &self.rules.cards[usize::from(card.card_id.0)].id;
            outcomes.push("minion-banished", || {
                json!({
                    "cardId": card_id,
                    "from": "cemetery",
                    "instanceId": card.instance_id,
                    "owner": card.owner,
                })
            });
        }
        total
    }

    fn minion_activation_source<'a>(&'a self, unit: &'a UnitPosition) -> ActivationSource<'a> {
        ActivationSource {
            card: &unit.card,
            controller: unit.controller,
            region: unit.region,
            cells: Self::unit_occupied_cells(unit),
            abilities_lost: unit.death_marked || self.minion_abilities_lost(unit),
            cannot_tap: unit.tapped
                || (unit.summoning_sickness && !self.minion_has_active_charge(unit)),
            stealthed: unit.stealthed,
            last_activated_turn: unit.last_activated_turn,
            discount: 0,
            dead: false,
        }
    }

    fn avatar_activation_source(&self, seat: Seat) -> ActivationSource<'_> {
        let avatar = &self.position.players[seat_index(seat)].avatar;
        ActivationSource {
            card: &avatar.card,
            controller: seat,
            region: Region::Surface,
            cells: std::slice::from_ref(&avatar.location),
            abilities_lost: false,
            cannot_tap: avatar.tapped,
            stealthed: false,
            last_activated_turn: avatar.last_activated_turn,
            discount: 0,
            dead: false,
        }
    }

    fn site_activation_source<'a>(
        &self,
        seat: Seat,
        cell: &'a Cell,
        site: &'a SitePosition,
    ) -> ActivationSource<'a> {
        let used = self
            .position
            .site_activations
            .iter()
            .chain(&self.position.sprung_traps)
            .any(|used| used.matches(&site.card));
        let reused = self.reused_trap(seat, &site.card.instance_id);
        ActivationSource {
            card: &site.card,
            controller: seat,
            region: Region::Surface,
            cells: std::slice::from_ref(cell),
            abilities_lost: self.site_abilities_lost(*cell),
            cannot_tap: true,
            stealthed: false,
            last_activated_turn: (used && reused.is_none()).then_some(self.position.turn_number),
            discount: reused.map_or(0, |(_, discount)| discount),
            dead: false,
        }
    }

    /// Every way `seat` can activate the printed ability of this site right now.
    pub(super) fn site_program_descriptors(
        &self,
        seat: Seat,
        cell: &Cell,
        site: &SitePosition,
    ) -> Vec<ActionDescriptor> {
        self.activated_program_descriptors(&self.site_activation_source(seat, cell, site))
    }

    /// The cards in `seat`'s own cemetery that may have an ability there.
    fn dead_activation_sources(&self, seat: Seat) -> impl Iterator<Item = ActivationSource<'_>> {
        self.position.players[seat_index(seat)]
            .cemetery
            .iter()
            .map(move |card| ActivationSource {
                card,
                controller: seat,
                region: Region::Surface,
                cells: &[],
                abilities_lost: false,
                cannot_tap: true,
                stealthed: false,
                last_activated_turn: None,
                discount: 0,
                dead: true,
            })
    }

    /// Every way the controller can activate this source's printed ability right now.
    fn activated_program_descriptors(
        &self,
        source: &ActivationSource<'_>,
    ) -> Vec<ActionDescriptor> {
        let Some(ability) = self.usable_activated_ability(source) else {
            return Vec::new();
        };
        if matches!(
            ability.program.effects[..],
            [crate::ability::Effect::PullApart { .. }]
        ) && self.rift_choices(None).is_empty()
        {
            return Vec::new();
        }
        let payments: Vec<_> = if ability.banishes_one_dead {
            self.dead_minions()
                .map(|card| Some(card.instance_id.clone()))
                .collect()
        } else {
            vec![None]
        };
        self.selection_choices(
            source.controller,
            Some(&source.card.instance_id),
            (source.region, source.cells),
            ability.program.selection,
        )
        .into_iter()
        .flat_map(|choice| {
            payments
                .iter()
                .map(move |banished| ActionDescriptor::ActivateProgram {
                    source_instance_id: source.card.instance_id.clone(),
                    target: choice.target.clone(),
                    target_location: choice.target_location,
                    banished_instance_id: banished.clone(),
                    user_instance_id: None,
                })
        })
        .collect()
    }

    pub(super) fn append_activated_program_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
        seat: Seat,
    ) -> Result<(), GameError> {
        let minions = self
            .position
            .units
            .iter()
            .filter(|unit| unit.controller == seat)
            .map(|unit| self.minion_activation_source(unit));
        let sites = Cell::ALL.iter().filter_map(|cell| {
            let site = self.position.sites[cell.index()].as_ref()?;
            (site.controller == seat).then(|| self.site_activation_source(seat, cell, site))
        });
        for source in std::iter::once(self.avatar_activation_source(seat))
            .chain(minions)
            .chain(sites)
            .chain(self.dead_activation_sources(seat))
        {
            for descriptor in self.activated_program_descriptors(&source) {
                let label = descriptor
                    .state_independent_label()
                    .ok_or_else(|| invalid("activate-program action requires a label"))?;
                self.push_action(actions, descriptor, label);
            }
        }
        Ok(())
    }

    /// A unit that activated an ability has interacted, which ends its Stealth. Returns whether
    /// that changed who controls a minion, so the caller settles the realm.
    pub(super) fn end_activation_stealth(
        &mut self,
        frame: &EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        match &frame.source.realm {
            Some(source) => self.end_source_stealth(source, outcomes),
            None => Ok(false),
        }
    }

    pub(super) fn end_source_stealth(
        &mut self,
        source: &RealmReference,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let Some((kind, controller)) = self.referenced_unit(source) else {
            return Ok(false);
        };
        let instance_id = source.instance_id();
        if !self.mark_unit_interaction(kind, controller, instance_id)? {
            return Ok(false);
        }
        outcomes.push(
            "stealth-lost",
            || json!({ "instanceId": instance_id, "seat": controller }),
        );
        let moved_control = self.revert_matching_temporary_controls_without_settlement(
            outcomes,
            |effect, stealthed| {
                effect.expiry == TemporaryControlExpiry::UntilStealthLost && !stealthed
            },
        )?;
        // A minion that goes home can strip others, and every one of them is home before
        // anything else resolves.
        let mut settled = !moved_control;
        while !settled {
            let marks = self.settle_lost_ability_marks_without_settlement(outcomes)?;
            let stealth = self.settle_nearby_enemy_stealth_without_settlement(outcomes)?;
            settled = !marks && !stealth;
        }
        Ok(moved_control)
    }

    /// Pays every cost at once, then runs the program like any other source's.
    pub(super) fn apply_activated_program_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::ActivateProgram {
            source_instance_id,
            target,
            target_location,
            banished_instance_id,
            user_instance_id: None,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let seat = action.seat;
        let index = self.position.units.iter().position(|unit| {
            unit.controller == seat && unit.card.instance_id == *source_instance_id
        });
        let site = Cell::ALL.iter().find_map(|cell| {
            let site = self.position.sites[cell.index()].as_ref()?;
            (site.card.instance_id == *source_instance_id
                && (site.controller == seat
                    || self.reused_trap(seat, source_instance_id).is_some()))
            .then_some((cell, site))
        });
        let dead = self
            .dead_activation_sources(seat)
            .find(|source| source.card.instance_id == *source_instance_id);
        let from_cemetery = dead.is_some();
        let source = match (index, site) {
            (Some(index), _) => self.minion_activation_source(&self.position.units[index]),
            (None, Some((cell, site))) => self.site_activation_source(seat, cell, site),
            (None, None) => dead.unwrap_or_else(|| self.avatar_activation_source(seat)),
        };
        if source.card.instance_id != *source_instance_id
            || !self
                .activated_program_descriptors(&source)
                .contains(&action.descriptor)
        {
            return Err(GameError::IllegalAction);
        }
        let card_id = source.card.card_id;
        let ability = self
            .usable_activated_ability(&source)
            .ok_or(GameError::IllegalAction)?;
        let (taps, mana, banishes) = (
            ability.taps,
            ability.mana.saturating_sub(source.discount),
            ability.banishes_dead,
        );
        let breaks_stealth = ability.breaks_stealth;
        let springs = ability.once_per_game;
        let sacrificed = site
            .filter(|_| ability.sacrifices_self)
            .map(|(cell, site)| (*cell, site.card.owner));
        let site_source = site.map(|(cell, site)| Self::site_effect_source(site, *cell, seat));
        let turn = Some(self.position.turn_number);
        let again = self.position.trap_reuse.take().is_some();
        let player = &mut self.position.players[seat_index(seat)];
        player.mana -= u16::from(mana);
        let source = if from_cemetery {
            EffectSource {
                instance_id: source_instance_id.clone(),
                owner: seat,
                controller: seat,
                realm: None,
                actor: None,
                region: Region::Surface,
                cells: Vec::new(),
                damage: UnitDamageSource {
                    card: card_id,
                    origin: DamageOrigin::Other,
                    current_power: 0,
                    lethal: false,
                },
            }
        } else if let Some(source) = site_source {
            if again {
                outcomes.push(
                    "trap-used-again",
                    || json!({"instanceId": source_instance_id, "seat": seat}),
                );
            } else if springs {
                self.position.sprung_traps.extend(source.realm.clone());
                outcomes.push(
                    "trap-sprung",
                    || json!({"instanceId": source_instance_id, "seat": seat}),
                );
            } else {
                self.position.site_activations.extend(source.realm.clone());
            }
            source
        } else if let Some(index) = index {
            let unit = &mut self.position.units[index];
            unit.tapped |= taps;
            unit.last_activated_turn = turn;
            self.unit_effect_source(&UnitTarget::Minion {
                instance_id: source_instance_id.clone(),
                seat,
            })?
        } else {
            player.avatar.tapped |= taps;
            player.avatar.last_activated_turn = turn;
            self.unit_effect_source(&UnitTarget::Avatar {
                instance_id: source_instance_id.clone(),
                seat,
            })?
        };
        outcomes.push("ability-activated", || {
            json!({
                "manaPaid": mana,
                "seat": seat,
                "sourceInstanceId": source_instance_id,
                "tapped": taps,
                "targetInstanceId": target.as_ref().map(UnitTarget::instance_id),
                "targetLocation": target_location,
            })
        });
        if let Some((cell, owner)) = sacrificed {
            outcomes.push("site-sacrificed", || {
                json!({
                    "cell": cell,
                    "instanceId": source_instance_id,
                    "owner": owner,
                    "sourceInstanceId": source_instance_id,
                })
            });
        }
        if from_cemetery {
            self.banish_one_dead_minion(source_instance_id, outcomes)?;
        }
        if let Some(banished) = banished_instance_id {
            self.banish_one_dead_minion(banished, outcomes)?;
        }
        let banished = banishes.map(|element| self.banish_dead_minions(seat, element, outcomes));
        let mut frame = self.effect_frame(
            card_id,
            AbilityEntry::Activated,
            source,
            target.as_ref(),
            *target_location,
            None,
        )?;
        frame.banished_thresholds = banished;
        if breaks_stealth {
            self.end_activation_stealth(&frame, outcomes)?;
        }
        frame.settle_before_start();
        self.run_effect_frame(frame, outcomes)?;
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn apply_mana_activation(
        &mut self,
        seat: Seat,
        amount: u64,
        unit_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let printed = self
            .mana_activation_amount(seat, unit_instance_id)
            .ok_or(GameError::IllegalAction)?;
        if amount != u64::from(printed) {
            return Err(GameError::IllegalAction);
        }
        self.position
            .units
            .iter_mut()
            .find(|unit| unit.card.instance_id == *unit_instance_id)
            .ok_or(GameError::IllegalAction)?
            .tapped = true;
        self.position.players[seat_index(seat)].gain_mana(u16::from(printed))?;
        self.position.state_version += 1;
        outcomes.push("mana-activated", || {
            json!({
                "amount": amount,
                "seat": seat,
                "unitInstanceId": unit_instance_id,
            })
        });
        self.record_unit_interaction(UnitKind::Minion, seat, unit_instance_id, outcomes)
    }

    /// Taps one minion to damage every unit at an adjacent location, carrying the source's own
    /// power and Lethal without opening a strike exchange or a return strike.
    pub(super) fn apply_area_damage_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::ActivateAreaDamage {
            source_instance_id,
            target_location,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let seat = action.seat;
        let mut offered = Vec::new();
        self.append_area_damage_actions(&mut offered, seat);
        if !offered
            .iter()
            .any(|issued| issued.descriptor == action.descriptor)
        {
            return Err(GameError::IllegalAction);
        }
        let target_location = *target_location;
        self.position
            .units
            .iter_mut()
            .find(|unit| unit.controller == seat && unit.card.instance_id == *source_instance_id)
            .ok_or(GameError::IllegalAction)?
            .tapped = true;
        let source = self.unit_effect_source(&UnitTarget::Minion {
            instance_id: source_instance_id.clone(),
            seat,
        })?;
        let card_id = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *source_instance_id)
            .ok_or(GameError::IllegalAction)?
            .card
            .card_id;
        outcomes.push("area-damage-activated", || {
            json!({
                "cell": target_location.cell,
                "region": target_location.region,
                "seat": seat,
                "sourceInstanceId": source_instance_id,
            })
        });
        let frame = self.effect_frame(
            card_id,
            AbilityEntry::Activated,
            source,
            None,
            Some(target_location),
            None,
        )?;
        self.run_effect_frame(frame, outcomes)?;
        self.position.state_version += 1;
        Ok(())
    }

    /// Freeze every recipient's defenses before allocating or applying any damage. Returns only
    /// those Lethal killed and the defeated Avatars: the invoking ability owns the phase and
    /// suspended continuation, and closes the group with [`Self::finish_damage_group`].
    pub(super) fn apply_area_damage(
        &mut self,
        targets: Vec<(IdentityHash, UnitKind, Seat)>,
        amount: u16,
        source: UnitDamageSource,
        allocated: (&'static str, &IdentityHash),
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<DamageCasualties, GameError> {
        let (allocated_event, source_instance_id) = allocated;
        let targets = targets
            .into_iter()
            .map(|(instance_id, kind, target_seat)| {
                let status = self.unit_damage_status(kind, target_seat, &instance_id)?;
                Ok((instance_id, kind, target_seat, status))
            })
            .collect::<Result<Vec<_>, GameError>>()?;
        for (target_instance_id, _, _, _) in &targets {
            outcomes.push(allocated_event, || {
                json!({
                    "amount": amount,
                    "sourceInstanceId": source_instance_id,
                    "targetInstanceId": target_instance_id,
                })
            });
        }
        let mut casualties = DamageCasualties::default();
        for (target_instance_id, kind, target_seat, status) in targets {
            let result = self.apply_simple_damage_with_status(
                kind,
                target_seat,
                &target_instance_id,
                amount,
                source,
                status,
                outcomes,
            )?;
            if result.lethal_damage_dealt {
                casualties.minions.push(target_instance_id);
            }
            if result.avatar_defeated && !casualties.avatars.contains(&target_seat) {
                casualties.avatars.push(target_seat);
            }
        }
        Ok(casualties)
    }

    /// Damages every unit standing at one location and settles the deaths it caused.
    ///
    /// Every occupant is announced under `allocated`, then damaged against one snapshot, so the
    /// blanket lands simultaneously instead of letting an early death shield a later target.
    pub(super) fn damage_each_unit_at_location(
        &mut self,
        target_location: Location,
        amount: u16,
        source: UnitDamageSource,
        allocated: (&'static str, &IdentityHash),
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let targets = self.units_at_location(target_location);
        let casualties = self.apply_area_damage(targets, amount, source, allocated, outcomes)?;
        let casualties =
            self.finish_damage_group(casualties.minions, casualties.avatars, outcomes)?;
        self.position.state_version += 1;
        if !casualties.minions.is_empty() || !casualties.avatars.is_empty() {
            self.begin_minion_deaths(
                &casualties.minions,
                &casualties.avatars,
                Phase::Main,
                self.position.active_seat,
                outcomes,
            )?;
        }
        Ok(())
    }

    /// Consumes an opponent-controlled site's Ward when a valid location target resolves.
    /// Whether an opposing site's Ward will stop what `caster` targets at `location`.
    pub(super) fn location_ward_stops(&self, location: Location, caster: Seat) -> bool {
        self.position.sites[location.cell.index()]
            .as_ref()
            .is_some_and(|site| site.controller != caster && site.warded)
    }

    pub(super) fn protect_warded_location(
        &mut self,
        location: Location,
        caster: Seat,
        outcomes: &mut OutcomeLog<'_>,
    ) -> bool {
        let Some(site) = self.position.sites[location.cell.index()].as_mut() else {
            return false;
        };
        if site.controller == caster || !site.warded {
            return false;
        }
        site.warded = false;
        outcomes.push("ward-broken", || {
            json!({
                "cell": location.cell,
                "instanceId": site.card.instance_id,
                "seat": site.controller,
            })
        });
        true
    }

    /// Taps a carried Artifact's bearer and one other ally beside it so the Artifact damages one
    /// measured target. The Artifact is the source, so damage prevention keyed to unit power does
    /// not apply and no unit power or Lethal is lent to the shot.
    pub(super) fn apply_artifact_damage_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::ActivateArtifactDamage {
            artifact_instance_id,
            helper,
            target,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let seat = action.seat;
        if !self
            .artifact_damage_descriptors(seat)?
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
            .clone();
        let artifact = self
            .position
            .artifacts
            .iter()
            .find(|artifact| artifact.card.instance_id == *artifact_instance_id)
            .ok_or(GameError::IllegalAction)?;
        let card_id = artifact.card.card_id;
        let mut source = self.unit_effect_source(&bearer)?;
        source.instance_id = artifact_instance_id.clone();
        source.owner = artifact.card.owner;
        source.realm = Some(RealmReference::from_card(&artifact.card));
        source.damage = UnitDamageSource {
            card: card_id,
            origin: DamageOrigin::Other,
            current_power: 0,
            lethal: false,
        };
        outcomes.push("artifact-damage-activated", || {
            json!({
                "bearerInstanceId": bearer.instance_id(),
                "helperInstanceId": helper.instance_id(),
                "seat": seat,
                "sourceInstanceId": artifact_instance_id,
                "targetInstanceId": target.instance_id(),
            })
        });
        // Both tap costs are paid before the shot lands, so an overlapping helper is already spent
        // when the damage that kills it is dealt.
        self.tap_unit_target(&bearer)?;
        self.tap_unit_target(helper)?;
        let frame = self.effect_frame(
            card_id,
            AbilityEntry::Activated,
            source,
            Some(target),
            None,
            None,
        )?;
        self.run_effect_frame(frame, outcomes)?;
        self.position.state_version += 1;
        Ok(())
    }

    /// Taps a carried Artifact's bearer and one other ally beside it and discards one card in hand
    /// so the Artifact damages every unit at one measured location for the discarded card's mana
    /// cost. The Artifact is the source, so the blanket lends no unit power or Lethal, and the
    /// location is targeted rather than its occupants, so a Stealthed occupant is not skipped.
    pub(super) fn apply_artifact_discard_area_damage_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::ActivateArtifactDiscardAreaDamage {
            artifact_instance_id,
            discard_card_instance_id,
            discard_zone,
            helper,
            target_location,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let seat = action.seat;
        if !self
            .artifact_discard_area_damage_descriptors(seat)?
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
            .clone();
        let artifact_card = self
            .position
            .artifacts
            .iter()
            .find(|artifact| artifact.card.instance_id == *artifact_instance_id)
            .map(|artifact| artifact.card.card_id)
            .ok_or(GameError::IllegalAction)?;
        let target_location = *target_location;

        // The discard is a cost, so it is paid, and its mana cost read, before the shot lands.
        let player = &mut self.position.players[seat_index(seat)];
        let hand = match discard_zone {
            DeckZone::Atlas => &mut player.hand_atlas,
            DeckZone::Spellbook => &mut player.hand_spellbook,
        };
        let hand_index = hand
            .iter()
            .position(|card| card.instance_id == *discard_card_instance_id)
            .ok_or(GameError::IllegalAction)?;
        let discarded = hand.remove(hand_index);
        let amount = payload_damage_amount(&self.rules.cards[usize::from(discarded.card_id.0)])?;
        outcomes.push("card-discarded", || {
            json!({
                "cardId": self.rules.cards[usize::from(discarded.card_id.0)].id,
                "instanceId": discarded.instance_id,
                "owner": discarded.owner,
                "seat": seat,
                "sourceInstanceId": artifact_instance_id,
                "zone": discard_zone.as_str(),
            })
        });
        self.position.players[seat_index(seat)]
            .cemetery
            .push(discarded);
        self.tap_unit_target(&bearer)?;
        self.tap_unit_target(helper)?;
        outcomes.push("artifact-discard-area-damage-activated", || {
            json!({
                "bearerInstanceId": bearer.instance_id(),
                "discardCardInstanceId": discard_card_instance_id,
                "helperInstanceId": helper.instance_id(),
                "seat": seat,
                "sourceInstanceId": artifact_instance_id,
                "targetCell": target_location.cell,
                "targetRegion": target_location.region,
            })
        });
        if self.protect_warded_location(target_location, seat, outcomes) {
            self.position.state_version += 1;
            return Ok(());
        }
        self.damage_each_unit_at_location(
            target_location,
            amount,
            UnitDamageSource {
                card: artifact_card,
                origin: DamageOrigin::Other,
                current_power: 0,
                lethal: false,
            },
            (
                "artifact-discard-area-damage-allocated",
                artifact_instance_id,
            ),
            outcomes,
        )
    }

    /// Every other unit whose footprint overlaps a Rolling Boulder roll path, excluding the pusher.
    pub(super) fn rolling_boulder_damage_targets(
        &self,
        path: &[Location],
        destination: Location,
        pusher: Option<&UnitTarget>,
        amount: u16,
    ) -> Result<Vec<(UnitTarget, u16)>, GameError> {
        let path_cells: BTreeSet<Cell> = if path.len() > 1 {
            path.iter().map(|location| location.cell).collect()
        } else {
            BTreeSet::new()
        };
        let mut targets = Vec::new();
        for target_seat in [Seat::North, Seat::South] {
            for target in self.seat_unit_targets(target_seat) {
                if pusher.is_some_and(|pusher| pusher.instance_id() == target.instance_id()) {
                    continue;
                }
                if self.unit_target_region(&target)? != destination.region {
                    continue;
                }
                // Each unit is run over once, however many of its squares the path crosses.
                if self
                    .unit_target_occupied_cells(&target)?
                    .iter()
                    .any(|cell| path_cells.contains(cell))
                {
                    targets.push((target, amount));
                }
            }
        }
        targets
            .sort_unstable_by(|(left, _), (right, _)| left.instance_id().cmp(right.instance_id()));
        Ok(targets)
    }

    /// Taps one ready co-located unit to push a Rolling Boulder maximally in one cardinal direction,
    /// move the Artifact along the issued path, and deal its printed damage to every other unit
    /// whose footprint overlaps that path. The Artifact is the source, so no bearer power or Lethal
    /// rides along, and the pusher never damages itself.
    #[expect(
        clippy::too_many_lines,
        reason = "one roll keeps tap cost, movement, allocations, and simultaneous damage explicit"
    )]
    pub(super) fn apply_artifact_roll_damage_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::ActivateArtifactRollDamage {
            artifact_instance_id,
            direction,
            path,
            pusher,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let seat = action.seat;
        if !self
            .artifact_roll_damage_descriptors(seat)?
            .contains(&action.descriptor)
        {
            return Err(GameError::IllegalAction);
        }
        let destination = *path.last().ok_or(GameError::IllegalAction)?;
        let amount = u16::from(ARTIFACT_ROLL_DAMAGE_AMOUNT);
        let damaged_targets =
            self.rolling_boulder_damage_targets(path, destination, Some(pusher), amount)?;
        outcomes.push("artifact-roll-damage-activated", || {
            json!({
                "direction": direction,
                "fromCell": path[0].cell,
                "fromRegion": path[0].region,
                "path": path,
                "pusherInstanceId": pusher.instance_id(),
                "pusherKind": pusher.kind(),
                "pusherSeat": pusher.seat(),
                "seat": seat,
                "sourceInstanceId": artifact_instance_id,
                "toCell": destination.cell,
                "toRegion": destination.region,
            })
        });
        self.tap_unit_target(pusher)?;
        let artifact_index = self
            .position
            .artifacts
            .iter()
            .position(|artifact| artifact.card.instance_id == *artifact_instance_id)
            .ok_or(GameError::IllegalAction)?;
        let artifact_card = self.position.artifacts[artifact_index].card.card_id;
        self.position.artifacts[artifact_index].placement = ArtifactPlacement::Loose {
            location: destination.cell,
            region: destination.region,
        };
        if damaged_targets.is_empty() {
            self.position.state_version += 1;
            return Ok(());
        }
        for (target, amount) in &damaged_targets {
            outcomes.push("artifact-roll-damage-allocated", || {
                json!({
                    "amount": amount,
                    "sourceInstanceId": artifact_instance_id,
                    "targetInstanceId": target.instance_id(),
                })
            });
        }
        let source = UnitDamageSource {
            card: artifact_card,
            origin: DamageOrigin::Other,
            current_power: 0,
            lethal: false,
        };
        let snapshots: Vec<_> = damaged_targets
            .iter()
            .map(|(target, amount)| {
                let kind = unit_target_kind(target);
                let status = self.unit_damage_status(kind, target.seat(), target.instance_id())?;
                Ok((target.clone(), *amount, kind, status))
            })
            .collect::<Result<Vec<_>, GameError>>()?;
        let mut dead_minions = Vec::new();
        let mut defeated_avatars = Vec::new();
        for (target, amount, kind, status) in snapshots {
            let result = self.apply_simple_damage_with_status(
                kind,
                target.seat(),
                target.instance_id(),
                amount,
                source,
                status,
                outcomes,
            )?;
            if result.lethal_damage_dealt {
                dead_minions.push(target.instance_id().clone());
            }
            if result.avatar_defeated && !defeated_avatars.contains(&target.seat()) {
                defeated_avatars.push(target.seat());
            }
        }
        self.position.state_version += 1;
        let DamageCasualties {
            minions: dead_minions,
            avatars: defeated_avatars,
        } = self.finish_damage_group(dead_minions, defeated_avatars, outcomes)?;
        if !dead_minions.is_empty() || !defeated_avatars.is_empty() {
            self.begin_minion_deaths(
                &dead_minions,
                &defeated_avatars,
                Phase::Main,
                self.position.active_seat,
                outcomes,
            )?;
        }
        Ok(())
    }

    /// Sacrifices a carried Artifact so its bearer steals one targeted enemy minion here until
    /// that bearer leaves. The Artifact is the cost; Ward may still absorb the targeted steal.
    pub(super) fn apply_artifact_sacrifice_control_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::ActivateArtifactSacrificeControl {
            artifact_instance_id,
            target,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let seat = action.seat;
        if !self
            .artifact_sacrifice_control_descriptors(seat)?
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
            .clone();
        let artifact = self.take_targeted_artifact(artifact_instance_id)?;
        let owner = artifact.card.owner;
        let card_id = self.rules.cards[usize::from(artifact.card.card_id.0)]
            .id
            .clone();
        if artifact.card.source == CardSource::Token {
            outcomes.push("artifact-banished", || {
                json!({
                    "cardId": card_id,
                    "instanceId": artifact_instance_id,
                    "owner": owner,
                })
            });
        } else {
            self.position.players[seat_index(owner)]
                .cemetery
                .push(artifact.card);
            outcomes.push("artifact-sacrificed", || {
                json!({
                    "cardId": card_id,
                    "instanceId": artifact_instance_id,
                    "owner": owner,
                    "seat": seat,
                    "sourceInstanceId": bearer.instance_id(),
                })
            });
        }
        self.apply_minion_control_change(
            Some(target),
            seat,
            bearer.instance_id(),
            Some(TemporaryControlExpiry::UntilSourceLeaves),
            true,
            outcomes,
        )?;
        self.position.state_version += 1;
        Ok(())
    }

    /// Discards one hand card so a nearby Avatar steals the granting minion permanently.
    /// The ability names that minion without targeting, so Ward does not absorb the transfer.
    pub(super) fn apply_discard_to_gain_control_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::ActivateDiscardToGainControl {
            discard_card_instance_id,
            minion_instance_id,
            ..
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let seat = action.seat;
        if !self
            .discard_to_gain_control_descriptors(seat)?
            .contains(&action.descriptor)
        {
            return Err(GameError::IllegalAction);
        }
        let target = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *minion_instance_id)
            .map(|unit| UnitTarget::Minion {
                instance_id: unit.card.instance_id.clone(),
                seat: unit.controller,
            })
            .ok_or(GameError::IllegalAction)?;
        let avatar_id = self.position.players[seat_index(seat)]
            .avatar
            .card
            .instance_id
            .clone();
        self.pay_chosen_hand_discard(seat, discard_card_instance_id, &avatar_id, outcomes)?;
        // For its present controller this only makes borrowed control last.
        self.position
            .temporary_controls
            .retain(|effect| effect.instance_id != *minion_instance_id);
        self.apply_minion_control_change(Some(&target), seat, &avatar_id, None, false, outcomes)?;
        self.position.state_version += 1;
        Ok(())
    }

    /// Discards one Spellbook card so a minion damages a hidden random other unit sharing its footprint.
    pub(super) fn apply_discard_random_damage_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
        forced_random_outcome: Option<&IdentityHash>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::ActivateDiscardRandomDamage {
            discard_card_instance_id,
            source_instance_id,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let seat = action.seat;
        if self.position.phase != Phase::Main
            || self.position.active_seat != seat
            || self.position.decision_seat != seat
        {
            return Err(GameError::IllegalAction);
        }
        let source = self
            .position
            .units
            .iter()
            .find(|unit| unit.controller == seat && unit.card.instance_id == *source_instance_id)
            .ok_or(GameError::IllegalAction)?;
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(source.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        let amount = u16::from(
            facts
                .discard_spell_to_damage_random_other_unit_here
                .ok_or(GameError::IllegalAction)?,
        );
        if self.minion_abilities_lost(source) {
            return Err(GameError::IllegalAction);
        }
        let source_location = Location {
            cell: source.location,
            region: source.region,
        };
        let source_reference = RealmReference::from_card(&source.card);
        let player = &mut self.position.players[seat_index(seat)];
        let hand_index = player
            .hand_spellbook
            .iter()
            .position(|card| card.instance_id == *discard_card_instance_id)
            .ok_or(GameError::IllegalAction)?;
        let discarded = player.hand_spellbook.remove(hand_index);
        outcomes.push("card-discarded", || {
            json!({
                "cardId": self.rules.cards[usize::from(discarded.card_id.0)].id,
                "instanceId": discarded.instance_id,
                "owner": discarded.owner,
                "seat": seat,
                "sourceInstanceId": source_instance_id,
                "zone": "spellbook",
            })
        });
        self.position.players[seat_index(seat)]
            .cemetery
            .push(discarded);

        let (_, damage_source) =
            self.combatant_damage_stats(UnitKind::Minion, seat, source_instance_id)?;
        let selected = self.draw_random_other_unit_sharing_footprint(
            source_instance_id,
            "discard_spell_random_other_unit_here",
            random_draws,
            forced_random_outcome,
        )?;
        outcomes.push("discard-random-damage-activated", || {
            let mut payload = json!({
                "amount": amount,
                "discardCardInstanceId": discard_card_instance_id,
                "seat": seat,
                "sourceInstanceId": source_instance_id,
                "sourceLocation": source_location,
            });
            if let Some((target_instance_id, target_kind, target_seat)) = &selected {
                payload["targetInstanceId"] = json!(target_instance_id);
                payload["targetKind"] = json!(target_kind.as_str());
                payload["targetSeat"] = json!(target_seat);
            }
            payload
        });
        // Stealth ends at the damage, before any Deathrite, or once the ability has done nothing.
        if let Some(target) = selected {
            outcomes.push("discard-random-damage-allocated", || {
                json!({
                    "amount": amount,
                    "sourceInstanceId": source_instance_id,
                    "targetInstanceId": target.0,
                })
            });
            self.damage_unit_ending_stealth(
                &target,
                amount,
                damage_source,
                Some(&source_reference),
                outcomes,
            )?;
        } else if self.end_source_stealth(&source_reference, outcomes)? {
            self.settle_static_power_deaths(outcomes)?;
        }
        self.position.state_version += 1;
        Ok(())
    }

    /// Draws one hidden random unit sharing the source's whole footprint, excluding it.
    ///
    /// Discard-funded random-here uses every occupied cell so a 2x2 can hit an Avatar that shares
    /// only a non-anchor square. Sparkmage keeps the single-cell nearby-location draw below.
    pub(super) fn draw_random_other_unit_sharing_footprint(
        &mut self,
        source_instance_id: &IdentityHash,
        purpose: &str,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
        forced_random_outcome: Option<&IdentityHash>,
    ) -> Result<Option<(IdentityHash, UnitKind, Seat)>, GameError> {
        let source = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *source_instance_id)
            .cloned()
            .ok_or(GameError::IllegalAction)?;
        let candidates = self.units_sharing_footprint(&source, false);
        self.choose_forced_or_random_unit(&candidates, purpose, random_draws, forced_random_outcome)
    }

    /// Draws one hidden random unit sharing a location with an activated source, excluding it.
    pub(super) fn draw_random_other_unit_here(
        &mut self,
        location: Location,
        source_instance_id: &IdentityHash,
        purpose: &str,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
        forced_random_outcome: Option<&IdentityHash>,
    ) -> Result<Option<(IdentityHash, UnitKind, Seat)>, GameError> {
        let mut candidates = self.units_at_location(location);
        candidates.retain(|(instance_id, _, _)| instance_id != source_instance_id);
        self.choose_forced_or_random_unit(&candidates, purpose, random_draws, forced_random_outcome)
    }

    /// Picks the Lucky Charm outcome when one was committed, otherwise one hidden random unit.
    pub(super) fn choose_forced_or_random_unit(
        &mut self,
        candidates: &[(IdentityHash, UnitKind, Seat)],
        purpose: &str,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
        forced_random_outcome: Option<&IdentityHash>,
    ) -> Result<Option<(IdentityHash, UnitKind, Seat)>, GameError> {
        if candidates.is_empty() {
            return Ok(None);
        }
        let index = if let Some(forced) = forced_random_outcome {
            candidates
                .iter()
                .position(|(instance_id, ..)| instance_id == forced)
                .ok_or(GameError::IllegalAction)?
        } else {
            draw_index(
                &mut self.position.prng,
                candidates.len(),
                purpose,
                "unit_index_candidate",
                random_draws,
            )?
        };
        Ok(Some(candidates[index].clone()))
    }

    /// Applies one activated ability's damage to a resolved unit and settles the deaths it caused.
    pub(super) fn damage_unit_and_settle_deaths(
        &mut self,
        target: &(IdentityHash, UnitKind, Seat),
        amount: u16,
        source: UnitDamageSource,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.damage_unit_ending_stealth(target, amount, source, None, outcomes)
    }

    /// As [`Self::damage_unit_and_settle_deaths`], for damage a minion's own ability deals: that
    /// ends its Stealth before the dead are named.
    fn damage_unit_ending_stealth(
        &mut self,
        target: &(IdentityHash, UnitKind, Seat),
        amount: u16,
        source: UnitDamageSource,
        dealer: Option<&RealmReference>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let (target_instance_id, target_kind, target_seat) = target;
        let result = self.apply_simple_damage(
            *target_kind,
            *target_seat,
            target_instance_id,
            amount,
            source,
            outcomes,
        )?;
        if let Some(dealer) = dealer {
            self.end_source_stealth(dealer, outcomes)?;
        }
        let casualties = self.finish_damage_group(
            result
                .lethal_damage_dealt
                .then(|| target_instance_id.clone())
                .into_iter()
                .collect(),
            result
                .avatar_defeated
                .then_some(*target_seat)
                .into_iter()
                .collect(),
            outcomes,
        )?;
        if !casualties.minions.is_empty() || !casualties.avatars.is_empty() {
            self.begin_minion_deaths(
                &casualties.minions,
                &casualties.avatars,
                Phase::Main,
                self.position.active_seat,
                outcomes,
            )?;
        }
        Ok(())
    }

    pub(super) fn apply_sparkmage_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
        forced_random_outcome: Option<&IdentityHash>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::ActivateSparkmage {
            source_instance_id,
            target_location,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let seat = action.seat;
        let player = &self.position.players[seat_index(seat)];
        let CardFacts::Avatar(facts) =
            &self.rules.cards[usize::from(player.avatar.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        let target_is_nearby = std::iter::once(player.avatar.location)
            .chain(
                player
                    .avatar
                    .location
                    .bordering(crate::board::JoinedEdges::default()),
            )
            .chain(
                player
                    .avatar
                    .location
                    .diagonals(crate::board::JoinedEdges::default()),
            )
            .any(|cell| cell == target_location.cell);
        if self.position.phase != Phase::Main
            || self.position.active_seat != seat
            || self.position.decision_seat != seat
            || player.avatar.card.instance_id != *source_instance_id
            || player.avatar.tapped
            || !facts
                .tap_damage_random_other_unit_at_nearby_location_per_air_threshold_cast_this_turn
            || target_location.region != Region::Surface
            || !target_is_nearby
            || !self.surface_location_exists(target_location.cell)
        {
            return Err(GameError::IllegalAction);
        }
        let amount = player.air_thresholds_cast_this_turn.unwrap_or(0);
        let (_, damage_source) =
            self.combatant_damage_stats(UnitKind::Avatar, seat, source_instance_id)?;
        self.position.players[seat_index(seat)].avatar.tapped = true;

        // An opposing Ward on the targeted location stops the damage, so nothing is drawn.
        let selected = if self.location_ward_stops(*target_location, seat) {
            None
        } else {
            self.draw_random_other_unit_here(
                *target_location,
                source_instance_id,
                "sparkmage_random_other_unit_at_nearby_location",
                random_draws,
                forced_random_outcome,
            )?
        };
        outcomes.push("sparkmage-activated", || {
            let mut payload = json!({
                "amount": amount,
                "seat": seat,
                "sourceInstanceId": source_instance_id,
                "targetLocation": target_location,
            });
            if let Some((target_instance_id, target_kind, target_seat)) = &selected {
                payload["targetInstanceId"] = json!(target_instance_id);
                payload["targetKind"] = json!(target_kind.as_str());
                payload["targetSeat"] = json!(target_seat);
            }
            payload
        });
        self.protect_warded_location(*target_location, seat, outcomes);
        self.record_unit_interaction(UnitKind::Avatar, seat, source_instance_id, outcomes)?;

        if let Some(target) = selected
            && amount > 0
        {
            self.damage_unit_and_settle_deaths(&target, amount, damage_source, outcomes)?;
        }
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn apply_begin_chain_magic(
        &mut self,
        action: &IssuedAction,
    ) -> Result<(), GameError> {
        let ActionDescriptor::BeginChainMagic {
            card_id,
            card_instance_id,
            caster_instance_id,
            discard_card_instance_id,
            target,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        if self.position.phase != Phase::Main
            || !self
                .legal_actions()?
                .iter()
                .any(|candidate| candidate.descriptor == action.descriptor)
        {
            return Err(GameError::IllegalAction);
        }
        let card = self.position.players[seat_index(action.seat)]
            .hand_spellbook
            .iter()
            .find(|card| {
                card.instance_id == *card_instance_id
                    && self.rules.cards[usize::from(card.card_id.0)].id == card_id.as_str()
            })
            .ok_or(GameError::IllegalAction)?;
        let CardFacts::Magic(facts) = &self.rules.cards[usize::from(card.card_id.0)].facts else {
            return Err(GameError::IllegalAction);
        };
        if facts.discard_card_as_additional_cost {
            let Some(discard_id) = discard_card_instance_id else {
                return Err(GameError::IllegalAction);
            };
            if !self.chain_magic_discard_still_legal(action.seat, card_instance_id, discard_id) {
                return Err(GameError::IllegalAction);
            }
        } else if discard_card_instance_id.is_some() {
            return Err(GameError::IllegalAction);
        }
        self.position.pending_chain_magic = PendingField::Pending(PendingChainMagic {
            card_id: card.card_id,
            card_instance_id: card_instance_id.clone(),
            caster_instance_id: caster_instance_id.clone(),
            discard_card_instance_id: discard_card_instance_id.clone(),
            seat: action.seat,
            targets: vec![target.clone()],
        });
        self.position.phase = Phase::ChainMagic;
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn apply_extend_chain_magic(
        &mut self,
        action: &IssuedAction,
    ) -> Result<(), GameError> {
        let ActionDescriptor::ExtendChainMagic { target } = &action.descriptor else {
            return Err(GameError::IllegalAction);
        };
        if self.position.phase != Phase::ChainMagic
            || !self
                .legal_actions()?
                .iter()
                .any(|candidate| candidate.descriptor == action.descriptor)
        {
            return Err(GameError::IllegalAction);
        }
        self.position
            .pending_chain_magic
            .as_pending_mut()
            .ok_or(GameError::IllegalAction)?
            .targets
            .push(target.clone());
        self.position.state_version += 1;
        Ok(())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one staged Chain Magic transaction keeps payment and simultaneous damage atomic"
    )]
    pub(super) fn apply_resolve_chain_magic(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if !matches!(action.descriptor, ActionDescriptor::ResolveChainMagic)
            || self.position.phase != Phase::ChainMagic
            || !self
                .legal_actions()?
                .iter()
                .any(|candidate| candidate.descriptor == action.descriptor)
        {
            return Err(GameError::IllegalAction);
        }
        let pending = self
            .position
            .pending_chain_magic
            .as_pending()
            .cloned()
            .ok_or(GameError::IllegalAction)?;
        let player_index = seat_index(action.seat);
        let hand_index = self.position.players[player_index]
            .hand_spellbook
            .iter()
            .position(|card| {
                card.card_id == pending.card_id && card.instance_id == pending.card_instance_id
            })
            .ok_or(GameError::IllegalAction)?;
        let definition = &self.rules.cards[usize::from(pending.card_id.0)];
        let CardFacts::Magic(facts) = &definition.facts else {
            return Err(GameError::IllegalAction);
        };
        if facts.effect != MagicEffect::DamageChainNearbyUnits {
            return Err(GameError::IllegalAction);
        }
        let card_id = definition.id.clone();
        let thresholds = facts.thresholds;
        let magic_origin = DamageOrigin::magic(thresholds);
        let extra_targets = u64::try_from(pending.targets.len().saturating_sub(1))
            .map_err(|_| GameError::IllegalAction)?;
        let mana_paid =
            self.changed_cost(pending.seat, (None, facts.rarity), facts.mana_cost, None)
                + CHAIN_MAGIC_EXTRA_TARGET_MANA.saturating_mul(extra_targets);
        let mana_paid = u16::try_from(mana_paid).map_err(|_| GameError::IllegalAction)?;
        let life_paid = facts.pay_life_as_additional_cost;
        if life_paid.is_some_and(|amount| {
            self.position.players[player_index].avatar.life < u16::from(amount)
        }) {
            return Err(GameError::IllegalAction);
        }
        if facts.discard_card_as_additional_cost {
            let Some(discard_id) = pending.discard_card_instance_id.as_ref() else {
                return Err(GameError::IllegalAction);
            };
            if !self.chain_magic_discard_still_legal(
                action.seat,
                &pending.card_instance_id,
                discard_id,
            ) {
                return Err(GameError::IllegalAction);
            }
            self.pay_chosen_hand_discard(
                action.seat,
                discard_id,
                &pending.card_instance_id,
                outcomes,
            )?;
        } else if pending.discard_card_instance_id.is_some() {
            return Err(GameError::IllegalAction);
        }
        if let Some(amount) = life_paid {
            self.pay_avatar_life(action.seat, amount, &pending.card_instance_id, outcomes)?;
        }
        let caster_kind = self
            .spellcaster_kind(action.seat, &pending.caster_instance_id)
            .ok_or(GameError::IllegalAction)?;
        let next_air_thresholds_cast_this_turn = self.position.players[player_index]
            .air_thresholds_cast_this_turn
            .map(|cast_air| {
                let added = u16::try_from(thresholds.get(Element::Air))
                    .map_err(|_| GameError::IllegalAction)?;
                cast_air.checked_add(added).ok_or(GameError::IllegalAction)
            })
            .transpose()?;
        let card = self.position.players[player_index]
            .hand_spellbook
            .remove(hand_index);
        let owner = card.owner;
        let compact_card_id = card.card_id;
        self.pay_for_spell(
            action.seat,
            mana_paid.into(),
            (compact_card_id, &card.instance_id),
            None,
            outcomes,
        )?;
        let player = &mut self.position.players[player_index];
        player.air_thresholds_cast_this_turn = next_air_thresholds_cast_this_turn;
        self.position.players[seat_index(owner)].cemetery.push(card);
        self.position.pending_chain_magic = PendingField::Resolved;
        self.position.decision_seat = self.position.active_seat;
        self.position.phase = Phase::Main;
        outcomes.push("magic-cast", || {
            let mut payload = json!({
                "cardId": card_id,
                "casterInstanceId": pending.caster_instance_id,
                "instanceId": pending.card_instance_id,
                "manaPaid": mana_paid,
                "seat": action.seat,
                "targetInstanceIds": pending.targets.iter().map(UnitTarget::instance_id).collect::<Vec<_>>(),
            });
            if let Some(discard_card_instance_id) = pending.discard_card_instance_id.as_ref() {
                payload["discardCardInstanceId"] = json!(discard_card_instance_id);
            }
            if let Some(amount) = life_paid {
                payload["lifePaid"] = json!(amount);
            }
            payload
        });
        self.record_spellcast(caster_kind, action.seat, &pending.caster_instance_id)?;
        let targets = pending
            .targets
            .iter()
            .map(|target| {
                let kind = match target {
                    UnitTarget::Avatar { .. } => UnitKind::Avatar,
                    UnitTarget::Minion { .. } => UnitKind::Minion,
                };
                let status = self.unit_damage_status(kind, target.seat(), target.instance_id())?;
                Ok((target.clone(), kind, status))
            })
            .collect::<Result<Vec<_>, GameError>>()?;
        for (target, _, _) in &targets {
            outcomes.push("magic-damage-allocated", || {
                json!({
                    "amount": CHAIN_MAGIC_DAMAGE,
                    "sourceInstanceId": pending.card_instance_id,
                    "targetInstanceId": target.instance_id(),
                })
            });
        }
        let mut dead_minions = Vec::new();
        let mut defeated_avatars = Vec::new();
        for (target, kind, status) in targets {
            let result = self.apply_simple_damage_with_status(
                kind,
                target.seat(),
                target.instance_id(),
                CHAIN_MAGIC_DAMAGE,
                UnitDamageSource {
                    card: pending.card_id,
                    origin: magic_origin,
                    current_power: 0,
                    lethal: false,
                },
                status,
                outcomes,
            )?;
            if result.lethal_damage_dealt {
                dead_minions.push(target.instance_id().clone());
            }
            if result.avatar_defeated && !defeated_avatars.contains(&target.seat()) {
                defeated_avatars.push(target.seat());
            }
        }
        let DamageCasualties {
            minions: dead_minions,
            avatars: defeated_avatars,
        } = self.finish_damage_group(dead_minions, defeated_avatars, outcomes)?;
        if !dead_minions.is_empty() || !defeated_avatars.is_empty() {
            self.begin_minion_deaths(
                &dead_minions,
                &defeated_avatars,
                Phase::Main,
                self.position.active_seat,
                outcomes,
            )?;
        }
        if let Some(deathrites) = &mut self.position.pending_deathrites {
            deathrites.deferred_magic_resolved = Some(DeferredMagicResolved {
                card_id: compact_card_id,
                instance_id: pending.card_instance_id.clone(),
                owner,
            });
        } else {
            let resolved_start = outcomes.len();
            outcomes.push("magic-resolved", || {
                json!({
                    "cardId": card_id,
                    "instanceId": pending.card_instance_id,
                    "owner": owner,
                })
            });
            outcomes.move_tail_before_completion(resolved_start);
        }
        self.position.state_version += 1;
        Ok(())
    }

    /// Publicly draws one dead minion from either cemetery and opens the free placement it owes.
    ///
    /// Returns whether the caster still owes that placement; an empty cemetery pool or a minion
    /// with no legal location resolves the Magic immediately instead.
    pub(super) fn begin_cemetery_summon(
        &mut self,
        request: CemeterySummonRequest<'_>,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
        forced_random_outcome: Option<&IdentityHash>,
    ) -> Result<bool, GameError> {
        let CemeterySummonRequest {
            card_instance_id,
            caster_instance_id,
            seat,
            source_magic_card_id,
            source_magic_owner,
        } = request;
        let mut candidates: Vec<(Seat, IdentityHash, CardId)> = Vec::new();
        for owner in [Seat::North, Seat::South] {
            for card in &self.position.players[seat_index(owner)].cemetery {
                if matches!(
                    self.rules.cards[usize::from(card.card_id.0)].facts,
                    CardFacts::Minion(_)
                ) {
                    candidates.push((owner, card.instance_id.clone(), card.card_id));
                }
            }
        }
        candidates.sort_unstable_by(|left, right| left.1.cmp(&right.1));
        if candidates.is_empty() {
            return Ok(false);
        }
        let index = if let Some(forced) = forced_random_outcome {
            candidates
                .iter()
                .position(|(_, instance_id, _)| instance_id == forced)
                .ok_or(GameError::IllegalAction)?
        } else {
            draw_index(
                &mut self.position.prng,
                candidates.len(),
                "magic_random_dead_minion",
                "dead_minion_instance_candidate",
                random_draws,
            )?
        };
        let (card_owner, dead_instance_id, dead_card_id) = candidates.swap_remove(index);
        let dead_definition = &self.rules.cards[usize::from(dead_card_id.0)];
        let CardFacts::Minion(facts) = &dead_definition.facts else {
            return Err(invalid("cemetery minion candidate lacks minion facts"));
        };
        let dead_card_name = dead_definition.id.clone();
        // Placement is asked as if the minion had already left the cemetery, which
        // continuous effects learn from the pending summon.
        self.position.pending_cemetery_summon = Some(PendingCemeterySummon {
            card_instance_id: dead_instance_id.clone(),
            card_owner,
            caster_instance_id: caster_instance_id.clone(),
            seat,
            source_magic_card_id,
            source_magic_instance_id: card_instance_id.clone(),
            source_magic_owner,
        });
        let placements = self.free_summon_destinations(seat, facts);
        outcomes.push("dead-minion-selected", || {
            json!({
                "cardId": dead_card_name,
                "instanceId": dead_instance_id,
                "owner": card_owner,
                "seat": seat,
                "sourceInstanceId": card_instance_id,
            })
        });
        if placements.is_empty() {
            outcomes.push("minion-summon-failed", || {
                json!({
                    "instanceId": dead_instance_id,
                    "owner": card_owner,
                    "reason": "no-legal-location",
                    "seat": seat,
                    "sourceInstanceId": card_instance_id,
                })
            });
            self.position.pending_cemetery_summon = None;
            return Ok(false);
        }
        self.position.phase = Phase::CemeterySummon;
        Ok(true)
    }
}
