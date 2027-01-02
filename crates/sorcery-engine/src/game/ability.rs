//! Statically lowered ability effects used by the effect-frame runtime.

use std::sync::Arc;

pub(super) use crate::ability::{
    AbilityProgram, ControllerRelation, Effect, SelectionSpec, SpatialRelation, UnitArea,
    UnitChoiceSpec, UnitCohort, UnitSet,
};
use crate::ability::{
    ArtifactTokenPlacement, CardSet, EffectDuration, PlayerRef, PlayerSet, Quantity,
    SiteDestinationArea, SiteDestinationQuery, TargetWord, TemporaryModifierKind, TokenDestination,
};
use crate::action::DeckZone;
use crate::facts::{ArtifactEffect, CardFacts, MagicEffect, MinionFacts};

/// The immutable, supported entries for one card definition.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct CompiledAbilities {
    pub(super) magic: Option<Arc<AbilityProgram>>,
    pub(super) genesis: Option<Arc<AbilityProgram>>,
    pub(super) entry: Option<Arc<AbilityProgram>>,
    pub(super) activated: Option<Arc<AbilityProgram>>,
    pub(super) end_of_controller_turn: Option<Arc<AbilityProgram>>,
    pub(super) start_of_controller_turn: Option<Arc<AbilityProgram>>,
    pub(super) enters_place: Option<Arc<AbilityProgram>>,
    /// Whatever triggers when something happens.
    pub(super) moment: Option<Arc<AbilityProgram>>,
    pub(super) deathrite: Option<Arc<AbilityProgram>>,
    /// What units near the card can do because of it.
    pub(super) lent: Option<Arc<AbilityProgram>>,
}

impl CompiledAbilities {
    pub(super) const fn turn_program(
        &self,
        boundary: super::TurnBoundary,
    ) -> Option<&Arc<AbilityProgram>> {
        match boundary {
            super::TurnBoundary::Start => self.start_of_controller_turn.as_ref(),
            super::TurnBoundary::End => self.end_of_controller_turn.as_ref(),
        }
    }

    /// Lowers the supported effects in validated card facts.
    #[must_use]
    pub(super) fn from_facts(facts: &CardFacts) -> Self {
        let mut abilities = Self::lower(facts);
        abilities.moment = facts
            .moment()
            .map(|ability| Arc::new(ability.program.clone()));
        abilities.lent = facts
            .lent()
            .map(|ability| Arc::new(ability.program.clone()));
        abilities
    }

