//! Operations that only a card or two ask for.

use super::super::{EffectFrame, EffectSettlement, Game, GameError, OutcomeLog, UnitSet};
use super::forced_steps::square_toward;
use super::projectile::ShotDirection;
use super::pull::unit_target;
use crate::ability::{SpatialRelation, Special};
use crate::action::ProjectileDirection;
use crate::board::Cell;
use crate::deck::Rarity;
use crate::game::held_spells::HeldSpell;
use crate::game::{
    ArtifactPlacement, CardFacts, CardInstance, IdentityHash, Location, Region, Seat, UnitKind,
    UnitTarget, draw_index, json, other_seat, seat_index, shuffle,
};

impl Game {
    pub(in crate::game) fn op_special(
        &mut self,
        frame: &mut EffectFrame,
        what: Special,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<Vec<IdentityHash>, GameError> {
        match what {
            Special::OpponentDiscardsRandom => {
                self.discard_random(frame, other_seat(frame.source.controller), outcomes)
            }
            Special::NearAvatarsDiscardRandom => {
                let (region, cells) = self.effect_anchor(&frame.source)?;
                for seat in [frame.source.controller, other_seat(frame.source.controller)] {
                    let avatar = self.position.players[seat_index(seat)].avatar.location;
                    if region == Region::Surface && Self::footprints_nearby(&cells, &[avatar]) {
                        self.discard_random(frame, seat, outcomes)?;
                    }
                }
                Ok(Vec::new())
            }
            Special::StealRandomSpell => self.steal_random_spell(frame, outcomes),
            Special::DestroyRandomArtifact => {
                let mut artifacts: Vec<_> = self
                    .position
                    .artifacts
                    .iter()
                    .map(|artifact| artifact.card.instance_id.clone())
                    .collect();
                let mut automatons: Vec<_> = self
                    .position
                    .units
                    .iter()
                    .map(|unit| unit.card.instance_id.clone())
                    .filter(|id| self.is_artifact_minion(id))
                    .collect();
                self.keep_reachable(frame.card_id, &mut automatons);
                artifacts.extend(automatons);
                let Some(picked) = self.pick_random(frame, artifacts, "artifact")? else {
                    return Ok(Vec::new());
                };
                let (minions, artifacts) = if self.is_artifact_minion(&picked) {
                    (vec![picked], Vec::new())
                } else {
                    (Vec::new(), vec![picked])
                };
                self.raze_for(
                    frame,
                    (minions, artifacts, Vec::new(), Vec::new()),
                    outcomes,
                )
            }
            Special::DestroyEverything => self.raze_matching(frame, |_| true, outcomes),
            Special::DestroyNoble => {
                let noble = |facts: &CardFacts| {
                    let rarity = match facts {
                        CardFacts::Minion(facts) => facts.rarity,
                        CardFacts::Artifact(facts) => facts.rarity,
                        CardFacts::Aura(facts) => facts.rarity,
                        CardFacts::Site(facts) => facts.rarity,
                        CardFacts::Avatar(_) | CardFacts::Magic(_) => None,
                    };
                    matches!(rarity, Some(Rarity::Elite | Rarity::Unique))
                };
                self.raze_matching(frame, noble, outcomes)
            }
            Special::DestroyBelow => {
                let below = [Region::Underground, Region::Underwater];
                let mut minions: Vec<_> = self
                    .position
                    .units
                    .iter()
                    .filter(|unit| below.contains(&unit.region) && !unit.rings_realm)
                    .map(|unit| unit.card.instance_id.clone())
                    .collect();
                self.keep_reachable(frame.card_id, &mut minions);
                let mut artifacts = Vec::new();
                for artifact in &self.position.artifacts {
                    if below.contains(&self.artifact_location(artifact)?.region) {
                        artifacts.push(artifact.card.instance_id.clone());
                    }
                }
                self.raze_for(
                    frame,
                    (minions, artifacts, Vec::new(), Vec::new()),
                    outcomes,
                )
            }
            Special::DestroyArmsNear => {
                let (region, cells) = self.effect_anchor(&frame.source)?;
                let near = self.selected_artifacts(region, &cells, SpatialRelation::Nearby);
                let mut arms = Vec::new();
                for artifact in &self.position.artifacts {
                    if !near.contains(&artifact.card.instance_id) {
                        continue;
                    }
                    let card = &self.rules.cards[usize::from(artifact.card.card_id.0)];
                    let CardFacts::Artifact(facts) = &card.facts else {
                        return Err(GameError::IllegalAction);
                    };
                    let subtypes = facts.subtypes.as_deref().ok_or_else(|| {
                        GameError::UnsupportedMechanic(format!("{} lists no subtypes", card.id))
                    })?;
                    if subtypes.iter().any(|own| own == "Weapon" || own == "Armor") {
                        arms.push(artifact.card.instance_id.clone());
                    }
                }
                self.raze_for(frame, (Vec::new(), arms, Vec::new(), Vec::new()), outcomes)
            }
            Special::ThrowLender => self.throw_lender(frame, outcomes),
            Special::RollForSpells => self.roll_for_spells(frame, outcomes),
            Special::DestroyChosenCard => self.destroy_chosen_card(frame, outcomes),
            Special::SacrificeAllForPower => self.sacrifice_all_for_power(frame, outcomes),
            Special::SacrificeSelf => {
                let Some((id, UnitKind::Minion, _)) =
                    self.effect_recipients(frame, UnitSet::Source)?.pop()
                else {
                    return Ok(Vec::new());
                };
                outcomes.push(
                    "minion-sacrificed",
                    || json!({"instanceId": id, "sourceInstanceId": id}),
                );
                frame.pending_settlement = Some(EffectSettlement::Region);
                Ok(vec![id])
            }
            Special::SacrificeCard => self.sacrifice_card(frame, outcomes),
            Special::SacrificeCardThenDone => {
                if frame.chosen_card.is_some() {
                    self.end_program(frame)?;
                }
                self.sacrifice_card(frame, outcomes)
            }
            Special::SacrificeCardOrSkip => {
                if frame.chosen_card.is_none() {
                    frame.cursor += 2;
                }
                self.sacrifice_card(frame, outcomes)
            }
            _ => self
                .move_or_keep(frame, what, outcomes)
                .map(|()| Vec::new()),
        }
    }

    fn move_or_keep(
        &mut self,
        frame: &mut EffectFrame,
        what: Special,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        match what {
            Special::PushAll => self.push_all(frame, outcomes),
            Special::SlideColumn => self.slide_column(frame, outcomes),
            Special::RecallChosen => self.recall_chosen(frame, outcomes),
            Special::HaulTarget => self.haul_target(frame, UnitSet::Target, outcomes),
            Special::HaulHit => self.haul_target(frame, UnitSet::Chosen, outcomes),
            Special::FaceForward => {
                let (region, cells) = self.effect_anchor(&frame.source)?;
                frame.shot = Some(ShotDirection {
                    origin: cells[0],
                    region,
                    direction: match frame.source.controller {
                        Seat::North => ProjectileDirection::South,
                        Seat::South => ProjectileDirection::North,
                    },
                });
                Ok(())
            }
            Special::Advance => self.advance_source(frame, outcomes),
            Special::BurrowSource => self.burrow_source(frame, outcomes),
            Special::HoldSite => {
                frame.held_site.clone_from(&frame.chosen_site);
                Ok(())
            }
            Special::SwapHeldSite => {
                let cells = [&frame.held_site, &frame.chosen_site].map(|site| {
                    site.as_ref()
                        .and_then(|site| self.site_destination_cell(site))
                });
                if let [Some(one), Some(other)] = cells {
                    self.exchange_sites(frame, one, other, outcomes);
                }
                Ok(())
            }
            Special::BanishSite => self.banish_site(frame, outcomes),
            Special::ShuffleInCard => self.shuffle_in_card(frame, outcomes),
            Special::HoldCard => {
                frame.held_card = frame.chosen_card.take();
                Ok(())
            }
            Special::RaiseBoth => self.raise_both(frame, outcomes),
            Special::ShotAhead => {
                let shot = frame.shot.as_mut().ok_or(GameError::IllegalAction)?;
                match square_toward(shot.origin, shot.direction) {
                    Some(next) => shot.origin = next,
                    None => self.end_program(frame)?,
                }
                Ok(())
            }
            Special::AskAgain => {
                let moved = frame.chosen.as_ref().is_some_and(|chosen| {
                    let Some((kind, seat)) = self.referenced_unit(chosen) else {
                        return true;
                    };
                    let id = chosen.instance_id().clone();
                    self.unit_has_trait(
                        frame,
                        &unit_target(id, kind, seat),
                        crate::ability::UnitTrait::Elsewhere,
                    )
                });
                if moved {
                    frame.cursor -= 3;
                }
                Ok(())
            }
            _ => self.op_counted(frame, what, outcomes),
        }
    }

    /// One of these at random. The action records the draw with its other ones.
    fn pick_random(
        &mut self,
        frame: &EffectFrame,
        mut candidates: Vec<IdentityHash>,
        purpose: &str,
    ) -> Result<Option<IdentityHash>, GameError> {
        candidates.sort_unstable();
        if candidates.len() < 2 {
            return Ok(candidates.pop());
        }
        if self.lucky_charm_count(frame.source.controller) > 0 {
            return Err(GameError::UnsupportedMechanic(
                "choosing between two random cards of a program".to_owned(),
            ));
        }
        let index = draw_index(
            &mut self.position.prng,
            candidates.len(),
            &format!("program_random_{purpose}"),
            "card_candidate",
            Some(&mut self.program_draws),
        )?;
        Ok(Some(candidates.swap_remove(index)))
    }

    fn discard_random(
        &mut self,
        frame: &EffectFrame,
        seat: Seat,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<Vec<IdentityHash>, GameError> {
        let player = &self.position.players[seat_index(seat)];
        let hand = player.hand_spellbook.iter().chain(&player.hand_atlas);
        let hand = hand.map(|card| card.instance_id.clone()).collect();
        if let Some(card) = self
            .pick_random(frame, hand, "discard")?
            .and_then(|picked| self.take_from_zones(&picked))
        {
            self.discard_card(frame, card, outcomes);
        }
        Ok(Vec::new())
    }

    /// Each player holds only cards of their own.
    pub(super) fn discard_card(
        &mut self,
        frame: &EffectFrame,
        card: CardInstance,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        let definition = &self.rules.cards[usize::from(card.card_id.0)];
        let zone = if matches!(definition.facts, CardFacts::Site(_)) {
            "atlas"
        } else {
            "spellbook"
        };
        outcomes.push("card-discarded", || {
            json!({"cardId": definition.id, "instanceId": card.instance_id, "owner": card.owner,
                "seat": card.owner, "sourceInstanceId": frame.source.instance_id, "zone": zone})
        });
        self.position.players[seat_index(card.owner)]
            .cemetery
            .push(card);
    }

    fn steal_random_spell(
        &mut self,
        frame: &EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<Vec<IdentityHash>, GameError> {
        let holder = frame.source.realm.clone().ok_or(GameError::IllegalAction)?;
        if !self.realm_reference_exists(&holder) {
            return Ok(Vec::new());
        }
        let victim = other_seat(frame.source.controller);
        let hand = &self.position.players[seat_index(victim)].hand_spellbook;
        let hand = hand.iter().map(|card| card.instance_id.clone()).collect();
        if let Some(card) = self
            .pick_random(frame, hand, "theft")?
            .and_then(|picked| self.take_from_zones(&picked))
        {
            outcomes.push("spell-stolen", || {
                json!({"cardId": self.rules.cards[usize::from(card.card_id.0)].id,
                    "instanceId": card.instance_id, "owner": card.owner,
                    "seat": frame.source.controller, "sourceInstanceId": frame.source.instance_id})
            });
            self.position.held_spells.push(HeldSpell {
                card,
                holder,
                stolen: true,
            });
        }
        Ok(Vec::new())
    }

    fn raze_for(
        &mut self,
        frame: &mut EffectFrame,
        (minions, mut artifacts, mut auras, sites): (
            Vec<IdentityHash>,
            Vec<IdentityHash>,
            Vec<IdentityHash>,
            Vec<Cell>,
        ),
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<Vec<IdentityHash>, GameError> {
        artifacts.sort_unstable();
        auras.sort_unstable();
        frame.pending_settlement = Some(EffectSettlement::Region);
        let source = frame.source.instance_id.clone();
        self.raze(&source, (minions, artifacts, auras, sites), outcomes)
    }

    /// Avatars can't be destroyed.
    fn raze_matching(
        &mut self,
        frame: &mut EffectFrame,
        wanted: impl Fn(&CardFacts) -> bool,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<Vec<IdentityHash>, GameError> {
        let hit =
            |card: &CardInstance| wanted(&self.rules.cards[usize::from(card.card_id.0)].facts);
        let position = &self.position;
        let mut minions: Vec<_> = position
            .units
            .iter()
            .filter(|unit| hit(&unit.card))
            .map(|unit| unit.card.instance_id.clone())
            .collect();
        self.keep_reachable(frame.card_id, &mut minions);
        let artifacts = position
            .artifacts
            .iter()
            .filter(|artifact| hit(&artifact.card))
            .map(|artifact| artifact.card.instance_id.clone())
            .collect();
        let auras = position
            .auras
            .iter()
            .filter(|aura| hit(&aura.card))
            .map(|aura| aura.card.instance_id.clone())
            .collect();
        let sites = Cell::ALL
            .into_iter()
            .filter(|cell| {
                position.sites[cell.index()]
                    .as_ref()
                    .is_some_and(|site| hit(&site.card))
            })
            .collect();
        self.raze_for(frame, (minions, artifacts, auras, sites), outcomes)
    }

    /// A Ward does not stop a sacrifice.
    fn sacrifice_card(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<Vec<IdentityHash>, GameError> {
        let Some(picked) = frame.chosen_card.take() else {
            return Ok(Vec::new());
        };
        let source = frame.source.instance_id.clone();
        frame.pending_settlement = Some(EffectSettlement::Region);
        let logged = |kind: &'static str, outcomes: &mut OutcomeLog<'_>| {
            outcomes.push(
                kind,
                || json!({"instanceId": picked, "sourceInstanceId": source}),
            );
        };
        if self
            .position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == picked)
        {
            logged("minion-sacrificed", outcomes);
            return Ok(vec![picked]);
        }
        if self
            .position
            .artifacts
            .iter()
            .any(|artifact| artifact.card.instance_id == picked)
        {
            logged("artifact-sacrificed", outcomes);
            return self.raze_for(
                frame,
                (Vec::new(), vec![picked], Vec::new(), Vec::new()),
                outcomes,
            );
        }
        logged("aura-sacrificed", outcomes);
        self.raze_for(
            frame,
            (Vec::new(), Vec::new(), vec![picked], Vec::new()),
            outcomes,
        )
    }

    /// A Ward saves the site once, and one that can't be moved stays.
    fn banish_site(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some(cell) = self.chosen_site_cell(frame) else {
            return Ok(());
        };
        let Some(site) = self.position.sites[cell.index()].clone() else {
            return Ok(());
        };
        let id = &site.card.instance_id;
        if self.site_stays_put(cell) || self.consume_site_ward(cell, id, outcomes)? {
            return Ok(());
        }
        self.remap_returned_site_occupants_to_void(cell);
        self.forget_site_entry_usage(&site.card);
        self.site_left_control(site.controller)?;
        self.position.sites[cell.index()] = None;
        self.drop_departed_site_floods();
        outcomes.push("site-banished", || {
            json!({"cell": cell, "instanceId": id, "seat": site.controller,
                "sourceInstanceId": frame.source.instance_id})
        });
        frame.pending_settlement = Some(EffectSettlement::Region);
        Ok(())
    }

    fn shuffle_in_card(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some(card) = frame
            .chosen_card
            .take()
            .and_then(|card| self.take_from_zones(&card))
        else {
            return Ok(());
        };
        let definition = &self.rules.cards[usize::from(card.card_id.0)];
        let site = matches!(definition.facts, CardFacts::Site(_));
        outcomes.push("card-shuffled-in", || {
            json!({"cardId": definition.id, "instanceId": card.instance_id, "owner": card.owner,
                "sourceInstanceId": frame.source.instance_id})
        });
        let player = &mut self.position.players[seat_index(card.owner)];
        let deck = if site {
            &mut player.atlas
        } else {
            &mut player.spellbook
        };
        deck.push(card);
        shuffle(
            deck,
            &mut self.position.prng,
            "program_shuffle",
            &mut self.program_draws,
        )?;
        // Back to the choice, for the next one.
        frame.cursor -= 2;
        Ok(())
    }

    fn chosen_direction(frame: &EffectFrame) -> Result<ProjectileDirection, GameError> {
        Ok(frame.shot.ok_or(GameError::IllegalAction)?.direction)
    }

    /// Carried artifacts go with their bearers; nothing is pushed into the void.
    fn push_all(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let direction = Self::chosen_direction(frame)?;
        let units = self.every_unit(|place, _| place.region == Region::Surface)?;
        self.push_units(frame, units, direction, outcomes)?;
        for index in 0..self.position.artifacts.len() {
            let ArtifactPlacement::Loose {
                location,
                region: Region::Surface,
            } = self.position.artifacts[index].placement
            else {
                continue;
            };
            let Some(next) = square_toward(location, direction)
                .filter(|next| self.surface_location_exists(*next))
            else {
                continue;
            };
            let artifact = &mut self.position.artifacts[index];
            artifact.placement = ArtifactPlacement::Loose {
                location: next,
                region: Region::Surface,
            };
            let source = &frame.source.instance_id;
            outcomes.push("artifact-pushed", || {
                json!({"from": location, "instanceId": artifact.card.instance_id,
                    "sourceInstanceId": source, "to": next})
            });
        }
        Ok(())
    }

    fn slide_column(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let direction = Self::chosen_direction(frame)?;
        let (_, cells) = self.effect_anchor(&frame.source)?;
        let file = cells[0].file_index();
        let units = self.every_unit(|place, cells| {
            place.region != Region::Void
                && cells
                    .iter()
                    .any(|cell| cell.file_index() == file && self.is_land_site(*cell))
        })?;
        self.push_units(frame, units, direction, outcomes)
    }

    fn every_unit(
        &self,
        wanted: impl Fn(Location, &[Cell]) -> bool,
    ) -> Result<Vec<UnitTarget>, GameError> {
        let avatars = [Seat::North, Seat::South].map(|seat| UnitTarget::Avatar {
            instance_id: self.position.players[crate::game::seat_index(seat)]
                .avatar
                .card
                .instance_id
                .clone(),
            seat,
        });
        let minions = self.position.units.iter().map(|unit| UnitTarget::Minion {
            instance_id: unit.card.instance_id.clone(),
            seat: unit.controller,
        });
        let mut found = Vec::new();
        for unit in avatars.into_iter().chain(minions) {
            if wanted(
                self.unit_target_location(&unit)?,
                self.unit_target_occupied_cells(&unit)?,
            ) {
                found.push(unit);
            }
        }
        Ok(found)
    }

    fn push_units(
        &mut self,
        frame: &mut EffectFrame,
        units: Vec<UnitTarget>,
        direction: ProjectileDirection,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let carried = units
            .into_iter()
            .map(|unit| match unit {
                UnitTarget::Avatar { instance_id, seat } => (instance_id, UnitKind::Avatar, seat),
                UnitTarget::Minion { instance_id, seat } => (instance_id, UnitKind::Minion, seat),
            })
            .collect();
        // Any two neighbouring squares name the same step for everybody.
        let (from, to) = Cell::ALL
            .into_iter()
            .find_map(|cell| Some((cell, square_toward(cell, direction)?)))
            .ok_or(GameError::IllegalAction)?;
        self.sweep_step(frame, carried, (from, to), "unit-pushed", outcomes)?;
        frame.pending_settlement = Some(EffectSettlement::Region);
        Ok(())
    }

    fn recall_chosen(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some((instance_id, kind, seat)) = self.effect_recipients(frame, UnitSet::Chosen)?.pop()
        else {
            return Ok(());
        };
        let target = unit_target(instance_id, kind, seat);
        let &[cell] = &frame.source.cells[..] else {
            return Err(GameError::UnsupportedMechanic(
                "a recall to a caster on several squares is unresolved".to_owned(),
            ));
        };
        let place = Location {
            cell,
            region: frame.source.region,
        };
        if let Some(area) = self.lone_arrival(&target, place)?
            && self.teleport_unit(
                &target,
                place,
                area,
                None,
                &frame.source.instance_id,
                outcomes,
            )?
        {
            frame.pending_settlement = Some(EffectSettlement::Region);
            // Back to the choice, for the next one.
            frame.cursor -= 2;
        }
        Ok(())
    }

    /// Whatever keeps a teleported unit out keeps a hauled one out.
    fn haul_target(
        &mut self,
        frame: &mut EffectFrame,
        hauled: UnitSet,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some((instance_id, kind, seat)) = self.effect_recipients(frame, hauled)?.pop() else {
            return Ok(());
        };
        let (region, cells) = self.effect_anchor(&frame.source)?;
        let target = unit_target(instance_id.clone(), kind, seat);
        if self.minion_holds_fast(&instance_id)
            || self.forced_move_barred(&target, cells[0], &frame.source.instance_id)
        {
            return Ok(());
        }
        let place = Location {
            cell: cells[0],
            region,
        };
        let Some(area) = self.lone_arrival(&target, place)? else {
            return Ok(());
        };
        let from = self.unit_target_location(&target)?;
        let to = Location {
            cell: area.map_or(place.cell, |area| area[0]),
            region,
        };
        let left = self.minion_occupied_site_incarnations(&instance_id)?;
        self.relocate_minion(&instance_id, to, area)?;
        self.apply_minion_site_entry_effect_group(
            std::iter::once((&instance_id, left.as_slice())),
            outcomes,
        )?;
        let source = &frame.source.instance_id;
        outcomes.push("unit-pulled", || {
            json!({"from": from, "seat": seat, "sourceInstanceId": source,
                "targetInstanceId": instance_id, "to": to})
        });
        frame.pending_settlement = Some(EffectSettlement::Region);
        Ok(())
    }

    fn advance_source(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let direction = Self::chosen_direction(frame)?;
        let mover = self.effect_recipients(frame, UnitSet::Source)?.pop();
        if let Some((instance_id, kind, seat)) = mover {
            let unit = unit_target(instance_id.clone(), kind, seat);
            let from = self.unit_target_location(&unit)?;
            if let Some(cell) = square_toward(from.cell, direction) {
                let to = Location { cell, ..from };
                if self
                    .card_effect_step_destinations(&unit, from)?
                    .contains(&to)
                {
                    self.move_unit_target_to(&unit, to, outcomes)?;
                    let source = &frame.source.instance_id;
                    outcomes.push("unit-stepped", || {
                        json!({"from": from, "seat": seat, "sourceInstanceId": source,
                            "targetInstanceId": instance_id, "to": to})
                    });
                    frame.pending_settlement = Some(EffectSettlement::Consequences);
                    return Ok(());
                }
            }
        }
        frame.cursor = self
            .compiled_ability(frame.card_id, frame.entry)
            .ok_or(GameError::IllegalAction)?
            .effects
            .len();
        Ok(())
    }

    fn burrow_source(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some((instance_id, UnitKind::Minion, seat)) =
            self.effect_recipients(frame, UnitSet::Source)?.pop()
        else {
            return Ok(());
        };
        let unit = unit_target(instance_id.clone(), UnitKind::Minion, seat);
        let from = self.unit_target_location(&unit)?;
        let under = self
            .unit_target_occupied_cells(&unit)?
            .iter()
            .all(|cell| self.location_exists_in_region(*cell, Region::Underground));
        if from.region != Region::Surface || !under {
            return Ok(());
        }
        let area = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == instance_id)
            .and_then(|unit| unit.occupied_cells);
        let to = Location {
            region: Region::Underground,
            ..from
        };
        self.relocate_minion(&instance_id, to, area)?;
        outcomes.push("minion-burrowed", || {
            json!({"instanceId": instance_id, "seat": seat, "sourceInstanceId": instance_id,
                "to": to})
        });
        frame.pending_settlement = Some(EffectSettlement::Region);
        Ok(())
    }
}