    fn lower(facts: &CardFacts) -> Self {
        match facts {
            CardFacts::Magic(facts) => Self {
                moment: None,
                lent: None,
                magic: compile_magic(facts),
                genesis: None,
                entry: None,
                activated: None,
                end_of_controller_turn: None,
                start_of_controller_turn: None,
                deathrite: None,
                enters_place: None,
            },
            CardFacts::Minion(facts) => Self {
                moment: None,
                lent: None,
                magic: None,
                genesis: compile_genesis(facts),
                entry: (!facts.enters_carrying.is_empty()).then(|| Arc::new(AbilityProgram {
                    selection: None,
                    optional_selection: false,
                    effects: facts.enters_carrying.iter().map(|token| Effect::ConjureToken {
                        token: token.clone(), count: 1, destination: TokenDestination::Source,
                        placement: ArtifactTokenPlacement::Carried,
                    }).collect(),
                })),
                activated: compile_minion_activation(facts),
                end_of_controller_turn: facts
                    .at_end_of_controller_turn_program
                    .clone()
                    .or_else(|| compile_end_of_turn(facts)),
                start_of_controller_turn: facts.at_start_of_controller_turn_program.clone(),
                deathrite: compile_deathrite(facts),
                enters_place: facts
                    .at_enters_place
                    .as_ref()
                    .map(|entry| Arc::new(entry.program.clone())),
            },
            CardFacts::Artifact(facts) => Self {
                moment: None,
                lent: None,
                magic: None,
                genesis: None,
                entry: None,
                activated: match facts.effect {
                    ArtifactEffect::TapBearerAndAnotherAllyHereToDamageTargetWithinTwoStepsThree => {
                        Some(ability_with_selection(
                            Some(SelectionSpec::Unit {
controller: None,
                                kind: None,
                                relation: SpatialRelation::Measured(2),
                                power: None,
                                exclude_source: false,
                                disabled: false, or_immobile: false,
                                subtype: None,
                            }),
                            [Effect::Damage {
                                recipients: UnitSet::Target,
                                amount: Quantity::Fixed(3),
disables: None,
}],
                        ))
                    }
                    _ => None,
                },
                end_of_controller_turn: None,
                start_of_controller_turn: None,
                deathrite: None,
                enters_place: match facts.effect {
                    ArtifactEffect::SurfacedSacrificeToDraw(count) => Some(ability([
                        Effect::SacrificeSource {},
                        Effect::DrawCard { count },
                    ])),
                    _ => None,
                },
            },
            CardFacts::Avatar(facts) => Self {
                moment: None,
                lent: None,
                magic: None,
                genesis: None,
                entry: None,
                activated: facts
                    .activated_program
                    .as_ref()
                    .map(|ability| Arc::clone(&ability.program)),
                end_of_controller_turn: None,
                start_of_controller_turn: None,
                deathrite: None,
                enters_place: None,
            },
            CardFacts::Site(facts) => Self {
                moment: None,
                lent: None,
                magic: None,
                genesis: facts.genesis_program.clone(),
                entry: None,
                activated: facts
                    .activated_program
                    .as_ref()
                    .map(|ability| Arc::clone(&ability.program)),
                end_of_controller_turn: facts.at_end_of_controller_turn_program.clone(),
                start_of_controller_turn: facts.at_start_of_controller_turn_program.clone(),
                deathrite: None,
                enters_place: None,
            },
            CardFacts::Aura(facts) => Self {
                moment: None,
                lent: None,
                magic: None,
                genesis: None,
                entry: None,
                activated: None,
                end_of_controller_turn: match facts.effect {
                    crate::facts::AuraEffect::AtEndOfEachTurnScorchThenMoveWest([
                        here,
                        elsewhere,
                    ]) => Some(ability([
                        Effect::ScorchSurface { here, elsewhere },
                        Effect::MoveSourceWest {},
                    ])),
                    _ => None,
                },
                start_of_controller_turn: aura_start_turn_program(facts.effect),
                deathrite: None,
                enters_place: (facts.effect
                    == crate::facts::AuraEffect::AtMinionEntersAffectedWaterSiteSubmergeItThenReturnSelf)
                .then(|| {
                    ability([
                        Effect::Submerge {
                            recipients: CardSet::Target(TargetWord::Entered),
                        },
                        Effect::ReturnSourceToHand {},
                    ])
                }),
            },
        }
    }
}

/// What an Aura does as its controller's turn starts.
fn aura_start_turn_program(effect: crate::facts::AuraEffect) -> Option<Arc<AbilityProgram>> {
    use crate::ability::{GridAnchor, GridSquare};
    use crate::facts::AuraEffect;
    match effect {
        AuraEffect::ShelterAffectedSitesUntilControllerTurn => {
            Some(ability([Effect::DestroySource { here: false }]))
        }
        AuraEffect::AtStartOfControllerTurnErupt([here, beside, corner]) => {
            let squares = (-1_i8..=1)
                .flat_map(|forward| (-1_i8..=1).map(move |side| (forward, side)))
                .map(|(forward, side)| GridSquare {
                    forward,
                    side,
                    amount: match (forward, side) {
                        (0, 0) => here,
                        (0, _) | (_, 0) => beside,
                        _ => corner,
                    },
                })
                .collect();
            Some(ability([
                Effect::DamageGrid {
                    anchor: GridAnchor::Source,
                    squares,
                    disables: None,
                    at_sites: true,
                    exclude_caster: false,
                    one_sided: false,
                },
                Effect::DestroySource { here: true },
            ]))
        }
        _ => None,
    }
}

fn ability<const N: usize>(effects: [Effect; N]) -> Arc<AbilityProgram> {
    ability_with_selection(None, effects)
}

fn ability_with_selection<const N: usize>(
    selection: Option<SelectionSpec>,
    effects: [Effect; N],
) -> Arc<AbilityProgram> {
    ability_with_options(selection, false, effects)
}

fn ability_with_options<const N: usize>(
    selection: Option<SelectionSpec>,
    optional_selection: bool,
    effects: [Effect; N],
) -> Arc<AbilityProgram> {
    Arc::new(AbilityProgram {
        selection,
        optional_selection,
        effects: Box::new(effects),
    })
}

fn ally_grant(
    modifier: TemporaryModifierKind,
    amount: u16,
    kind: Option<super::UnitKind>,
    draw_spell: bool,
) -> Arc<AbilityProgram> {
    let mut effects = vec![
        Effect::ChooseUnit(UnitChoiceSpec {
            only: None,
            kind,
            relation: SpatialRelation::Anywhere,
            from: crate::ability::ChoiceAnchor::Source,
            exclude_source: false,
            allied_only: true,
            or_disabled_enemy: false,
            ordinary: false,
            targets: false,
            optional: false,
            subtype: None,
        }),
        Effect::Grant {
            duration: EffectDuration::ThisTurn,
            recipients: UnitSet::Chosen,
            modifier,
            amount,
        },
    ];
    if draw_spell {
        effects.push(Effect::Draw {
            zone: DeckZone::Spellbook,
            count: 1,
            from: crate::ability::DeckEnd::Top,
        });
    }
    Arc::new(AbilityProgram {
        selection: None,
        optional_selection: false,
        effects: effects.into_boxed_slice(),
    })
}

// Keep the finite legacy-to-program lowering together; new bindings author programs directly.
#[allow(clippy::too_many_lines)]
fn compile_magic(facts: &crate::facts::MagicFacts) -> Option<Arc<AbilityProgram>> {
    let effect = match &facts.effect {
        MagicEffect::Program(program) => return Some(Arc::clone(program)),
        MagicEffect::BanishDemonAndUndeadMinionsAtLocationWithinTwoSteps => {
            let subtype =
                |name| Some(crate::ability::SubtypeName::new(name).expect("short subtype name"));
            return Some(ability_with_selection(
                Some(SelectionSpec::Location {
                    or_near: None,
                    relation: SpatialRelation::Measured(2),
                }),
                [Effect::Banish {
                    recipients: UnitSet::Query(UnitCohort {
                        untapped: false,
                        area: UnitArea::Location,
                        kind: Some(super::UnitKind::Minion),
                        controller: ControllerRelation::Any,
                        relation: None,
                        exclude_source: false,
                        exclude_caster: false,
                        subtype: subtype("Demon"),
                        or_subtype: subtype("Undead"),
                        legacy_subtype_flags: true,
                        without_keyword: None,
                        disabled: false,
                    }),
                }],
            ));
        }
        MagicEffect::KillMortalMinionsAtLocationWithinTwoSteps => {
            return Some(ability_with_selection(
                Some(SelectionSpec::Location {
                    or_near: None,
                    relation: SpatialRelation::Measured(2),
                }),
                [Effect::Destroy {
                    recipients: UnitSet::Query(UnitCohort {
                        untapped: false,
                        area: UnitArea::Location,
                        kind: Some(super::UnitKind::Minion),
                        controller: ControllerRelation::Any,
                        relation: None,
                        exclude_source: false,
                        exclude_caster: false,
                        subtype: Some(
                            crate::ability::SubtypeName::new("Mortal").expect("short subtype name"),
                        ),
                        or_subtype: None,
                        legacy_subtype_flags: true,
                        without_keyword: None,
                        disabled: false,
                    }),
                }],
            ));
        }
        MagicEffect::KillTargetMinion => {
            return Some(ability_with_selection(
                Some(SelectionSpec::Unit {
                    controller: None,
                    kind: Some(super::UnitKind::Minion),
                    relation: SpatialRelation::Anywhere,
                    power: None,
                    exclude_source: false,
                    disabled: false,
                    or_immobile: false,
                    subtype: None,
                }),
                [Effect::Destroy {
                    recipients: UnitSet::Target,
                }],
            ));
        }
        MagicEffect::SummonTokenToAlliedMinionThenDrawSpell(token) => {
            return Some(ability([
                Effect::ChooseUnit(UnitChoiceSpec {
                    kind: Some(super::UnitKind::Minion),
                    relation: SpatialRelation::Anywhere,
                    from: crate::ability::ChoiceAnchor::Source,
                    allied_only: true,
                    or_disabled_enemy: false,
                    ordinary: false,
                    targets: false,
                    only: None,
                    exclude_source: false,
                    optional: false,
                    subtype: None,
                }),
                Effect::SummonToken {
                    token: token.clone(),
                    count: 1,
                    destination: TokenDestination::Chosen,
                    controller: crate::ability::PlayerRef::Controller,
                },
                Effect::Draw {
                    zone: DeckZone::Spellbook,
                    count: 1,
                    from: crate::ability::DeckEnd::Top,
                },
            ]));
        }
        MagicEffect::GrantChargeToAllyThisTurn => {
            return Some(ally_grant(TemporaryModifierKind::Charge, 1, None, false));
        }
        MagicEffect::GrantFirstStrikeToAllyThisTurn => {
            return Some(ally_grant(
                TemporaryModifierKind::FirstStrike,
                1,
                None,
                false,
            ));
        }
        MagicEffect::GrantMovementOneToAllyThisTurnThenDrawSpell => {
            return Some(ally_grant(TemporaryModifierKind::Movement, 1, None, true));
        }
        MagicEffect::GrantPowerTwoToAllyThisTurn => {
            return Some(ally_grant(TemporaryModifierKind::Power, 2, None, false));
        }
        MagicEffect::GrantPowerTwoToAllyThisTurnThenDrawSpell => {
            return Some(ally_grant(
                TemporaryModifierKind::Power,
                2,
                Some(super::UnitKind::Minion),
                true,
            ));
        }
        MagicEffect::DamageTargetUnit {
            amount,
            target_nearby,
            untap_target_minion_after_damage,
        } => {
            let damage = Effect::Damage {
                recipients: UnitSet::Target,
                amount: Quantity::Fixed(u16::from(*amount)),
                disables: None,
            };
            let selection = Some(SelectionSpec::Unit {
                controller: None,
                kind: (*untap_target_minion_after_damage).then_some(super::UnitKind::Minion),
                relation: if *target_nearby {
                    SpatialRelation::Nearby
                } else {
                    SpatialRelation::Anywhere
                },
                power: None,
                exclude_source: false,
                disabled: false,
                or_immobile: false,
                subtype: None,
            });
            return Some(if *untap_target_minion_after_damage {
                ability_with_selection(
                    selection,
                    [
                        damage,
                        Effect::Untap {
                            recipients: UnitSet::Target,
                        },
                    ],
                )
            } else {
                ability_with_selection(selection, [damage])
            });
        }
        MagicEffect::GrantStealthToTargetMinion => {
            return Some(ability_with_selection(
                Some(SelectionSpec::Unit {
                    controller: None,
                    kind: Some(super::UnitKind::Minion),
                    relation: SpatialRelation::Anywhere,
                    power: None,
                    exclude_source: false,
                    disabled: false,
                    or_immobile: false,
                    subtype: None,
                }),
                [Effect::GiveStealth {
                    recipients: UnitSet::Target,
                }],
            ));
        }
        MagicEffect::GrantStealthToAlliedMinionsThenDrawSpell => {
            return Some(ability([
                Effect::GiveStealth {
                    recipients: UnitSet::Query(UnitCohort {
                        untapped: false,
                        area: UnitArea::Realm { region: None },
                        kind: Some(super::UnitKind::Minion),
                        controller: ControllerRelation::Allied,
                        relation: None,
                        exclude_source: false,
                        exclude_caster: false,
                        subtype: None,
                        or_subtype: None,
                        legacy_subtype_flags: false,
                        without_keyword: None,
                        disabled: false,
                    }),
                },
                Effect::Draw {
                    zone: DeckZone::Spellbook,
                    count: 1,
                    from: crate::ability::DeckEnd::Top,
                },
            ]));
        }
        MagicEffect::TapTargetMinion => {
            return Some(ability_with_selection(
                Some(SelectionSpec::Unit {
                    controller: None,
                    kind: Some(super::UnitKind::Minion),
                    relation: SpatialRelation::Anywhere,
                    power: None,
                    exclude_source: false,
                    disabled: false,
                    or_immobile: false,
                    subtype: None,
                }),
                [Effect::Tap {
                    recipients: UnitSet::Target,
                }],
            ));
        }
        MagicEffect::SubmergeTargetMinion => {
            return Some(ability_with_selection(
                // The card behind it also names artifacts.
                Some(SelectionSpec::MinionOrArtifact {
                    relation: SpatialRelation::Anywhere,
                    disabled: false,
                }),
                [Effect::Submerge {
                    recipients: CardSet::Target(TargetWord::Target),
                }],
            ));
        }
        MagicEffect::UntapTargetMinion => {
            return Some(ability_with_selection(
                Some(SelectionSpec::Unit {
                    controller: None,
                    kind: Some(super::UnitKind::Minion),
                    relation: SpatialRelation::Anywhere,
                    power: None,
                    exclude_source: false,
                    disabled: false,
                    or_immobile: false,
                    subtype: None,
                }),
                [Effect::Untap {
                    recipients: UnitSet::Target,
                }],
            ));
        }
        MagicEffect::DisableTargetNearbyMinionUntilNextTurn => {
            return Some(ability_with_selection(
                Some(SelectionSpec::Unit {
                    controller: None,
                    kind: Some(super::UnitKind::Minion),
                    relation: SpatialRelation::Nearby,
                    power: None,
                    exclude_source: false,
                    disabled: false,
                    or_immobile: false,
                    subtype: None,
                }),
                [Effect::Disable {
                    recipients: UnitSet::Target,
                    duration: EffectDuration::UntilYourNextTurn,
                    swallows: false,
                }],
            ));
        }
        MagicEffect::DrawSites(count) => Effect::Draw {
            zone: DeckZone::Atlas,
            count: *count,
            from: crate::ability::DeckEnd::Top,
        },
        MagicEffect::HealController(amount) => Effect::Heal {
            who: crate::ability::PlayerRef::Controller,
            amount: u16::from(*amount),
        },
        MagicEffect::DrawSpells(count) => Effect::Draw {
            zone: DeckZone::Spellbook,
            count: *count,
            from: crate::ability::DeckEnd::Top,
        },
        MagicEffect::DamageEachAbovegroundMinionOne => Effect::Damage {
            recipients: UnitSet::Query(UnitCohort {
                untapped: false,
                area: UnitArea::Realm {
                    region: Some(super::Region::Surface),
                },
                kind: Some(super::UnitKind::Minion),
                controller: ControllerRelation::Any,
                relation: None,
                exclude_source: false,
                exclude_caster: false,
                subtype: None,
                or_subtype: None,
                legacy_subtype_flags: false,
                without_keyword: None,
                disabled: false,
            }),
            amount: Quantity::Fixed(1),
            disables: None,
        },
        MagicEffect::DamageEachUnitAtLocationWithinTwoSteps(amount) => Effect::Damage {
            recipients: UnitSet::Query(UnitCohort {
                untapped: false,
                area: UnitArea::Location,
                kind: None,
                controller: ControllerRelation::Any,
                relation: None,
                exclude_source: false,
                exclude_caster: false,
                subtype: None,
                or_subtype: None,
                legacy_subtype_flags: false,
                without_keyword: None,
                disabled: false,
            }),
            amount: Quantity::Fixed(u16::from(*amount)),
            disables: None,
        },
        _ => return None,
    };
    let selection = match &facts.effect {
        MagicEffect::DamageEachUnitAtLocationWithinTwoSteps(_) => Some(SelectionSpec::Location {
            or_near: None,
            relation: SpatialRelation::Measured(2),
        }),
        _ => None,
    };
    Some(ability_with_selection(selection, [effect]))
}

/// An older end-of-turn life or damage fact is one trigger; admission refuses two on one card.
fn compile_end_of_turn(facts: &MinionFacts) -> Option<Arc<AbilityProgram>> {
    let effect = if let Some(amount) = facts.at_end_of_controller_turn_controller_gains_life {
        Effect::Heal {
            who: crate::ability::PlayerRef::Controller,
            amount: u16::from(amount),
        }
    } else if let Some(amount) = facts.at_end_of_controller_turn_controller_loses_life {
        Effect::LoseLife {
            who: crate::ability::PlayerSet::Controller,
            amount: Quantity::Fixed(u16::from(amount)),
        }
    } else {
        Effect::Damage {
            recipients: UnitSet::Query(UnitCohort {
                area: UnitArea::Source,
                kind: None,
                controller: ControllerRelation::Any,
                relation: None,
                exclude_source: true,
                exclude_caster: false,
                subtype: None,
                or_subtype: None,
                without_keyword: None,
                disabled: false,
                untapped: false,
                legacy_subtype_flags: false,
            }),
            amount: Quantity::Fixed(u16::from(
                facts.at_end_of_controller_turn_damage_each_other_unit_here?,
            )),
            disables: None,
        }
    };
    Some(Arc::new(AbilityProgram {
        selection: None,
        optional_selection: false,
        effects: Box::new([effect]),
    }))
}

fn compile_minion_activation(facts: &MinionFacts) -> Option<Arc<AbilityProgram>> {
    if let Some(ability) = &facts.activated_program {
        return Some(Arc::clone(&ability.program));
    }
    facts.tap_to_damage_each_unit_at_adjacent_location.then(|| {
        ability_with_selection(
            Some(SelectionSpec::Location {
                or_near: None,
                relation: SpatialRelation::Adjacent,
            }),
            [Effect::Damage {
                recipients: UnitSet::Query(UnitCohort {
                    untapped: false,
                    area: UnitArea::Location,
                    kind: None,
                    controller: ControllerRelation::Any,
                    relation: None,
                    exclude_source: false,
                    exclude_caster: false,
                    subtype: None,
                    or_subtype: None,
                    legacy_subtype_flags: false,
                    without_keyword: None,
                    disabled: false,
                }),
                amount: Quantity::Fixed(2),
                disables: None,
            }],
        )
    })
}

pub(super) fn genesis_clause_count(facts: &MinionFacts) -> usize {
    usize::from(facts.genesis_program.is_some())
        + usize::from(facts.genesis_damage_each_other_unit_here)
        + usize::from(facts.genesis_disable_self_until_damaged)
        + usize::from(facts.genesis_draw_site)
        + usize::from(facts.genesis_draw_spells.is_some())
        + usize::from(facts.genesis_each_player_controlled_by_previous_player_next_turn)
        + usize::from(facts.genesis_gain_control_of_tapped_minions_here_until_this_leaves)
        + usize::from(facts.genesis_heal_controller)
        + usize::from(facts.genesis_lose_controller_life)
        + usize::from(facts.genesis_may_damage_target_adjacent_unit)
        + usize::from(facts.genesis_strike_each_enemy_here)
        + usize::from(facts.genesis_untap_adjacent_allies)
}

fn compile_genesis(facts: &MinionFacts) -> Option<Arc<AbilityProgram>> {
    if let Some(program) = &facts.genesis_program {
        return Some(Arc::clone(program));
    }
    if genesis_clause_count(facts) != 1 {
        return None;
    }
    if facts.genesis_draw_site {
        return Some(ability([Effect::Draw {
            zone: DeckZone::Atlas,
            count: 1,
            from: crate::ability::DeckEnd::Top,
        }]));
    }
    if let Some(count) = facts.genesis_draw_spells {
        return Some(ability([Effect::Draw {
            zone: DeckZone::Spellbook,
            count,
            from: crate::ability::DeckEnd::Top,
        }]));
    }
    if facts.genesis_damage_each_other_unit_here {
        return Some(ability([Effect::Damage {
            recipients: UnitSet::Query(UnitCohort {
                untapped: false,
                area: UnitArea::Source,
                kind: None,
                controller: ControllerRelation::Any,
                relation: None,
                exclude_source: true,
                exclude_caster: false,
                subtype: None,
                or_subtype: None,
                legacy_subtype_flags: false,
                without_keyword: None,
                disabled: false,
            }),
            amount: Quantity::Fixed(1),
            disables: None,
        }]));
    }
    if facts.genesis_may_damage_target_adjacent_unit {
        return Some(ability_with_options(
            Some(SelectionSpec::Unit {
                controller: None,
                kind: None,
                relation: SpatialRelation::Adjacent,
                power: None,
                exclude_source: false,
                disabled: false,
                or_immobile: false,
                subtype: None,
            }),
            true,
            [Effect::Damage {
                recipients: UnitSet::Target,
                amount: Quantity::Fixed(2),
                disables: None,
            }],
        ));
    }
    if facts.genesis_untap_adjacent_allies {
        return Some(ability([
            Effect::ChooseUnit(UnitChoiceSpec {
                only: None,
                kind: None,
                relation: SpatialRelation::Adjacent,
                from: crate::ability::ChoiceAnchor::Source,
                exclude_source: false,
                allied_only: true,
                or_disabled_enemy: false,
                ordinary: false,
                targets: false,
                optional: false,
                subtype: None,
            }),
            Effect::Untap {
                recipients: UnitSet::Chosen,
            },
        ]));
    }
    None
}

/// Lowers a Deathrite whose clauses all have shared operations, in printed resolution order.
/// A body with any other clause stays legacy as a whole.
fn compile_deathrite(facts: &MinionFacts) -> Option<Arc<AbilityProgram>> {
    if let Some(program) = &facts.deathrite_program {
        return Some(Arc::clone(program));
    }
    let damage = facts
        .deathrite_damage_each_unit_here
        .map(|amount| Effect::Damage {
            recipients: UnitSet::Query(UnitCohort {
                untapped: false,
                area: UnitArea::Source,
                kind: None,
                controller: ControllerRelation::Any,
                relation: None,
                exclude_source: true,
                exclude_caster: false,
                subtype: None,
                or_subtype: None,
                legacy_subtype_flags: false,
                without_keyword: None,
                disabled: false,
            }),
            amount: Quantity::Fixed(u16::from(amount)),
            disables: None,
        });
    let draw = |enabled: bool, zone| {
        enabled.then_some(Effect::Draw {
            zone,
            count: 1,
            from: crate::ability::DeckEnd::Top,
        })
    };
    let mill = |enabled: bool, zone| {
        enabled.then_some(Effect::Mill {
            who: PlayerRef::Controller,
            zone,
            count: 1,
        })
    };
    let effects = [
        damage,
        facts.deathrite_heal.map(|amount| Effect::Heal {
            who: PlayerRef::Controller,
            amount: u16::from(amount),
        }),
        facts
            .deathrite_lose_life_per_nearby_site_controlled
            .then_some(Effect::LoseLife {
                who: PlayerSet::Each,
                amount: Quantity::Sites {
                    sites: SiteDestinationQuery {
                        adjacent_to: None,
                        area: SiteDestinationArea::NearSource,
                        controller: ControllerRelation::Allied,
                    },
                },
            }),
        draw(facts.deathrite_draw_site, DeckZone::Atlas),
        draw(facts.deathrite_draw_spells, DeckZone::Spellbook),
        mill(facts.deathrite_mill_sites, DeckZone::Atlas),
        mill(facts.deathrite_mill_spells, DeckZone::Spellbook),
    ]
    .into_iter()
    .flatten()
    .collect::<Box<[_]>>();
    (!effects.is_empty()).then(|| {
        Arc::new(AbilityProgram {
            selection: None,
            optional_selection: false,
            effects,
        })
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        CompiledAbilities, Effect, SelectionSpec, SpatialRelation, UnitChoiceSpec, UnitSet,
    };
    use crate::facts::parse_card_definition;
    use crate::game::UnitKind;

    #[test]
    fn authored_program_reuses_the_validated_allocation() {
        let facts = magic(&json!({"effectProgram": {"effects": [
            {"op": "draw-card"},
            {"op": "choose-unit", "relation": "anywhere", "alliedOnly": true},
            {"op": "grant", "duration": "this-turn", "recipients": "chosen", "modifier": "movement", "amount": 1}
        ]}}));
        let compiled = CompiledAbilities::from_facts(&facts);
        let crate::facts::CardFacts::Magic(facts) = facts else {
            panic!("Magic")
        };
        let crate::facts::MagicEffect::Program(program) = facts.effect else {
            panic!("program")
        };
        assert!(std::sync::Arc::ptr_eq(
            &program,
            compiled.magic.as_ref().unwrap()
        ));
    }

    fn minion(extra: &serde_json::Value) -> crate::facts::CardFacts {
        let mut value = json!({
            "attack": 1,
            "cardType": "minion",
            "defense": 1,
            "manaCost": 1,
            "thresholds": {"air": 0, "earth": 0, "fire": 0, "water": 0}
        });
        value
            .as_object_mut()
            .expect("minion object")
            .extend(extra.as_object().expect("extra object").clone());
        parse_card_definition("test-minion", &value).expect("valid synthetic minion")
    }

    fn magic(extra: &serde_json::Value) -> crate::facts::CardFacts {
        let mut value = json!({
            "cardType": "magic",
            "manaCost": 1,
            "thresholds": {"air": 0, "earth": 0, "fire": 0, "water": 0}
        });
        value
            .as_object_mut()
            .expect("magic object")
            .extend(extra.as_object().expect("extra object").clone());
        parse_card_definition("test-magic", &value).expect("valid synthetic magic")
    }

    #[test]
    fn mixed_genesis_stays_legacy_as_a_whole() {
        let facts = minion(&json!({
            "genesisDamageEachOtherUnitHere": 1,
            "genesisDrawSite": true
        }));
        let compiled = CompiledAbilities::from_facts(&facts);
        assert_eq!(compiled.genesis, None);
    }

    #[test]
    fn targeted_magic_preserves_damage_then_untap_order() {
        let facts = parse_card_definition(
            "test-magic",
            &json!({
                "cardType": "magic",
                "damageTargetUnit": 2,
                "manaCost": 1,
                "thresholds": {"air": 0, "earth": 0, "fire": 0, "water": 0},
                "untapTargetMinionAfterDamage": true
            }),
        )
        .expect("valid synthetic magic");
        let compiled = CompiledAbilities::from_facts(&facts);
        let magic = compiled.magic.expect("compiled magic");
        assert_eq!(
            magic.effects.as_ref(),
            &[
                Effect::Damage {
                    recipients: UnitSet::Target,
                    amount: crate::ability::Quantity::Fixed(2),
                    disables: None,
                },
                Effect::Untap {
                    recipients: UnitSet::Target
                }
            ]
        );
        assert_eq!(
            magic.selection,
            Some(SelectionSpec::Unit {
                controller: None,
                kind: Some(UnitKind::Minion),
                relation: SpatialRelation::Anywhere,
                power: None,
                exclude_source: false,
                disabled: false,
                or_immobile: false,
                subtype: None,
            })
        );
    }

    #[test]
    fn selection_lowering_tracks_source_ranges_and_kinds() {
        let nearby_target = CompiledAbilities::from_facts(&magic(&json!({
            "damageTargetUnit": 2,
            "targetNearby": true,
            "untapTargetMinionAfterDamage": true
        })))
        .magic
        .expect("compiled nearby target");
        assert_eq!(
            nearby_target.selection,
            Some(SelectionSpec::Unit {
                controller: None,
                kind: Some(UnitKind::Minion),
                relation: SpatialRelation::Nearby,
                power: None,
                exclude_source: false,
                disabled: false,
                or_immobile: false,
                subtype: None,
            })
        );

        let location = CompiledAbilities::from_facts(&magic(&json!({
            "damageEachUnitAtLocationWithinTwoSteps": 2
        })))
        .magic
        .expect("compiled location target");
        assert_eq!(
            location.selection,
            Some(SelectionSpec::Location {
                or_near: None,
                relation: SpatialRelation::Measured(2),
            })
        );

        let artifact = {
            let facts = parse_card_definition(
                "test-artifact",
                &json!({
                    "cardType": "artifact",
                    "manaCost": 1,
                    "tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps": 3,
                    "thresholds": {"air": 0, "earth": 0, "fire": 0, "water": 0}
                }),
            )
            .expect("valid synthetic artifact");
            CompiledAbilities::from_facts(&facts)
                .activated
                .expect("compiled artifact")
        };
        assert_eq!(
            artifact.selection,
            Some(SelectionSpec::Unit {
                controller: None,
                kind: None,
                relation: SpatialRelation::Measured(2),
                power: None,
                exclude_source: false,
                disabled: false,
                or_immobile: false,
                subtype: None,
            })
        );

        let minion = {
            let facts = minion(&json!({
                "tapToDamageEachUnitAtAdjacentLocation": 2
            }));
            CompiledAbilities::from_facts(&facts)
                .activated
                .expect("compiled minion activation")
        };
        assert_eq!(
            minion.selection,
            Some(SelectionSpec::Location {
                or_near: None,
                relation: SpatialRelation::Adjacent,
            })
        );
    }

    #[test]
    fn area_draw_and_genesis_entries_have_no_selection_spec() {
        let area = CompiledAbilities::from_facts(&magic(&json!({
            "damageEachAbovegroundMinion": 1
        })))
        .magic
        .expect("compiled area damage");
        assert_eq!(area.selection, None);

        let draw = CompiledAbilities::from_facts(&magic(&json!({
            "drawSites": 1
        })))
        .magic
        .expect("compiled draw");
        assert_eq!(draw.selection, None);

        let genesis = CompiledAbilities::from_facts(&minion(&json!({
            "genesisDamageEachOtherUnitHere": 1
        })))
        .genesis
        .expect("compiled genesis");
        assert_eq!(genesis.selection, None);
    }

    #[test]
    fn optional_genesis_damage_lowers_to_adjacent_target_selection() {
        let genesis = CompiledAbilities::from_facts(&minion(&json!({
            "genesisMayDamageTargetAdjacentUnit": 2
        })))
        .genesis
        .expect("compiled genesis");
        assert!(genesis.optional_selection);
        assert_eq!(
            genesis.selection,
            Some(SelectionSpec::Unit {
                controller: None,
                kind: None,
                relation: SpatialRelation::Adjacent,
                power: None,
                exclude_source: false,
                disabled: false,
                or_immobile: false,
                subtype: None,
            })
        );
        assert_eq!(
            genesis.effects.as_ref(),
            &[Effect::Damage {
                recipients: UnitSet::Target,
                amount: crate::ability::Quantity::Fixed(2),
                disables: None,
            }]
        );
    }

    #[test]
    fn genesis_untap_lowers_to_choice_then_untap() {
        let genesis = CompiledAbilities::from_facts(&minion(&json!({
            "genesisUntapAdjacentAllies": true
        })))
        .genesis
        .expect("compiled genesis");
        assert!(!genesis.optional_selection);
        assert_eq!(genesis.selection, None);
        assert_eq!(
            genesis.effects.as_ref(),
            &[
                Effect::ChooseUnit(UnitChoiceSpec {
                    only: None,
                    kind: None,
                    relation: SpatialRelation::Adjacent,
                    from: crate::ability::ChoiceAnchor::Source,
                    exclude_source: false,
                    allied_only: true,
                    or_disabled_enemy: false,
                    ordinary: false,
                    targets: false,
                    optional: false,
                    subtype: None,
                }),
                Effect::Untap {
                    recipients: UnitSet::Chosen,
                },
            ]
        );
    }
}
