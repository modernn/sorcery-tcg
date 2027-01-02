//! Typed, ordered ability programs supplied by card data.

use serde::{Deserialize, Serialize};

use crate::action::DeckZone;

/// An ordered ability program.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", try_from = "serde_json::Value")]
pub struct AbilityProgram {
    /// The declared target, if this program has one.
    #[serde(default)]
    pub selection: Option<SelectionSpec>,
    /// Whether the declared target may be omitted.
    #[serde(default)]
    pub optional_selection: bool,
    /// Effects are executed in this exact order.
    pub effects: Box<[Effect]>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProgramSpelling {
    #[serde(default)]
    selection: Option<SelectionSpec>,
    #[serde(default)]
    optional_selection: bool,
    effects: Box<[Effect]>,
}

impl TryFrom<serde_json::Value> for AbilityProgram {
    type Error = String;

    /// Derived readers also take a word as an object (`{"nearby": null}`) and an object as a
    /// list, so a program must be spelled the way it would be written back.
    fn try_from(value: serde_json::Value) -> Result<Self, String> {
        let spelling: ProgramSpelling =
            serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
        let program = Self {
            selection: spelling.selection,
            optional_selection: spelling.optional_selection,
            effects: spelling.effects,
        };
        let written = serde_json::to_value(&program).map_err(|error| error.to_string())?;
        require_same_spelling(&value, Some(&written), "program")?;
        Ok(program)
    }
}

/// Refuses any part whose spelling differs from the one written back. The readers refuse unknown
/// fields, so a part that is not written back is a field holding its default: null or a plain
/// word, never that word wrapped in an object or list.
fn require_same_spelling(
    given: &serde_json::Value,
    written: Option<&serde_json::Value>,
    path: &str,
) -> Result<(), String> {
    use serde_json::Value;
    match (given, written) {
        (Value::Object(given), Some(Value::Object(written))) => {
            given.iter().try_for_each(|(key, part)| {
                require_same_spelling(part, written.get(key), &format!("{path}.{key}"))
            })
        }
        (Value::Array(given), Some(Value::Array(written))) => {
            given.iter().enumerate().try_for_each(|(index, part)| {
                require_same_spelling(part, written.get(index), &format!("{path}[{index}]"))
            })
        }
        (Value::Array(_) | Value::Object(_), None) => {
            Err(format!("{path} has an unsupported spelling"))
        }
        (_, None) => Ok(()),
        (given, Some(written)) if given == written => Ok(()),
        _ => Err(format!("{path} has an unsupported spelling")),
    }
}

impl AbilityProgram {
    /// Validates structural constraints shared by all ability entries.
    ///
    /// # Errors
    /// Returns the invalid operation or unsupported selector/grant constraint.
    #[expect(
        clippy::too_many_lines,
        reason = "one ordered validation dispatch tracks preceding choices"
    )]
    pub fn validate(&self) -> Result<(), String> {
        self.validate_paid_with(None)
    }

    /// As [`Self::validate`], for an ability whose cost banishes dead cards of `banished`.
    ///
    /// # Errors
    ///
    /// Returns a description of the first invalid operation.
    pub fn validate_paid_with(
        &self,
        banished: Option<crate::facts::Element>,
    ) -> Result<(), String> {
        if self.effects.is_empty() || self.effects.len() > 64 {
            return Err("effects must contain 1-64 operations".to_owned());
        }
        if self.optional_selection && self.selection.is_none() {
            return Err("optionalSelection requires selection".to_owned());
        }
        if let Some(selection) = self.selection {
            // Only a declared unit target may reach through a body of water.
            if !selection.reaches_through_water()
                && !matches!(
                    selection,
                    SelectionSpec::Site {
                        relation: SpatialRelation::SourceBodyOfWater,
                        ..
                    }
                )
            {
                validate_relation(selection.relation())?;
            }
            if let SelectionSpec::Unit {
                kind,
                power: Some(_),
                ..
            } = selection
                && kind != Some(UnitKind::Minion)
            {
                return Err("selection.power requires unitKind minion".to_owned());
            }
            if let SelectionSpec::Unit {
                kind,
                disabled: true,
                ..
            } = selection
                && kind != Some(UnitKind::Minion)
            {
                return Err("selection.disabled requires unitKind minion".to_owned());
            }
            if let SelectionSpec::Unit {
                kind,
                subtype: Some(_),
                ..
            } = selection
                && kind != Some(UnitKind::Minion)
            {
                return Err("selection.subtype requires unitKind minion".to_owned());
            }
            if let SelectionSpec::Unit {
                disabled: false,
                or_immobile: true,
                ..
            } = selection
            {
                return Err("selection.orImmobile requires disabled".to_owned());
            }
            if selection.relation() == SpatialRelation::BorderingSites
                && !matches!(selection, SelectionSpec::Location { .. })
            {
                return Err("bordering-sites is only for a declared location".to_owned());
            }
            if let SelectionSpec::Location {
                relation,
                or_near: Some(filter),
            } = selection
                && (relation != SpatialRelation::Nearby
                    || filter.kind != UnitKind::Minion
                    || filter.controller != ControllerRelation::Allied)
            {
                return Err("orNear requires nearby and an allied minion filter".to_owned());
            }
        }

        if self
            .cohorts()
            .any(|cohort| cohort.exclude_caster && cohort.exclude_source)
        {
            return Err("excludeCaster cannot combine with excludeSource".to_owned());
        }

        let mut previous_choice = None;
        let mut location_chosen = false;
        let mut direction_chosen = false;
        let mut impact_known = false;
        let mut bound_sets = std::collections::BTreeMap::new();
        for (index, effect) in self.effects.iter().enumerate() {
            let path = format!("effects[{index}]");
            check_site_queries(QueryOperation::Effect(effect))?;
            if !impact_known && Self::queries(effect).any(|query| query.area == UnitArea::Impact) {
                return Err(format!(
                    "{path} query impact requires the last projectile not to pierce"
                ));
            }
            // The source is only known to be in the realm when the program starts: any
            // earlier operation, or a pause for a choice, may end with it gone, and then it
            // has no footprint to count sites around.
            if index > 0
                && let Effect::Damage {
                    amount: Quantity::Sites { sites },
                    ..
                }
                | Effect::LoseLife {
                    amount: Quantity::Sites { sites },
                    ..
                } = effect
                && sites.area == SiteDestinationArea::NearSource
            {
                return Err(format!(
                    "{path}.amount can count near-source sites only in the first operation"
                ));
            }
            if let Effect::Damage {
                amount: Quantity::Banished { banished_threshold },
                ..
            }
            | Effect::LoseLife {
                amount: Quantity::Banished { banished_threshold },
                ..
            }
            | Effect::Projectile {
                amount: Some(ProjectileAmount::Each(Quantity::Banished { banished_threshold })),
                ..
            } = effect
                && banished != Some(*banished_threshold)
            {
                return Err(format!(
                    "{path}.amount reads cards that the cost does not banish"
                ));
            }
            match effect {
                Effect::WardSourceSite {} => {}
                Effect::DamageSourceSite { amount: 0 | 101.. } => {
                    return Err(format!("{path}.amount must be 1-100"));
                }
                Effect::RaiseCostsNextTurn { amount: 0 | 21.. } => {
                    return Err(format!("{path}.amount must be 1-20"));
                }
                Effect::DamageSourceSite { .. } | Effect::RaiseCostsNextTurn { .. } => {}
                Effect::ProvideAffinity { elements } => {
                    if !(1..=8).contains(&elements.len()) {
                        return Err(format!("{path}.elements must list 1-8 elements"));
                    }
                }
                Effect::Damage {
                    recipients,
                    amount,
                    disables,
                } => {
                    validate_disabling(*disables, &path)?;
                    match *amount {
                        Quantity::Fixed(amount) => validate_amount(amount, &path, "damage")?,
                        Quantity::Count { count } => self.validate_recipients(
                            UnitSet::Query(count),
                            previous_choice,
                            &bound_sets,
                            &format!("{path}.amount"),
                        )?,
                        Quantity::Sites { .. } | Quantity::Banished { .. } => {}
                    }
                    self.validate_recipients(*recipients, previous_choice, &bound_sets, &path)?;
                }
                Effect::Untap { recipients } => {
                    self.validate_recipients(*recipients, previous_choice, &bound_sets, &path)?;
                }
                Effect::Tap { recipients } | Effect::SkipNextUntap { recipients } => {
                    self.validate_recipients(*recipients, previous_choice, &bound_sets, &path)?;
                    // An Avatar can be tapped like any unit.
                    if !matches!(effect, Effect::Tap { .. })
                        && !minion_only(*recipients, self.selection, previous_choice, &bound_sets)
                    {
                        return Err(format!(
                            "{path}.recipients requires a minion-only recipient"
                        ));
                    }
                    // A target's Ward answers the targeting; how a chosen minion's answers is not settled.
                    if matches!(effect, Effect::SkipNextUntap { .. })
                        && !matches!(
                            recipients,
                            UnitSet::Query(_) | UnitSet::Bound(_) | UnitSet::Target
                        )
                    {
                        return Err(format!(
                            "{path}.recipients must be a group for a skipped untap"
                        ));
                    }
                }
                Effect::LoseLife { amount, .. } => match *amount {
                    Quantity::Fixed(amount) => validate_amount(amount, &path, "amount")?,
                    Quantity::Sites { .. } | Quantity::Banished { .. } => {}
                    // Units are counted from the source controller's side only.
                    Quantity::Count { .. } => {
                        return Err(format!("{path}.amount cannot count units for life loss"));
                    }
                },
                Effect::Heal { amount, .. } => validate_amount(*amount, &path, "amount")?,
                Effect::HealUnits { recipients, amount } => {
                    if *recipients == UnitSet::Target {
                        return Err(format!(
                            "{path}.recipients must not be the target: targeted healing is not built"
                        ));
                    }
                    let source = *recipients == UnitSet::Source;
                    if !source {
                        self.validate_recipients(*recipients, previous_choice, &bound_sets, &path)?;
                    }
                    match amount {
                        HealAmount::Fixed(amount) => validate_amount(*amount, &path, "amount")?,
                        HealAmount::BodyOfWater { .. } => {}
                        HealAmount::Damage { .. } => {
                            if !source
                                && !minion_only(
                                    *recipients,
                                    self.selection,
                                    previous_choice,
                                    &bound_sets,
                                )
                            {
                                return Err(format!(
                                    "{path}.amount damage requires recipients that are minions"
                                ));
                            }
                        }
                    }
                }
                Effect::Mill { count, .. } => {
                    if *count == 0 || *count > 32 {
                        return Err(format!("{path}.count must be 1-32"));
                    }
                }
                Effect::Banish { recipients } | Effect::Destroy { recipients } => {
                    self.validate_recipients(*recipients, previous_choice, &bound_sets, &path)?;
                    if !minion_only(*recipients, self.selection, previous_choice, &bound_sets) {
                        return Err(format!(
                            "{path}.recipients requires a minion-only recipient"
                        ));
                    }
                }
                Effect::ChooseDirection {
                    another,
                    sideways,
                    lengthways,
                } => {
                    if *lengthways && (*another || *sideways) {
                        return Err(format!("{path}.lengthways must stand alone"));
                    }
                    if *another && *sideways {
                        return Err(format!("{path} cannot be both another and sideways"));
                    }
                    if *another && !direction_chosen {
                        return Err(format!(
                            "{path}.another requires an earlier choose-direction"
                        ));
                    }
                    direction_chosen = true;
                }
                Effect::Projectile {
                    amount,
                    piercing,
                    optional_damage,
                    range,
                    element,
                } => {
                    if *range == Some(0) {
                        return Err(format!("{path}.range must be 1-255"));
                    }
                    if !direction_chosen {
                        return Err(format!("{path} requires a preceding choose-direction"));
                    }
                    if *optional_damage && !piercing {
                        return Err(format!("{path}.optionalDamage requires piercing"));
                    }
                    let Some(amount) = amount else {
                        if *piercing || element.is_some() {
                            return Err(format!(
                                "{path}.amount is required when piercing or named"
                            ));
                        }
                        let hauls = matches!(
                            self.effects.get(index + 1),
                            Some(Effect::Special {
                                what: Special::HaulHit
                            })
                        );
                        if !hauls
                            && !self.effects[index + 1..]
                                .iter()
                                .take_while(|later| !matches!(later, Effect::Projectile { .. }))
                                .any(|later| {
                                    matches!(
                                        later,
                                        Effect::DamageGrid {
                                            anchor: GridAnchor::Impact,
                                            ..
                                        }
                                    )
                                })
                        {
                            return Err(format!(
                                "{path}.amount can be omitted only before a damage-grid at its impact"
                            ));
                        }
                        impact_known = true;
                        continue;
                    };
                    impact_known = !piercing;
                    match amount {
                        ProjectileAmount::Each(Quantity::Fixed(amount)) => {
                            validate_amount(*amount, &path, "amount")?;
                        }
                        // The check above ties it to a cost that banishes.
                        ProjectileAmount::Each(Quantity::Banished { .. }) => {}
                        ProjectileAmount::Each(_) => {
                            return Err(format!("{path}.amount cannot be counted"));
                        }
                        ProjectileAmount::ByLocation(amounts) => {
                            if !piercing {
                                return Err(format!("{path}.amount by location requires piercing"));
                            }
                            if amounts.is_empty() || amounts.len() > 5 || amounts.contains(&0) {
                                return Err(format!(
                                    "{path}.amount must list 1-5 amounts of 1-255"
                                ));
                            }
                        }
                    }
                }
                Effect::DamageGrid {
                    anchor,
                    squares,
                    disables,
                    at_sites,
                    exclude_caster: _,
                    one_sided,
                } => {
                    validate_disabling(*disables, &path)?;
                    if *at_sites && !matches!(anchor, GridAnchor::ShotOrigin | GridAnchor::Source) {
                        return Err(format!(
                            "{path}.atSites requires the shot-origin or source anchor"
                        ));
                    }
                    match anchor {
                        GridAnchor::Target
                            if !matches!(self.selection, Some(SelectionSpec::Location { .. })) =>
                        {
                            return Err(format!(
                                "{path}.anchor target requires location selection"
                            ));
                        }
                        GridAnchor::ShotOrigin if !direction_chosen => {
                            return Err(format!(
                                "{path}.anchor shot-origin requires a preceding choose-direction"
                            ));
                        }
                        GridAnchor::Impact if !impact_known => {
                            return Err(format!(
                                "{path}.anchor impact requires the last projectile not to pierce"
                            ));
                        }
                        _ => {}
                    }
                    validate_grid(*anchor, squares, *one_sided)
                        .map_err(|error| format!("{path}.squares {error}"))?;
                }
                Effect::Draw { count, .. } => {
                    if *count == 0 || *count > 32 {
                        return Err(format!("{path}.count must be 1-32"));
                    }
                }
                Effect::DrawCard { count } => {
                    if !(1..=32).contains(count) {
                        return Err(format!("{path}.count must be 1-32"));
                    }
                }
                Effect::If { condition, then } => {
                    match *condition {
                        Condition::Exists { query, at_least }
                        | Condition::TotalPower { query, at_least } => {
                            if at_least == 0 {
                                return Err(format!("{path}.condition.atLeast must be positive"));
                            }
                            self.validate_recipients(
                                UnitSet::Query(query),
                                previous_choice,
                                &bound_sets,
                                &format!("{path}.condition"),
                            )?;
                        }
                        Condition::TargetDeclared(_) => {
                            if !self.optional_selection {
                                return Err(format!(
                                    "{path}.condition target-declared requires optionalSelection"
                                ));
                            }
                        }
                        Condition::SiteSacrificed(_) => {
                            if !self.effects[..index].iter().any(|effect| {
                                matches!(
                                    effect,
                                    Effect::SacrificeSite {
                                        site: SacrificedSite::Source
                                    }
                                )
                            }) {
                                return Err(format!(
                                    "{path}.condition site-sacrificed requires an earlier \
                                     sacrifice-site of the source's site"
                                ));
                            }
                        }
                        Condition::SiteChosen(_) => {
                            if !self.effects[..index]
                                .iter()
                                .any(|effect| matches!(effect, Effect::ChooseSite { .. }))
                            {
                                return Err(format!(
                                    "{path}.condition site-chosen requires an earlier choose-site"
                                ));
                            }
                        }
                        Condition::OpponentHoldsMoreCards(_)
                        | Condition::FewerSitesThanOpponent(_)
                        | Condition::SourceCarriesArtifact(_) => {}
                        Condition::SourceSurfaced(_) => {
                            if !self.effects[..index]
                                .iter()
                                .any(|effect| matches!(effect, Effect::Surface { .. }))
                            {
                                return Err(format!(
                                    "{path}.condition source-surfaced requires an earlier surface"
                                ));
                            }
                        }
                    }
                    self.validate_guarded(index, *then, &path)?;
                }
                Effect::Teleport { .. } => {
                    if !minion_only(
                        UnitSet::Target,
                        self.selection,
                        previous_choice,
                        &bound_sets,
                    ) {
                        return Err(format!("{path} requires a minion target"));
                    }
                }
                Effect::May { then } => self.validate_guarded(index, *then, &path)?,
                Effect::Strike {
                    striker,
                    recipients,
                    die,
                } => {
                    if die.is_some_and(|sides| !(2..=20).contains(&sides)) {
                        return Err(format!("{path}.die must have 2-20 sides"));
                    }
                    match striker {
                        Striker::Source => {}
                        Striker::Target => self.validate_recipients(
                            UnitSet::Target,
                            previous_choice,
                            &bound_sets,
                            &format!("{path}.striker"),
                        )?,
                        Striker::Chosen => self.validate_recipients(
                            UnitSet::Chosen,
                            previous_choice,
                            &bound_sets,
                            &format!("{path}.striker"),
                        )?,
                    }
                    if *recipients != UnitSet::Source {
                        self.validate_recipients(*recipients, previous_choice, &bound_sets, &path)?;
                    }
                }
                Effect::Pull {
                    recipients,
                    toward,
                    through: PullRoute::Region,
                } => {
                    self.validate_recipients(*recipients, previous_choice, &bound_sets, &path)?;
                    if *toward == PullToward::Target
                        && !matches!(self.selection, Some(SelectionSpec::Site { .. }))
                    {
                        return Err(format!("{path}.toward target requires site selection"));
                    }
                }
                Effect::Step {
                    recipients,
                    within: StepWithin::BodyOfWater,
                    layer: _,
                } => {
                    if *recipients != UnitSet::Target
                        || !self
                            .selection
                            .is_some_and(SelectionSpec::reaches_through_water)
                    {
                        return Err(format!(
                            "{path} requires a target in the source's body of water"
                        ));
                    }
                }
                Effect::Step {
                    recipients,
                    within: StepWithin::CloserToSource,
                    layer: StepLayer::Same,
                } if *recipients == UnitSet::Target => {
                    self.validate_recipients(*recipients, previous_choice, &bound_sets, &path)?;
                }
                // The source's place is not known to a later step.
                Effect::Step {
                    recipients: UnitSet::Source,
                    within: StepWithin::AdjacentWaterSite,
                    layer: StepLayer::Any,
                } if index + 1 == self.effects.len() => {}
                Effect::Step {
                    recipients,
                    within: StepWithin::OntoTarget,
                    layer: StepLayer::Same,
                } if *recipients == MINIONS_BESIDE_TARGET
                    && matches!(self.selection, Some(SelectionSpec::Site { .. })) => {}
                Effect::Step {
                    recipients,
                    within: StepWithin::AwayFromSource | StepWithin::OntoSource,
                    layer: _,
                } if matches!(recipients, UnitSet::Target | UnitSet::Chosen) => {
                    self.validate_recipients(*recipients, previous_choice, &bound_sets, &path)?;
                }
                Effect::Step {
                    recipients,
                    within: StepWithin::FlyToTarget,
                    layer: StepLayer::Any,
                } if matches!(recipients, UnitSet::Source | UnitSet::Chosen)
                    && (matches!(self.selection, Some(SelectionSpec::Unit { .. }))
                        || (*recipients == UnitSet::Source && previous_choice.is_some())) =>
                {
                    if *recipients == UnitSet::Chosen {
                        self.validate_recipients(*recipients, previous_choice, &bound_sets, &path)?;
                    }
                }
                Effect::Step {
                    recipients,
                    within: StepWithin::Anywhere | StepWithin::AnywhereOrStay,
                    layer: _,
                } if matches!(
                    recipients,
                    UnitSet::Source | UnitSet::Target | UnitSet::Chosen
                ) =>
                {
                    if *recipients == UnitSet::Source {
                        continue;
                    }
                    self.validate_recipients(*recipients, previous_choice, &bound_sets, &path)?;
                }
                Effect::Step { .. } => {
                    return Err(format!("{path} is an unsupported step"));
                }
                Effect::BindUnitSet { id, query } => {
                    if bound_sets.insert(*id, *query).is_some() {
                        return Err(format!("{path}.id duplicates an earlier binding"));
                    }
                    self.validate_recipients(
                        UnitSet::Query(*query),
                        previous_choice,
                        &bound_sets,
                        &path,
                    )?;
                }
                Effect::SummonToken {
                    token,
                    count,
                    destination,
                    ..
                }
                | Effect::ConjureToken {
                    token,
                    count,
                    destination,
                    ..
                } => {
                    if matches!(
                        effect,
                        Effect::ConjureToken {
                            placement: ArtifactTokenPlacement::Carried,
                            ..
                        }
                    ) && !matches!(
                        destination,
                        TokenDestination::Source
                            | TokenDestination::Chosen
                            | TokenDestination::Target
                    ) {
                        return Err(format!(
                            "{path}.carried placement requires a unit destination"
                        ));
                    }
                    if matches!(effect, Effect::ConjureToken { .. })
                        && matches!(
                            destination,
                            TokenDestination::ChooseSite(_) | TokenDestination::EachSite(_)
                        )
                    {
                        return Err(format!("{path}.site destinations require summon-token"));
                    }
                    if let TokenDestination::ChooseSite(query) | TokenDestination::EachSite(query) =
                        destination
                        && query.area == SiteDestinationArea::NearSource
                    {
                        return Err(format!("{path}.destination cannot use near-source sites"));
                    }
                    if matches!(
                        destination,
                        TokenDestination::EachAdjacentToSource
                            | TokenDestination::EachBorderingSource
                    ) {
                        if matches!(effect, Effect::ConjureToken { .. }) {
                            return Err(format!(
                                "{path}.destination each-adjacent-to-source requires summon-token"
                            ));
                        }
                        if *count != 1 {
                            return Err(format!(
                                "{path}.count must be 1 for each-adjacent-to-source"
                            ));
                        }
                        // As for a near-source count: the source is only known to be in
                        // the realm when the program starts.
                        if index > 0 {
                            return Err(format!(
                                "{path}.destination each-adjacent-to-source must be the first operation"
                            ));
                        }
                    }
                    if *destination == TokenDestination::InsteadOfTarget
                        && !(matches!(effect, Effect::SummonToken { .. })
                            && *count == 1
                            && (matches!(
                                self.selection,
                                Some(SelectionSpec::Unit {
                                    kind: Some(UnitKind::Minion),
                                    ..
                                })
                            ) || self.selection.is_none()
                                && matches!(
                                    self.effects.get(index.wrapping_sub(1)),
                                    Some(Effect::ChooseUnit(UnitChoiceSpec {
                                        kind: Some(UnitKind::Minion),
                                        ..
                                    }))
                                )))
                    {
                        return Err(format!(
                            "{path}.destination instead-of-target requires one minion target"
                        ));
                    }
                    if token.is_empty() || token.len() > 256 {
                        return Err(format!("{path}.token must be a card reference"));
                    }
                    if !(1..=32).contains(count) {
                        return Err(format!("{path}.count must be 1-32"));
                    }
                    match destination {
                        TokenDestination::ChosenLocation if !location_chosen => {
                            return Err(format!(
                                "{path}.destination chosen-location requires a preceding choose-location"
                            ));
                        }
                        TokenDestination::Chosen if previous_choice.is_none() => {
                            return Err(format!(
                                "{path}.destination chosen requires a preceding choose-unit"
                            ));
                        }
                        TokenDestination::Target
                            if !matches!(self.selection, Some(SelectionSpec::Unit { .. })) =>
                        {
                            return Err(format!(
                                "{path}.destination target requires unit selection"
                            ));
                        }
                        TokenDestination::Location
                            if !matches!(self.selection, Some(SelectionSpec::Location { .. })) =>
                        {
                            return Err(format!(
                                "{path}.destination location requires location selection"
                            ));
                        }
                        _ => {}
                    }
                }
                Effect::ChooseSite { .. } | Effect::FloodSite { .. } => {}
                Effect::Throw { recipients, .. } => {
                    self.validate_recipients(*recipients, previous_choice, &bound_sets, &path)?;
                    if !matches!(recipients, UnitSet::Chosen | UnitSet::Target) {
                        return Err(format!("{path}.recipients must be chosen or target"));
                    }
                }
                Effect::Special { what } => {
                    if !what.prepared(&self.effects[..index], self.selection) {
                        return Err(format!("{path} lacks what has to come before it"));
                    }
                }
                Effect::SwapSites { .. }
                | Effect::RearrangeArea {}
                | Effect::BreakWardsNearby {}
                | Effect::TeleportSource { .. } => {}
                Effect::BurrowArea {} => {
                    if !self.effects[..index]
                        .iter()
                        .any(|earlier| matches!(earlier, Effect::RearrangeArea {}))
                    {
                        return Err(format!("{path} requires a preceding rearrange-area"));
                    }
                }
                // No card data can name it: an Aura's fact stands for its whole program.
                Effect::DestroySource { .. }
                | Effect::SacrificeSource {}
                | Effect::ScorchSurface { .. }
                | Effect::MoveSourceWest {} => {
                    return Err(format!("{path} is not authorable"));
                }
                Effect::Emerge {} => {}
                Effect::ChooseCard { cards, from, .. } => {
                    cards.validate(&path)?;
                    if *from == CardZone::SameCemetery
                        && !matches!(
                            self.effects.first(),
                            Some(Effect::ChooseCard {
                                from: CardZone::AnyCemetery,
                                ..
                            })
                        )
                    {
                        return Err(format!(
                            "{path}.from same-cemetery follows a choice from any-cemetery"
                        ));
                    }
                    let before = |wanted: Special| {
                        self.effects[..index].iter().any(
                            |earlier| matches!(earlier, Effect::Special { what } if *what == wanted),
                        )
                    };
                    if *from == CardZone::Looked
                        && !before(Special::LookTopSeven)
                        && !before(Special::LookNextFive)
                        || *from == CardZone::CollectionLikeHeld && !before(Special::HoldCard)
                    {
                        return Err(format!("{path}.from lacks what has to come before it"));
                    }
                    if *from == CardZone::OwnRealm
                        && !matches!(
                            self.effects.get(index + 1),
                            Some(Effect::Special {
                                what: Special::SacrificeCard
                                    | Special::SacrificeCardOrSkip
                                    | Special::SacrificeCardThenDone
                            })
                        )
                    {
                        return Err(format!("{path}.from own-realm is only for a sacrifice"));
                    }
                    let meant = match from {
                        CardZone::AnyRealm => Some(Special::BanishChosenArtifact),
                        CardZone::WallsAndMonumentsBeside => Some(Special::DestroyChosenCard),
                        _ => None,
                    };
                    if let Some(meant) = meant
                        && !matches!(self.effects.get(index + 1),
                            Some(Effect::Special { what }) if *what == meant)
                    {
                        return Err(format!("{path}.from needs its own operation next"));
                    }
                }
                Effect::BringInCard { at } => {
                    let picked =
                        self.effects[..index]
                            .iter()
                            .rev()
                            .find_map(|earlier| match earlier {
                                Effect::ChooseCard { cards, .. } => Some(cards.kind),
                                Effect::Special {
                                    what: Special::RevealTopSpell,
                                } => Some(Some(FilterKind::Minion)),
                                _ => None,
                            });
                    if !matches!(
                        picked,
                        Some(Some(FilterKind::Minion | FilterKind::Artifact))
                    ) {
                        return Err(format!(
                            "{path} requires a preceding choose-card of minions or artifacts"
                        ));
                    }
                    let placed = match at {
                        ChosenCardPlace::Source | ChosenCardPlace::NearSource => true,
                        ChosenCardPlace::Chosen => previous_choice.is_some(),
                        ChosenCardPlace::ChosenSite => self.effects[..index]
                            .iter()
                            .any(|earlier| matches!(earlier, Effect::ChooseSite { .. })),
                    };
                    if !placed {
                        return Err(format!("{path}.at requires a preceding choice"));
                    }
                }
                Effect::MoveCard { .. } => {
                    if !self.effects[..index]
                        .iter()
                        .any(|earlier| matches!(earlier, Effect::ChooseCard { .. }))
                    {
                        return Err(format!("{path} requires a preceding choose-card"));
                    }
                }
                Effect::CastCard {
                    from,
                    cards,
                    then_banished,
                    ..
                } => {
                    cards.validate(&path)?;
                    if self.effects.len() != 1 || self.selection.is_some() {
                        return Err(format!("{path} must stand alone"));
                    }
                    if *then_banished && cards.kind != Some(FilterKind::Magic) {
                        return Err(format!("{path} banishes only Magic once it is spent"));
                    }
                    if !matches!(
                        from,
                        CardZone::Collection
                            | CardZone::OwnCemetery
                            | CardZone::AnyCemetery
                            | CardZone::OpponentCemetery
                    ) {
                        return Err(format!("{path}.from must be a collection or cemetery"));
                    }
                }
                Effect::CastFromCollection { card, requires } => {
                    if card.is_empty() || requires.is_some_and(|needed| needed.at_least == 0) {
                        return Err(format!("{path} needs a card and a positive affinity"));
                    }
                    if self.effects.len() != 1 {
                        return Err(format!("{path} must stand alone"));
                    }
                }
                Effect::PullApart { rubble_damage } => {
                    if *rubble_damage == 0 || self.effects.len() != 1 || self.selection.is_some() {
                        return Err(format!(
                            "{path} needs a positive amount and must stand alone"
                        ));
                    }
                }
                Effect::CastMarkedFromCollection { subtype } => {
                    if subtype.is_empty() || self.effects.len() != 1 || self.selection.is_some() {
                        return Err(format!("{path} needs a subtype and must stand alone"));
                    }
                }
                Effect::ShieldNearby {} | Effect::UseTrapAgain { .. } => {
                    if self.effects.len() != 1 || self.selection.is_some() {
                        return Err(format!("{path} must stand alone"));
                    }
                }
                Effect::ReactivateGenesis { subtype } => {
                    if subtype.is_empty() || self.effects.len() != 1 || self.selection.is_some() {
                        return Err(format!("{path} needs a subtype and must stand alone"));
                    }
                }
                Effect::RollFromCollection { card } => {
                    if card.is_empty() || !direction_chosen {
                        return Err(format!(
                            "{path} needs a card and a choose-direction before it"
                        ));
                    }
                    if index + 1 != self.effects.len() {
                        return Err(format!("{path} must come last"));
                    }
                }
                Effect::FireTrail { amount: 0, .. } => {
                    return Err(format!("{path}.amount must be 1-255"));
                }
                Effect::StrikeOwnSite {
                    striker: recipients,
                }
                | Effect::FireTrail { recipients, .. }
                | Effect::Push { recipients }
                | Effect::Slide { recipients } => {
                    self.validate_recipients(*recipients, previous_choice, &bound_sets, &path)?;
                    if *recipients != UnitSet::Chosen {
                        return Err(format!("{path} requires the chosen unit"));
                    }
                    if matches!(effect, Effect::Slide { .. }) && !direction_chosen {
                        return Err(format!("{path} requires a preceding choose-direction"));
                    }
                }
                Effect::DamageWave { amounts } => {
                    if !direction_chosen {
                        return Err(format!("{path} requires a preceding choose-direction"));
                    }
                    if amounts.is_empty() || amounts.len() > 5 || amounts.contains(&0) {
                        return Err(format!("{path}.amounts must be 1-5 positive amounts"));
                    }
                }
                Effect::ShiftRows {} | Effect::Snowball {} if !direction_chosen => {
                    return Err(format!("{path} requires a preceding choose-direction"));
                }
                Effect::ShiftRows {} | Effect::Snowball {} => {}
                Effect::Snowfall { amount, disables } => {
                    if *amount == 0 {
                        return Err(format!("{path}.amount must be positive"));
                    }
                    validate_disabling(*disables, &path)?;
                }
                Effect::CarryForward { disables } => validate_disabling(*disables, &path)?,
                Effect::RaiseDamageNearby { amount } => {
                    if *amount == 0 {
                        return Err(format!("{path}.amount must be positive"));
                    }
                }
                Effect::LinkSites { .. } => {
                    if !matches!(self.selection, Some(SelectionSpec::Site { .. })) {
                        return Err(format!("{path} requires a site selection"));
                    }
                }
                Effect::DrawHeldSpell {} | Effect::ReplaceSites { .. } => {}
                Effect::DrawOrPlaySite {} => {
                    // What the new site's own Genesis asks would overlap with a later step.
                    if index + 1 != self.effects.len() {
                        return Err(format!("{path} must be the last operation"));
                    }
                }
                Effect::SuppressSites {
                    sites, duration, ..
                } => {
                    if matches!(duration, EffectDuration::ThisTurn | EffectDuration::NoEnd) {
                        return Err(format!("{path}.duration this-turn is unsupported"));
                    }
                    if (*sites == SuppressedSites::Target)
                        != matches!(self.selection, Some(SelectionSpec::Site { .. }))
                    {
                        return Err(format!("{path}.sites target goes with site selection"));
                    }
                }
                Effect::FloodSites { sites, duration } => {
                    let query = sites.query;
                    if query.area != SiteDestinationArea::Realm
                        || query.controller != ControllerRelation::Any
                        || query.adjacent_to.is_none()
                    {
                        return Err(format!(
                            "{path}.sites must be every site in the realm next to water"
                        ));
                    }
                    if *duration != FloodDuration::ThisTurn {
                        return Err(format!("{path}.duration must be this-turn"));
                    }
                }
                Effect::Submerge { recipients } => {
                    if let CardSet::Query { query } = recipients
                        && (query.area == CardArea::NearSource
                            || query.kind == CardKind::ArtifactOrDisabledMinion)
                    {
                        return Err(format!("{path}.recipients is unsupported for submerge"));
                    }
                    self.validate_cards(*recipients, &path)?;
                }
                Effect::ReturnToHand { recipients } => {
                    self.validate_recipients(*recipients, previous_choice, &bound_sets, &path)?;
                    if *recipients != UnitSet::Chosen
                        || !minion_only(*recipients, self.selection, previous_choice, &bound_sets)
                    {
                        return Err(format!("{path}.recipients must be a chosen minion"));
                    }
                }
                Effect::SacrificeSite {
                    site: SacrificedSite::Source,
                } => {}
                Effect::SacrificeSite { .. } => {
                    if !self.effects[..index].iter().any(|effect| {
                        matches!(
                            effect,
                            Effect::ChooseSite {
                                area: ChoiceSiteArea::Allied
                            }
                        )
                    }) {
                        return Err(format!(
                            "{path} requires an earlier choose-site of an allied site"
                        ));
                    }
                }
                Effect::PlayTopSite { .. } => {
                    if !matches!(
                        self.effects[..index].last(),
                        Some(Effect::ChooseSite {
                            area: ChoiceSiteArea::AdjacentRubble
                        })
                    ) {
                        return Err(format!("{path} requires a choose-site of Rubble before it"));
                    }
                    // What the new site's own Genesis asks would overlap with a later step.
                    if index + 1 != self.effects.len() {
                        return Err(format!("{path} must be the last operation"));
                    }
                }
                Effect::DestroyCards { recipients } => {
                    match recipients {
                        CardSet::Target(TargetWord::Target) => {}
                        CardSet::Query {
                            query:
                                CardQuery {
                                    area: CardArea::NearSource,
                                    kind: CardKind::ArtifactOrDisabledMinion,
                                },
                        } => {}
                        _ => {
                            return Err(format!(
                                "{path}.recipients is unsupported for destroy-cards"
                            ));
                        }
                    }
                    self.validate_cards(*recipients, &path)?;
                }
                Effect::Surface { .. } | Effect::ReturnSourceToHand {} => {}
                Effect::TransformSelf { .. } | Effect::PlaceRubble { .. } => {}
                Effect::ChooseLocation { relation } => {
                    validate_relation(*relation)?;
                    location_chosen = true;
                }
                Effect::ChooseUnit(spec) => {
                    validate_relation(spec.relation)?;
                    if spec.subtype.is_some()
                        && (spec.kind != Some(UnitKind::Minion) || spec.or_disabled_enemy)
                    {
                        return Err(format!("{path}.subtype requires kind minion"));
                    }
                    if spec.ordinary && spec.kind != Some(UnitKind::Minion) {
                        return Err(format!("{path}.ordinary requires kind minion"));
                    }
                    if spec.only == Some(UnitTrait::StrongerThanTarget)
                        && !matches!(self.selection, Some(SelectionSpec::Unit { .. }))
                    {
                        return Err(format!("{path}.only needs a declared unit"));
                    }
                    if spec.or_disabled_enemy && !spec.allied_only {
                        return Err(format!("{path}.orDisabledEnemy requires alliedOnly"));
                    }
                    if spec.from == ChoiceAnchor::Target
                        && (spec.relation == SpatialRelation::Anywhere
                            || !matches!(
                                self.selection,
                                Some(SelectionSpec::Location { .. } | SelectionSpec::Site { .. })
                            ))
                    {
                        return Err(format!(
                            "{path}.from target needs a distance from a declared location or site"
                        ));
                    }
                    previous_choice = Some(*spec);
                }
                Effect::Grant {
                    recipients,
                    modifier,
                    amount,
                    duration,
                } => {
                    if *recipients != UnitSet::Source {
                        self.validate_recipients(*recipients, previous_choice, &bound_sets, &path)?;
                    }
                    if *modifier == TemporaryModifierKind::CannotBeIntercepted
                        && *duration != EffectDuration::ThisTurn
                    {
                        return Err(format!(
                            "{path}.duration must be this-turn for this modifier"
                        ));
                    }
                    if *duration == EffectDuration::WhileSourceInRealm
                        || (*duration == EffectDuration::NoEnd)
                            != (*modifier == TemporaryModifierKind::CannotBeDisabled)
                    {
                        return Err(format!("{path}.duration is unsupported for grant"));
                    }
                    validate_grant(
                        *recipients,
                        *modifier,
                        *amount,
                        self.selection,
                        previous_choice,
                        &bound_sets,
                        &path,
                    )?;
                }
                Effect::GiveStealth { recipients } | Effect::GiveWard { recipients } => {
                    self.validate_recipients(*recipients, previous_choice, &bound_sets, &path)?;
                    if !minion_only(*recipients, self.selection, previous_choice, &bound_sets) {
                        return Err(format!(
                            "{path}.recipients requires a minion-only recipient"
                        ));
                    }
                }
                // The recipients may include Avatars, who are then left as they are. No
                // card names Avatars alone, so that is not settled.
                Effect::Disable {
                    recipients,
                    duration,
                    swallows,
                } => {
                    if *swallows
                        && (*duration != EffectDuration::WhileSourceInRealm
                            || *recipients != UnitSet::Target
                            || self.effects.len() != 1)
                    {
                        return Err(format!(
                            "{path}.swallows needs one target and while-source-in-realm, alone"
                        ));
                    }
                    self.validate_recipients(*recipients, previous_choice, &bound_sets, &path)?;
                    if only_kind(*recipients, self.selection, previous_choice, &bound_sets)
                        == Some(UnitKind::Avatar)
                    {
                        return Err(format!(
                            "{path}.recipients requires units that can be disabled"
                        ));
                    }
                    if matches!(duration, EffectDuration::ThisTurn | EffectDuration::NoEnd) {
                        return Err(format!(
                            "{path}.duration only supports until-your-next-turn and while-source-in-realm"
                        ));
                    }
                }
            }
        }
        self.check_chosen_site()?;
        self.check_undeclared_target()?;
        self.check_source_location_after(|effect| {
            matches!(
                effect,
                Effect::Destroy { .. } | Effect::DestroyCards { .. } | Effect::Strike { .. }
            )
        })?;
        self.check_source_location_after_surface()
    }

    /// A source that surfaces can lose what kept it alive below. Its own strike then finds no
    /// striker and does nothing; any other step around the source would have nowhere to look.
    fn check_source_location_after_surface(&self) -> Result<(), String> {
        let mut surfaced = false;
        for (index, effect) in self.effects.iter().enumerate() {
            let own_strike = matches!(
                effect,
                Effect::Strike {
                    striker: Striker::Source,
                    ..
                }
            );
            if surfaced && !own_strike && effect.needs_source_location() {
                return Err(format!(
                    "effects[{index}] needs the source's location after a surface"
                ));
            }
            surfaced |= matches!(effect, Effect::Surface { .. });
        }
        Ok(())
    }

    fn pulls(&self, destination: PullToward) -> bool {
        self.effects
            .iter()
            .any(|effect| matches!(effect, Effect::Pull { toward, .. } if *toward == destination))
    }

    /// Whether the program goes on when its controller declares no target. Otherwise declining
    /// skips all of it.
    pub(crate) fn asks_whether_declared(&self) -> bool {
        self.effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::If {
                    condition: Condition::TargetDeclared(_),
                    ..
                }
            )
        })
    }

    /// Checks the operations that a condition or a `may` can skip.
    fn validate_guarded(&self, index: usize, then: u8, path: &str) -> Result<(), String> {
        let guarded = self
            .effects
            .get(index + 1..index + 1 + usize::from(then))
            .filter(|guarded| !guarded.is_empty())
            .ok_or_else(|| format!("{path}.then must cover 1 or more following operations"))?;
        let is_if = matches!(self.effects[index], Effect::If { .. });
        if guarded.iter().enumerate().any(|(offset, effect)| {
            // A condition may skip a whole `may`, with all that the `may` covers.
            if let Effect::May { then: inner } = effect {
                return !is_if || offset + 1 + usize::from(*inner) > guarded.len();
            }
            matches!(
                effect,
                Effect::ChooseUnit(_)
                    | Effect::ChooseLocation { .. }
                    | Effect::ChooseSite { .. }
                    | Effect::ChooseDirection { .. }
                    | Effect::Projectile { .. }
                    | Effect::BindUnitSet { .. }
                    | Effect::If { .. }
            ) || matches!(effect, Effect::DamageGrid { anchor, .. } if *anchor != GridAnchor::Source)
        }) {
            return Err(format!(
                "{path}.then cannot guard a choice, a binding or another condition"
            ));
        }
        Ok(())
    }

    /// Admits the one program built for the moment after a minion survived damage: it heals
    /// itself of all of it. That needs no choice and no pause, so it is done where the damage
    /// is dealt.
    ///
    /// # Errors
    ///
    /// Any other program.
    pub(crate) fn validate_after_surviving_damage(&self) -> Result<(), String> {
        match &self.effects[..] {
            [
                Effect::HealUnits {
                    recipients: UnitSet::Source,
                    amount: HealAmount::Damage { .. },
                },
            ] if self.selection.is_none() && !self.optional_selection => Ok(()),
            _ => Err("only healing the source of all its damage is supported".to_owned()),
        }
    }

    /// Refuses a step that uses the target where none may have been declared. A program that
    /// asks reaches every step either way, so each use of the target must be guarded.
    fn check_undeclared_target(&self) -> Result<(), String> {
        if !self.asks_whether_declared() {
            return Ok(());
        }
        let mut guarded_until = 0;
        for (index, effect) in self.effects.iter().enumerate() {
            if let Effect::If {
                condition: Condition::TargetDeclared(true),
                then,
            } = effect
            {
                guarded_until = index + 1 + usize::from(*then);
            } else if index >= guarded_until && effect.uses_target() {
                return Err(format!(
                    "effects[{index}] uses a target that may not have been declared"
                ));
            }
        }
        Ok(())
    }

    /// Refuses a step that needs the source's location after one that `destroys`. Any destroy may
    /// take the source with it, directly or by ending a power bonus that kept it alive, and where
    /// a departed source counts as being is unresolved.
    pub(crate) fn check_source_location_after(
        &self,
        destroys: impl Fn(&Effect) -> bool,
    ) -> Result<(), String> {
        let mut may_be_gone = false;
        for (index, effect) in self.effects.iter().enumerate() {
            if let Effect::Special {
                what: Special::Advance,
            } = effect
            {
                // The program ends here if the source is gone.
                may_be_gone = false;
            } else if may_be_gone && effect.needs_source_location() {
                return Err(format!(
                    "effects[{index}] needs the source's location after a destroy or strike"
                ));
            }
            may_be_gone |= destroys(effect);
        }
        Ok(())
    }

    fn validate_recipients(
        &self,
        recipients: UnitSet,
        previous_choice: Option<UnitChoiceSpec>,
        bound_sets: &std::collections::BTreeMap<u8, UnitCohort>,
        path: &str,
    ) -> Result<(), String> {
        match recipients {
            UnitSet::Target => {
                if !matches!(self.selection, Some(SelectionSpec::Unit { .. })) {
                    return Err(format!("{path}.recipients target requires unit selection"));
                }
            }
            UnitSet::Chosen if previous_choice.is_none() => {
                return Err(format!(
                    "{path}.recipients chosen requires a preceding choose-unit"
                ));
            }
            UnitSet::Bound(id) if !bound_sets.contains_key(&id) => {
                return Err(format!(
                    "{path}.recipients bound set {id} has no preceding binding"
                ));
            }
            UnitSet::Source => {
                return Err(format!(
                    "{path}.recipients source is only for a strike or a heal"
                ));
            }
            UnitSet::Chosen | UnitSet::Bound(_) | UnitSet::Bearer => {}
            UnitSet::Query(cohort) => {
                if let Some(relation) = cohort.relation {
                    if matches!(cohort.area, UnitArea::Realm { .. }) {
                        return Err(format!(
                            "{path}.recipients realm query has no distance anchor"
                        ));
                    }
                    validate_relation(relation)
                        .map_err(|error| format!("{path}.recipients.query.relation: {error}"))?;
                }
                if cohort.area == UnitArea::AboveSource {
                    return Err(format!(
                        "{path}.recipients above-source is only for continuous effects"
                    ));
                }
                if cohort.area == UnitArea::SourceBodyOfWater && cohort.relation.is_some() {
                    return Err(format!(
                        "{path}.recipients query source-body-of-water cannot use a relation"
                    ));
                }
                if cohort.area == UnitArea::OthersNearChosen {
                    if cohort.relation.is_some() {
                        return Err(format!(
                            "{path} query others-near-chosen cannot use a relation"
                        ));
                    }
                    if previous_choice.is_none() {
                        return Err(format!(
                            "{path} query others-near-chosen needs a choose-unit"
                        ));
                    }
                }
                if cohort.area == UnitArea::SitesNearSource && cohort.relation.is_some() {
                    return Err(format!(
                        "{path}.recipients query sites-near-source cannot use a relation"
                    ));
                }
                if cohort.or_subtype.is_some() && cohort.subtype.is_none() {
                    return Err(format!(
                        "{path}.recipients query orSubtype requires subtype"
                    ));
                }
                if cohort.subtype.is_some() && cohort.kind != Some(UnitKind::Minion) {
                    return Err(format!(
                        "{path}.recipients query subtype requires minion kind"
                    ));
                }
                if cohort.without_keyword.is_some() && cohort.kind != Some(UnitKind::Minion) {
                    return Err(format!(
                        "{path}.recipients query withoutKeyword requires minion kind"
                    ));
                }
                if cohort.disabled && cohort.kind != Some(UnitKind::Minion) {
                    return Err(format!(
                        "{path}.recipients query disabled requires minion kind"
                    ));
                }
                if matches!(cohort.area, UnitArea::Location)
                    && !matches!(
                        self.selection,
                        Some(SelectionSpec::Location { .. } | SelectionSpec::Site { .. })
                    )
                {
                    return Err(format!(
                        "{path}.recipients query location requires location selection"
                    ));
                }
            }
        }
        Ok(())
    }

    /// Whether the declared selection can answer for a set of minions and artifacts.
    fn validate_cards(&self, cards: CardSet, path: &str) -> Result<(), String> {
        match cards {
            CardSet::Target(TargetWord::Target)
                if !matches!(
                    self.selection,
                    Some(
                        SelectionSpec::MinionOrArtifact { .. }
                            | SelectionSpec::Unit {
                                kind: Some(UnitKind::Minion),
                                ..
                            }
                    )
                ) =>
            {
                Err(format!(
                    "{path}.recipients target requires minion or artifact selection"
                ))
            }
            CardSet::Query {
                query:
                    CardQuery {
                        area: CardArea::Location,
                        ..
                    },
            } if !matches!(
                self.selection,
                Some(SelectionSpec::Location { .. } | SelectionSpec::Site { .. })
            ) =>
            {
                Err(format!(
                    "{path}.recipients query location requires location selection"
                ))
            }
            _ => Ok(()),
        }
    }

    /// Every unit query of one operation.
    fn queries(effect: &Effect) -> impl Iterator<Item = &UnitCohort> {
        let recipients = match effect {
            Effect::Damage { recipients, .. }
            | Effect::Untap { recipients }
            | Effect::Tap { recipients }
            | Effect::SkipNextUntap { recipients }
            | Effect::Banish { recipients }
            | Effect::Destroy { recipients }
            | Effect::GiveStealth { recipients }
            | Effect::GiveWard { recipients }
            | Effect::HealUnits { recipients, .. }
            | Effect::Strike { recipients, .. }
            | Effect::Pull { recipients, .. }
            | Effect::Step { recipients, .. }
            | Effect::Disable { recipients, .. }
            | Effect::Grant { recipients, .. } => match recipients {
                UnitSet::Query(query) => Some(query),
                _ => None,
            },
            _ => None,
        };
        let other = match effect {
            Effect::Damage {
                amount: Quantity::Count { count },
                ..
            }
            | Effect::LoseLife {
                amount: Quantity::Count { count },
                ..
            } => Some(count),
            Effect::If {
                condition: Condition::Exists { query, .. } | Condition::TotalPower { query, .. },
                ..
            }
            | Effect::BindUnitSet { query, .. } => Some(query),
            _ => None,
        };
        recipients.into_iter().chain(other)
    }

    /// Whatever names the chosen site must follow a `choose-site`.
    fn check_chosen_site(&self) -> Result<(), String> {
        let mut chosen = false;
        for (index, effect) in self.effects.iter().enumerate() {
            let path = format!("effects[{index}]");
            for query in Self::queries(effect).filter(|query| query.area == UnitArea::ChosenSite) {
                if !chosen {
                    return Err(format!(
                        "{path} query chosen-site requires an earlier choose-site"
                    ));
                }
                if query.relation.is_some() {
                    return Err(format!("{path} query chosen-site cannot use a relation"));
                }
            }
            match effect {
                Effect::ChooseSite {
                    area: ChoiceSiteArea::OtherThanTarget,
                } if !matches!(self.selection, Some(SelectionSpec::Site { .. })) => {
                    return Err(format!("{path} requires a site selection"));
                }
                Effect::ChooseSite { .. } => chosen = true,
                Effect::FloodSite { .. } if !chosen => {
                    return Err(format!("{path} flood-site requires an earlier choose-site"));
                }
                Effect::Throw { .. }
                | Effect::SwapSites { .. }
                | Effect::LinkSites {
                    sites: LinkedSites::TargetAndChosen,
                    ..
                } if !chosen => {
                    return Err(format!("{path} requires an earlier choose-site"));
                }
                Effect::FloodSite {
                    duration: FloodDuration::Lasting,
                    ..
                } => return Err(format!("{path}.duration lasting is only for new Rubble")),
                _ => {}
            }
        }
        Ok(())
    }

    /// Whether a flood lasts until its source uses the ability again.
    pub(crate) fn floods_until_used_again(&self) -> bool {
        self.effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::FloodSite {
                    duration: FloodDuration::UntilUsedAgain,
                    ..
                }
            )
        })
    }

    /// Whether any selector is measured from where the ability's source stands.
    pub(crate) fn uses_source_geometry(&self) -> bool {
        let anchored =
            |set: &UnitSet| matches!(set, UnitSet::Query(cohort) if cohort.area.is_at_source());
        let measured = |amount: &Quantity| match amount {
            Quantity::Fixed(_) => false,
            Quantity::Count { count } => count.area.is_at_source(),
            Quantity::Sites { sites } => sites.area == SiteDestinationArea::NearSource,
            Quantity::Banished { .. } => false,
        };
        self.effects.iter().any(|effect| match effect {
            Effect::ChooseUnit(spec) => spec.is_at_source(),
            Effect::ChooseLocation { relation } => *relation != SpatialRelation::Anywhere,
            Effect::ChooseSite { .. }
            | Effect::ChooseDirection { .. }
            | Effect::Projectile { .. } => true,
            Effect::DamageGrid { anchor, .. } => *anchor != GridAnchor::Target,
            Effect::BindUnitSet { query, .. }
            | Effect::If {
                condition: Condition::Exists { query, .. } | Condition::TotalPower { query, .. },
                ..
            } => query.area.is_at_source(),
            Effect::SummonToken { destination, .. } | Effect::ConjureToken { destination, .. } => {
                matches!(
                    destination,
                    TokenDestination::Source
                        | TokenDestination::EachAdjacentToSource
                        | TokenDestination::EachBorderingSource
                )
            }
            Effect::Damage {
                recipients, amount, ..
            } => anchored(recipients) || measured(amount),
            Effect::LoseLife { amount, .. } => measured(amount),
            Effect::Untap { recipients }
            | Effect::Tap { recipients }
            | Effect::SkipNextUntap { recipients }
            | Effect::HealUnits { recipients, .. }
            | Effect::Banish { recipients }
            | Effect::Destroy { recipients }
            | Effect::Grant { recipients, .. }
            | Effect::GiveStealth { recipients }
            | Effect::GiveWard { recipients }
            | Effect::Strike { recipients, .. }
            | Effect::Pull { recipients, .. }
            | Effect::Step { recipients, .. }
            | Effect::Disable { recipients, .. } => anchored(recipients),
            Effect::If {
                condition:
                    Condition::TargetDeclared(_)
                    | Condition::SourceSurfaced(_)
                    | Condition::OpponentHoldsMoreCards(_)
                    | Condition::FewerSitesThanOpponent(_)
                    | Condition::SourceCarriesArtifact(_)
                    | Condition::SiteChosen(_)
                    | Condition::SiteSacrificed(_),
                ..
            } => false,
            Effect::Teleport { .. } | Effect::SwapSites { .. } | Effect::CarryForward { .. } => {
                true
            }
            Effect::Draw { .. }
            | Effect::DrawCard { .. }
            | Effect::May { .. }
            | Effect::FloodSite { .. }
            | Effect::DestroySource { .. }
            | Effect::Emerge {}
            | Effect::SacrificeSource {}
            | Effect::ScorchSurface { .. }
            | Effect::MoveSourceWest {}
            | Effect::CastFromCollection { .. }
            | Effect::CastMarkedFromCollection { .. }
            | Effect::PullApart { .. }
            | Effect::ReactivateGenesis { .. }
            | Effect::UseTrapAgain { .. }
            | Effect::ShieldNearby {}
            | Effect::RollFromCollection { .. }
            | Effect::FireTrail { .. }
            | Effect::RearrangeArea {}
            | Effect::WardSourceSite {}
            | Effect::BurrowArea {}
            | Effect::StrikeOwnSite { .. }
            | Effect::Push { .. }
            | Effect::Slide { .. }
            | Effect::DamageWave { .. }
            | Effect::ShiftRows {}
            | Effect::Snowfall { .. }
            | Effect::Snowball {}
            | Effect::Throw { .. }
            | Effect::FloodSites { .. }
            | Effect::SuppressSites { .. }
            | Effect::RaiseDamageNearby { .. }
            | Effect::TeleportSource { .. }
            | Effect::BreakWardsNearby {}
            | Effect::Special { .. }
            | Effect::ChooseCard { .. }
            | Effect::BringInCard { .. }
            | Effect::MoveCard { .. }
            | Effect::CastCard { .. }
            | Effect::DamageSourceSite { .. }
            | Effect::RaiseCostsNextTurn { .. }
            | Effect::ProvideAffinity { .. }
            | Effect::LinkSites { .. }
            | Effect::DrawOrPlaySite {}
            | Effect::DrawHeldSpell {}
            | Effect::TransformSelf { .. }
            | Effect::PlaceRubble { .. }
            | Effect::Submerge { .. }
            | Effect::ReturnToHand { .. }
            | Effect::SacrificeSite { .. }
            | Effect::PlayTopSite { .. }
            | Effect::ReplaceSites { .. }
            | Effect::DestroyCards { .. }
            | Effect::Surface { .. }
            | Effect::ReturnSourceToHand {}
            | Effect::Heal { .. }
            | Effect::Mill { .. } => false,
        })
    }

    /// Whether any operation destroys the declared target.
    #[must_use]
    pub fn destroys_target(&self) -> bool {
        self.effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Destroy {
                    recipients: UnitSet::Target
                }
            )
        })
    }

    /// Whether any operation acts on the unit carrying the source. Only an artifact source
    /// has a bearer, so every other admission path must reject such a program.
    #[must_use]
    pub fn uses_bearer(&self) -> bool {
        self.effects.iter().any(|effect| match effect {
            Effect::Damage { recipients, .. }
            | Effect::Untap { recipients }
            | Effect::Tap { recipients }
            | Effect::SkipNextUntap { recipients }
            | Effect::HealUnits { recipients, .. }
            | Effect::Banish { recipients }
            | Effect::Destroy { recipients }
            | Effect::GiveStealth { recipients }
            | Effect::GiveWard { recipients }
            | Effect::Disable { recipients, .. }
            | Effect::Strike { recipients, .. }
            | Effect::Pull { recipients, .. }
            | Effect::Step { recipients, .. }
            | Effect::Grant { recipients, .. } => *recipients == UnitSet::Bearer,
            Effect::Draw { .. }
            | Effect::Heal { .. }
            | Effect::LoseLife { .. }
            | Effect::Mill { .. }
            | Effect::DrawCard { .. }
            | Effect::If { .. }
            | Effect::May { .. }
            | Effect::Teleport { .. }
            | Effect::SwapSites { .. }
            | Effect::CarryForward { .. }
            | Effect::BindUnitSet { .. }
            | Effect::ChooseLocation { .. }
            | Effect::ChooseSite { .. }
            | Effect::FloodSite { .. }
            | Effect::DestroySource { .. }
            | Effect::Emerge {}
            | Effect::SacrificeSource {}
            | Effect::ScorchSurface { .. }
            | Effect::MoveSourceWest {}
            | Effect::CastFromCollection { .. }
            | Effect::CastMarkedFromCollection { .. }
            | Effect::PullApart { .. }
            | Effect::ReactivateGenesis { .. }
            | Effect::UseTrapAgain { .. }
            | Effect::ShieldNearby {}
            | Effect::RollFromCollection { .. }
            | Effect::FireTrail { .. }
            | Effect::RearrangeArea {}
            | Effect::WardSourceSite {}
            | Effect::BurrowArea {}
            | Effect::StrikeOwnSite { .. }
            | Effect::Push { .. }
            | Effect::Slide { .. }
            | Effect::DamageWave { .. }
            | Effect::ShiftRows {}
            | Effect::Snowfall { .. }
            | Effect::Snowball {}
            | Effect::Throw { .. }
            | Effect::FloodSites { .. }
            | Effect::SuppressSites { .. }
            | Effect::RaiseDamageNearby { .. }
            | Effect::TeleportSource { .. }
            | Effect::BreakWardsNearby {}
            | Effect::Special { .. }
            | Effect::ChooseCard { .. }
            | Effect::BringInCard { .. }
            | Effect::MoveCard { .. }
            | Effect::CastCard { .. }
            | Effect::DamageSourceSite { .. }
            | Effect::RaiseCostsNextTurn { .. }
            | Effect::ProvideAffinity { .. }
            | Effect::LinkSites { .. }
            | Effect::DrawOrPlaySite {}
            | Effect::DrawHeldSpell {}
            | Effect::TransformSelf { .. }
            | Effect::PlaceRubble { .. }
            | Effect::Submerge { .. }
            | Effect::ReturnToHand { .. }
            | Effect::SacrificeSite { .. }
            | Effect::PlayTopSite { .. }
            | Effect::ReplaceSites { .. }
            | Effect::DestroyCards { .. }
            | Effect::Surface { .. }
            | Effect::ReturnSourceToHand {}
            | Effect::ChooseDirection { .. }
            | Effect::Projectile { .. }
            | Effect::DamageGrid { .. }
            | Effect::ChooseUnit(_)
            | Effect::SummonToken { .. }
            | Effect::ConjureToken { .. } => false,
        })
    }

    /// Whether any token enters around the source. Only a source in the realm has a
    /// footprint, so Magic admission must reject such a program.
    #[must_use]
    pub fn summons_around_source(&self) -> bool {
        self.effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::SummonToken {
                    destination: TokenDestination::EachAdjacentToSource
                        | TokenDestination::EachBorderingSource,
                    ..
                }
            )
        })
    }

    /// Whether any amount counts sites around the source. Only a source in the realm has
    /// a footprint, so Magic admission must reject such a program.
    #[must_use]
    pub fn counts_sites_near_source(&self) -> bool {
        self.effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Damage {
                    amount: Quantity::Sites { sites },
                    ..
                } | Effect::LoseLife {
                    amount: Quantity::Sites { sites },
                    ..
                } if sites.area == SiteDestinationArea::NearSource
            )
        })
    }

    /// Whether any choice or query leaves the source itself out. Only a unit in the realm
    /// can be left out of a set of units.
    #[must_use]
    pub fn excludes_source(&self) -> bool {
        self.effects
            .iter()
            .any(|effect| matches!(effect, Effect::ChooseUnit(spec) if spec.exclude_source))
            || self.cohorts().any(|cohort| cohort.exclude_source)
            || matches!(
                self.selection,
                Some(SelectionSpec::Unit {
                    exclude_source: true,
                    ..
                })
            )
    }

    /// Whether the target or a choice is limited to one subtype.
    #[must_use]
    pub fn selects_subtype(&self) -> bool {
        matches!(
            self.selection,
            Some(SelectionSpec::Unit {
                subtype: Some(_),
                ..
            })
        ) || self.effects.iter().any(|effect| match effect {
            Effect::ChooseUnit(spec) => spec.subtype.is_some(),
            Effect::ChooseCard { cards, .. } | Effect::CastCard { cards, .. } => {
                cards.kind == Some(FilterKind::Minion) && !cards.subtypes.is_empty()
            }
            _ => false,
        })
    }

    /// Every cohort position, shared by structural validation and entry admission.
    fn cohorts(&self) -> impl Iterator<Item = &UnitCohort> {
        self.effects.iter().flat_map(|effect| {
            let recipients = match effect {
                Effect::Damage { recipients, .. }
                | Effect::Untap { recipients }
                | Effect::Tap { recipients }
                | Effect::SkipNextUntap { recipients }
                | Effect::HealUnits { recipients, .. }
                | Effect::Banish { recipients }
                | Effect::Destroy { recipients }
                | Effect::GiveStealth { recipients }
                | Effect::GiveWard { recipients }
                | Effect::Disable { recipients, .. }
                | Effect::Strike { recipients, .. }
                | Effect::Pull { recipients, .. }
                | Effect::Step { recipients, .. }
                | Effect::Grant { recipients, .. } => Some(recipients),
                _ => None,
            };
            let other_query = match effect {
                Effect::Damage {
                    amount: Quantity::Count { count },
                    ..
                }
                | Effect::LoseLife {
                    amount: Quantity::Count { count },
                    ..
                }
                | Effect::Projectile {
                    amount: Some(ProjectileAmount::Each(Quantity::Count { count })),
                    ..
                } => Some(count),
                Effect::If {
                    condition: Condition::Exists { query, .. } | Condition::TotalPower { query, .. },
                    ..
                }
                | Effect::BindUnitSet { query, .. } => Some(query),
                _ => None,
            };
            let recipient_query = match recipients {
                Some(UnitSet::Query(cohort)) => Some(cohort),
                _ => None,
            };
            recipient_query.into_iter().chain(other_query)
        })
    }

    /// Whether declaration and resolution need an allied location anchor query.
    #[must_use]
    pub fn uses_location_anchor(&self) -> bool {
        matches!(
            self.selection,
            Some(SelectionSpec::Location {
                or_near: Some(_),
                ..
            })
        )
    }

    /// Everything this program asks of the place it is written, in table order.
    fn needs(&self) -> impl Iterator<Item = Need> + '_ {
        ADMISSION.iter().map(|row| row.need).filter(|need| {
            match need {
                Need::LocationAnchor => self.uses_location_anchor(),
                Need::OptionalSelection => self.optional_selection,
                Need::DeclaredSelection => self.selection.is_some(),
                Need::LocationSelection => {
                    matches!(self.selection, Some(SelectionSpec::Location { .. }))
                }
                Need::SiteSelection => {
                    matches!(self.selection, Some(SelectionSpec::Site { .. }))
                        && !self.only_suppresses_target()
                }
                Need::SuppressTarget => self.only_suppresses_target(),
                Need::CardSelection => {
                    matches!(self.selection, Some(SelectionSpec::MinionOrArtifact { .. }))
                }
                Need::PullToTarget => self.pulls(PullToward::Target),
                Need::PullToSource => self.pulls(PullToward::Source),
                Need::Submerge => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::Submerge { .. })),
                Need::SubmergeHere => self.effects.iter().any(|effect| {
                    matches!(
                        effect,
                        Effect::Submerge {
                            recipients: CardSet::Query {
                                query: CardQuery {
                                    area: CardArea::SourceSite,
                                    ..
                                }
                            }
                        }
                    )
                }),
                Need::DestroyCards => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::DestroyCards { .. })),
                Need::SacrificeSite => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::SacrificeSite { site: SacrificedSite::Chosen })),
                Need::SourceAnchored => self.effects.iter().any(|effect| {
                    matches!(
                        effect,
                        Effect::SacrificeSite {
                            site: SacrificedSite::Source
                        } | Effect::DamageGrid {
                            anchor: GridAnchor::Source,
                            ..
                        }
                    )
                }),
                Need::DamageWave => self.effects.iter().any(|effect| {
                    matches!(
                        effect,
                        Effect::DamageWave { .. }
                            | Effect::ShiftRows {}
                            | Effect::Snowfall { .. }
                            | Effect::Snowball {}
                    )
                }),
                Need::PlayTopSite => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::PlayTopSite { .. })),
                Need::ReplaceSites => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::ReplaceSites { .. })),
                Need::ReturnToHand => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::ReturnToHand { .. })),
                Need::Entered => self.effects.iter().any(|effect| {
                    matches!(
                        effect,
                        Effect::Emerge {} | Effect::Submerge {
                            recipients: CardSet::Target(TargetWord::Entered)
                        }
                    )
                }),
                Need::ReturnSource => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::ReturnSourceToHand {})),
                Need::Surface => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::Surface { .. })),
                Need::SiteTerrain => matches!(
                    self.selection,
                    Some(SelectionSpec::Site {
                        terrain: Some(_),
                        ..
                    })
                ),
                Need::WaterSelection => self
                    .selection
                    .is_some_and(|selection| {
                        selection.relation() == SpatialRelation::SourceBodyOfWater
                    }),
                Need::Step => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::Step { within: StepWithin::BodyOfWater, .. })),
                Need::StepOfUnit => self.effects.iter().any(|effect| {
                    matches!(effect, Effect::Step { within: StepWithin::CloserToSource | StepWithin::AdjacentWaterSite, .. })
                }),
                Need::OpenStep => self.effects.iter().any(|effect| {
                    matches!(
                        effect,
                        Effect::Step {
                            within: StepWithin::Anywhere
                                | StepWithin::AnywhereOrStay
                                | StepWithin::AwayFromSource
                                | StepWithin::OntoSource
                                | StepWithin::FlyToTarget,
                            ..
                        } | Effect::TeleportSource { .. }
                    )
                }),
                Need::LinkSites => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::LinkSites { .. })),
                Need::StepOntoTarget => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::Step { within: StepWithin::OntoTarget, .. })),
                Need::ExcludeSource => self.excludes_source(),
                Need::ExcludeCaster => {
                    self.cohorts().any(|cohort| cohort.exclude_caster)
                        || self.effects.iter().any(|effect| {
                            matches!(
                                effect,
                                Effect::DamageGrid {
                                    exclude_caster: true,
                                    ..
                                }
                            )
                        })
                }
                Need::DisablingDamage => self.effects.iter().any(|effect| {
                    matches!(
                        effect,
                        Effect::Damage {
                            disables: Some(_),
                            ..
                        } | Effect::DamageGrid {
                            disables: Some(_),
                            ..
                        }
                    )
                }),
                Need::Bearer => self.uses_bearer(),
                Need::NamedElement => self.effects.iter().any(|effect| {
                    matches!(
                        effect,
                        Effect::Projectile {
                            element: Some(_),
                            ..
                        }
                    )
                }),
                Need::HealUnits => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::HealUnits { .. })),
                Need::SourceUnit => {
                    self.effects.iter().any(|effect| {
                        matches!(
                            effect,
                            Effect::Strike {
                                striker: Striker::Source,
                                ..
                            } | Effect::Strike {
                                recipients: UnitSet::Source,
                                ..
                            } | Effect::HealUnits {
                                recipients: UnitSet::Source,
                                ..
                            } | Effect::Grant {
                                recipients: UnitSet::Source,
                                ..
                            } | Effect::Step {
                                recipients: UnitSet::Source,
                                ..
                            } | Effect::Teleport { .. }
                                | Effect::TeleportSource { .. }
                        )
                    }) || matches!(
                        self.selection,
                        Some(SelectionSpec::Unit { power: Some(_), .. })
                    )
                }
                Need::May => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::May { .. })),
                Need::SitesNearSource => self.counts_sites_near_source(),
                Need::AdjacentToSource => self.summons_around_source(),
                Need::SiteChoice => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::ChooseSite { .. })),
                Need::FloodSite => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::FloodSite { .. })),
                Need::FloodSites => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::FloodSites { .. })),
                Need::WardSourceSite => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::WardSourceSite {})),
                Need::RaiseCosts => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::RaiseCostsNextTurn { .. })),
                Need::DamageSourceSite => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::DamageSourceSite { .. })),
                Need::ProvideAffinity => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::ProvideAffinity { .. })),
                Need::BreakWards => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::BreakWardsNearby {})),
                Need::SuppressSites => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::SuppressSites { .. })),
                Need::CastFromCollection => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::CastFromCollection { .. })),
                Need::OutsideCards => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::ChooseCard { .. })),
                Need::CastCard => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::CastCard { .. })),
                Need::CastMarkedFromCollection => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::CastMarkedFromCollection { .. })),
                Need::PullApart => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::PullApart { .. })),
                Need::ShieldNearby => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::ShieldNearby {})),
                Need::UseTrapAgain => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::UseTrapAgain { .. })),
                Need::ReactivateGenesis => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::ReactivateGenesis { .. })),
                Need::RollFromCollection => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::RollFromCollection { .. })),
                Need::RaiseDamage => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::RaiseDamageNearby { .. })),
                Need::DrawOrPlaySite => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::DrawOrPlaySite {})),
                Need::DrawHeldSpell => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::DrawHeldSpell {})),
                Need::WhileSource => self.effects.iter().any(|effect| {
                    matches!(
                        effect,
                        Effect::Disable {
                            duration: EffectDuration::WhileSourceInRealm,
                            ..
                        }
                    )
                }),
                Need::UnitsAtNearbySites => self
                    .cohorts()
                    .any(|cohort| cohort.area == UnitArea::SitesNearSource),
                Need::Push => self
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::Push { .. })),
                Need::ForMagic => {
                    self.effects.iter().any(|effect| match effect {
                        Effect::StrikeOwnSite { .. }
                        | Effect::Slide { .. }
            | Effect::FireTrail { .. }
                        | Effect::RearrangeArea {}
                        | Effect::BurrowArea {} => true,
                        Effect::ChooseUnit(spec) => spec.or_disabled_enemy,
                        _ => false,
                    }) || self
                        .cohorts()
                        .any(|cohort| cohort.area == UnitArea::OthersNearChosen)
                }
                Need::MovesFromSite => self.effects.iter().any(|effect| {
                    matches!(
                        effect,
                        Effect::Throw { .. } | Effect::SwapSites { .. } | Effect::CarryForward { .. }
                    )
                }),
                Need::EveryLevel => {
                    self.selection
                        .is_some_and(|selection| selection.relation().reaches_every_level())
                        || self
                            .cohorts()
                            .filter_map(|cohort| cohort.relation)
                            .any(SpatialRelation::reaches_every_level)
                        || self.effects.iter().any(|effect| match effect {
                            Effect::ChooseUnit(spec) => spec.relation.reaches_every_level(),
                            Effect::ChooseLocation { relation } => relation.reaches_every_level(),
                            _ => false,
                        })
                }
                Need::SiteForm => self.effects.iter().any(|effect| {
                    matches!(
                        effect,
                        Effect::TransformSelf { .. } | Effect::PlaceRubble { .. }
                    )
                }),
                Need::ChoiceNearTarget => self.effects.iter().any(|effect| {
                    matches!(effect, Effect::ChooseUnit(spec) if spec.from == ChoiceAnchor::Target)
                }),
            }
        })
    }

    /// Admits the program for one place a card can carry it, by the single table
    /// [`ADMISSION`]. Operation-level limits of a context (a Deathrite's settled steps)
    /// are checked by that context's own parser.
    ///
    /// # Errors
    ///
    /// Returns the first need, in table order, that the context does not provide.
    pub fn admit(&self, entry: EntryContext) -> Result<(), String> {
        for need in self.needs() {
            let row = ADMISSION
                .iter()
                .find(|row| row.need == need)
                .expect("every need has a row");
            if !row.allowed.contains(&entry) {
                return Err(row.refusal.replace("{entry}", entry.name()));
            }
        }
        for effect in &self.effects {
            if let Effect::Special { what } = effect
                && !what.allowed().contains(&entry)
            {
                return Err(format!(
                    "special {what:?} is unsupported for {} programs",
                    entry.name()
                ));
            }
        }
        Ok(())
    }

    /// Whether the program targets a site and only suppresses it.
    fn only_suppresses_target(&self) -> bool {
        self.effects.iter().all(|effect| {
            matches!(
                effect,
                Effect::SuppressSites {
                    sites: SuppressedSites::Target,
                    ..
                }
            )
        })
    }

    /// Whether a step heals the source of all the damage it has, a number only a minion has.
    pub(crate) fn heals_source_by_damage(&self) -> bool {
        self.effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::HealUnits {
                    recipients: UnitSet::Source,
                    amount: HealAmount::Damage { .. },
                }
            )
        })
    }

    /// The minion form this program turns its source into.
    pub(crate) fn source_form(&self) -> Option<&str> {
        self.effects.iter().find_map(|effect| match effect {
            Effect::TransformSelf { form } => Some(form.as_str()),
            _ => None,
        })
    }

    /// Card definitions required by this program, including multiple token kinds.
    pub fn token_references(&self) -> impl Iterator<Item = (&str, TokenRequirement)> {
        self.effects.iter().filter_map(|effect| match effect {
            Effect::SummonToken { token, .. } => Some((token.as_str(), TokenRequirement::Minion)),
            Effect::TransformSelf { form } => Some((form.as_str(), TokenRequirement::Form)),
            Effect::ConjureToken {
                token, placement, ..
            } => Some((
                token.as_str(),
                TokenRequirement::Artifact {
                    carried: *placement == ArtifactTokenPlacement::Carried,
                },
            )),
            _ => None,
        })
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
const fn is_zero(amount: &u8) -> bool {
    *amount == 0
}

fn validate_grant(
    recipients: UnitSet,
    modifier: TemporaryModifierKind,
    amount: u16,
    selection: Option<SelectionSpec>,
    previous_choice: Option<UnitChoiceSpec>,
    bound_sets: &std::collections::BTreeMap<u8, UnitCohort>,
    path: &str,
) -> Result<(), String> {
    if modifier == TemporaryModifierKind::NextStrikeDouble {
        return Err(format!(
            "{path}.modifier next-strike-double is unsupported in authored programs"
        ));
    }
    if matches!(
        modifier,
        TemporaryModifierKind::Power | TemporaryModifierKind::Movement
    ) {
        if !(1..=255).contains(&amount) {
            return Err(format!("{path}.amount must be 1-255 for this modifier"));
        }
    } else if amount != 1 {
        return Err(format!("{path}.amount must be exactly 1 for this modifier"));
    }
    if modifier == TemporaryModifierKind::Silence {
        return Err(format!(
            "{path}.modifier silence is unsupported in authored programs"
        ));
    }
    if matches!(
        modifier,
        TemporaryModifierKind::Airborne
            | TemporaryModifierKind::Ranged
            | TemporaryModifierKind::CannotBeDisabled
            | TemporaryModifierKind::TakesNoDamage
            | TemporaryModifierKind::Lethal
            | TemporaryModifierKind::Spellcaster
    ) && !minion_only(recipients, selection, previous_choice, bound_sets)
        && (modifier, recipients) != (TemporaryModifierKind::Spellcaster, UnitSet::Source)
    {
        return Err(format!("{path}.modifier requires a minion-only recipient"));
    }
    Ok(())
}

fn minion_only(
    recipients: UnitSet,
    selection: Option<SelectionSpec>,
    previous_choice: Option<UnitChoiceSpec>,
    bound_sets: &std::collections::BTreeMap<u8, UnitCohort>,
) -> bool {
    only_kind(recipients, selection, previous_choice, bound_sets) == Some(UnitKind::Minion)
}

/// The one kind of unit the recipients are limited to, if any.
fn only_kind(
    recipients: UnitSet,
    selection: Option<SelectionSpec>,
    previous_choice: Option<UnitChoiceSpec>,
    bound_sets: &std::collections::BTreeMap<u8, UnitCohort>,
) -> Option<UnitKind> {
    match recipients {
        UnitSet::Chosen => previous_choice.and_then(|choice| choice.kind),
        UnitSet::Target => match selection {
            Some(SelectionSpec::Unit { kind, .. }) => kind,
            _ => None,
        },
        UnitSet::Bound(id) => bound_sets.get(&id).and_then(|cohort| cohort.kind),
        UnitSet::Query(cohort) => cohort.kind,
        // A bearer may be an Avatar.
        UnitSet::Bearer | UnitSet::Source => None,
    }
}

fn validate_amount(amount: u16, path: &str, name: &str) -> Result<(), String> {
    if amount == 0 || amount > 255 {
        return Err(format!("{path}.{name} must be 1-255"));
    }
    Ok(())
}

/// Damage can only disable until the source controller's next turn.
fn validate_disabling(disables: Option<EffectDuration>, path: &str) -> Result<(), String> {
    match disables {
        None | Some(EffectDuration::UntilYourNextTurn) => Ok(()),
        Some(_) => Err(format!(
            "{path}.disables only supports until-your-next-turn"
        )),
    }
}

fn validate_relation(relation: SpatialRelation) -> Result<(), String> {
    if matches!(relation, SpatialRelation::Measured(0)) {
        return Err("measured relation must be positive".to_owned());
    }
    if relation == SpatialRelation::SourceBodyOfWater {
        return Err("source-body-of-water is only for a declared unit target".to_owned());
    }
    Ok(())
}

/// A declared target for an ability program.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum SelectionSpec {
    /// A unit target.
    Unit {
        /// Restricts the target to a unit kind, when present.
        #[serde(rename = "unitKind")]
        kind: Option<UnitKind>,
        /// Restricts the target's distance.
        relation: SpatialRelation,
        /// Restricts the target by its power, read now, when present.
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        power: Option<TargetPower>,
        /// Restricts the target to the other player's units, when present.
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        controller: Option<TargetController>,
        /// Leaves the source itself out, for "another" unit.
        #[serde(
            default,
            rename = "excludeSource",
            skip_serializing_if = "std::ops::Not::not"
        )]
        exclude_source: bool,
        /// Restricts the target to a minion that is disabled now, when set.
        #[serde(
            default,
            deserialize_with = "only_true",
            skip_serializing_if = "std::ops::Not::not"
        )]
        disabled: bool,
        /// Also accepts a minion that is Immobile now; goes with `disabled`.
        #[serde(
            default,
            rename = "orImmobile",
            deserialize_with = "only_true",
            skip_serializing_if = "std::ops::Not::not"
        )]
        or_immobile: bool,
        /// Restricts the target to minions with this printed subtype, when present.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subtype: Option<SubtypeName>,
    },
    /// A location target.
    Location {
        /// Restricts the target location's distance.
        relation: SpatialRelation,
        /// Also accepts locations near a matching allied minion.
        #[serde(
            default,
            rename = "orNear",
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_present_unit_filter"
        )]
        or_near: Option<UnitFilter>,
    },
    /// A target site, Rubble included, whoever controls it. The declared location is its
    /// surface, so a `location` query finds the units atop it.
    Site {
        /// Restricts the target site's distance.
        relation: SpatialRelation,
        /// Restricts the target to sites with this terrain now, flooded ones included.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        terrain: Option<SiteTerrain>,
    },
    /// A target minion or artifact. A carried artifact is a target of its own, apart from its
    /// bearer. Only an operation on cards can use it, because an artifact is not a unit.
    MinionOrArtifact {
        /// Restricts the target's distance.
        relation: SpatialRelation,
        /// Restricts a minion, but no artifact, to one that is disabled now, when set.
        #[serde(
            default,
            deserialize_with = "only_true",
            skip_serializing_if = "std::ops::Not::not"
        )]
        disabled: bool,
    },
}

/// Terrain a target site must have.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum SiteTerrain {
    /// A water site.
    Water,
}

/// How a declared target's power compares, when it is declared and again as the program starts.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum TargetPower {
    /// Strictly less than the source's.
    LessThanSource,
}

/// Whose unit a declared target must be.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum TargetController {
    /// A unit the source's controller does not control.
    Enemy,
    /// A unit the source's controller controls.
    Allied,
}

/// Predicates that describe which units match a filter.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UnitFilter {
    /// Required unit kind.
    pub kind: UnitKind,
    /// Required relation to the spell's controller.
    pub controller: ControllerRelation,
    /// Required current subtype.
    pub subtype: SubtypeName,
}

fn deserialize_present_unit_filter<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<UnitFilter>, D::Error> {
    // Deserialize through a JSON object so serde's struct sequence form cannot admit arrays.
    let object = serde_json::Map::<String, serde_json::Value>::deserialize(deserializer)?;
    serde_json::from_value(serde_json::Value::Object(object))
        .map(Some)
        .map_err(serde::de::Error::custom)
}

impl SelectionSpec {
    const fn reaches_through_water(self) -> bool {
        matches!(
            self,
            Self::Unit {
                relation: SpatialRelation::SourceBodyOfWater,
                ..
            }
        )
    }

    const fn relation(self) -> SpatialRelation {
        match self {
            Self::Unit { relation, .. }
            | Self::Location { relation, .. }
            | Self::Site { relation, .. }
            | Self::MinionOrArtifact { relation, .. } => relation,
        }
    }
}

/// What a choice of a unit is measured from.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum ChoiceAnchor {
    /// The source, or the caster of a Magic.
    #[default]
    Source,
    /// The declared location or site, in its own region wherever the source is. Nobody can be
    /// chosen once that target is gone or a Ward protected it.
    Target,
}

impl ChoiceAnchor {
    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde skip predicate signature"
    )]
    fn is_source(&self) -> bool {
        *self == Self::Source
    }
}

/// A unit choice performed during an ability program.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UnitChoiceSpec {
    /// Restricts the chosen unit kind, when present.
    #[serde(default)]
    pub kind: Option<UnitKind>,
    /// Restricts the chosen unit's distance.
    pub relation: SpatialRelation,
    /// Where that distance is measured from.
    #[serde(default, skip_serializing_if = "ChoiceAnchor::is_source")]
    pub from: ChoiceAnchor,
    /// Restricts the choice to allied units.
    #[serde(default)]
    pub allied_only: bool,
    /// Lets a disabled enemy minion be chosen too; goes with `allied_only`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub or_disabled_enemy: bool,
    /// Restricts the choice to Ordinary minions.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ordinary: bool,
    /// Excludes the original realm object owning the ability.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exclude_source: bool,
    /// Restricts the choice further, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<UnitTrait>,
    /// The card says "target": an enemy with Stealth can't be chosen.
    #[serde(
        default,
        deserialize_with = "only_true",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub targets: bool,
    /// Allows declining the choice.
    #[serde(default)]
    pub optional: bool,
    /// Restricts the choice to minions with this printed subtype, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtype: Option<SubtypeName>,
}

/// Something a choosable unit has to be, read as the choice is made.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnitTrait {
    /// With less power than the source.
    WeakerThanSource,
    /// With more power than the declared target.
    StrongerThanTarget,
    /// Damaged.
    Wounded,
    /// Not where the source is.
    Elsewhere,
    /// An enemy minion.
    Enemy,
    /// An Evil minion.
    Evil,
    /// Another unit where the held one is.
    BesideHeld,
    /// Another enemy minion where the held unit is.
    EnemyBesideHeld,
    /// On the source's level, at the square `shot-ahead` came to.
    AtShot,
}

impl UnitChoiceSpec {
    /// Whether the choice is measured from where the source stands.
    pub(crate) fn is_at_source(&self) -> bool {
        self.from == ChoiceAnchor::Source && self.relation != SpatialRelation::Anywhere
    }
}

/// Unit kinds understood by authored selectors.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnitKind {
    /// An avatar.
    Avatar,
    /// A minion.
    Minion,
}

impl UnitKind {
    /// Returns the stable event label for this unit kind.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Avatar => "avatar",
            Self::Minion => "minion",
        }
    }
}

/// A spatial relationship used by selectors.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", try_from = "RelationSpelling")]
pub enum SpatialRelation {
    /// Any legal distance.
    Anywhere,
    /// Within the nearby range.
    Nearby,
    /// An adjacent square.
    Adjacent,
    /// The anchor's own location.
    Here,
    /// A bounded measured range.
    Measured(u8),
    /// Every region of the whole body of water the source is in; nowhere when it is in none.
    SourceBodyOfWater,
    /// The source's own site and those bordering it, at every level; never the void.
    AdjacentSites,
    /// The sites bordering the source's own, at every level; only for a declared location.
    BorderingSites,
    /// The source's own site, at every level.
    SourceSite,
    /// The sites with `isRiver` joined edge to edge with the source's own, itself included, at
    /// every level.
    SourceRivers,
}

impl SpatialRelation {
    /// Whether it reaches above and below each site alike, wherever the source is.
    pub(crate) const fn reaches_every_level(self) -> bool {
        matches!(
            self,
            Self::AdjacentSites | Self::BorderingSites | Self::SourceSite | Self::SourceRivers
        )
    }
}

/// The only spellings of a relation: a word, or `{"measured": n}`. The derived enum reader
/// would also take a word as an object, such as `{"nearby": null}`.
#[derive(Deserialize)]
#[serde(
    untagged,
    expecting = "relation must be anywhere, nearby, adjacent or {\"measured\": 1-255}"
)]
enum RelationSpelling {
    Word(String),
    Measured(MeasuredRelation),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MeasuredRelation {
    measured: u8,
}

impl TryFrom<RelationSpelling> for SpatialRelation {
    type Error = String;

    fn try_from(spelling: RelationSpelling) -> Result<Self, String> {
        match spelling {
            RelationSpelling::Word(word) => match word.as_str() {
                "anywhere" => Ok(Self::Anywhere),
                "nearby" => Ok(Self::Nearby),
                "adjacent" => Ok(Self::Adjacent),
                "here" => Ok(Self::Here),
                "source-body-of-water" => Ok(Self::SourceBodyOfWater),
                "adjacent-sites" => Ok(Self::AdjacentSites),
                "bordering-sites" => Ok(Self::BorderingSites),
                "source-site" => Ok(Self::SourceSite),
                "source-rivers" => Ok(Self::SourceRivers),
                _ => Err(format!("unknown relation `{word}`")),
            },
            RelationSpelling::Measured(range) => Ok(Self::Measured(range.measured)),
        }
    }
}

/// The area from which a query derives its units.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum UnitArea {
    /// The source unit's location, footprint, and region.
    Source,
    /// The active declared location.
    Location,
    /// Every region of the site chosen by a preceding `choose-site`.
    ChosenSite,
    /// The location where the last projectile hit; nobody when it hit nothing.
    Impact,
    /// Every region of the whole body of water the source is in; nobody when it is in none.
    SourceBodyOfWater,
    /// Every region of the source's own square and of each site near it.
    SitesNearSource,
    /// The surface right above a source that is under a site; only for continuous effects.
    AboveSource,
    /// Every region of the sites near the unit chosen by the last `choose-unit`, its own
    /// included, without that unit.
    OthersNearChosen,
    /// The whole realm, optionally restricted to one region.
    Realm {
        /// The region to include, or every region when absent.
        #[serde(default)]
        region: Option<crate::board::Region>,
    },
}

impl UnitArea {
    /// Whether the area is measured from where the source stands.
    fn is_at_source(self) -> bool {
        matches!(
            self,
            Self::Source | Self::SourceBodyOfWater | Self::SitesNearSource
        )
    }
}

/// A controller relation used by a unit query.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum ControllerRelation {
    /// Either controller.
    #[default]
    Any,
    /// The source controller's units.
    Allied,
    /// Units controlled by the opposing seat.
    Enemy,
}

/// A keyword that a unit query can ask about. Only printed facts can answer it, so one that an
/// effect can also grant needs its own reading before it joins this list.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum QueryKeyword {
    /// Submerge.
    Submerge,
}

/// A bounded query describing a recipient cohort.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a separate field of the card data"
)]
pub struct UnitCohort {
    /// The area from which units are selected.
    pub area: UnitArea,
    /// Expands an anchored area using the shared selection geometry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relation: Option<SpatialRelation>,
    /// Restricts the query to a unit kind, when present.
    #[serde(default)]
    pub kind: Option<UnitKind>,
    /// Restricts the query by controller.
    #[serde(default)]
    pub controller: ControllerRelation,
    /// Excludes the source unit from the result.
    #[serde(default)]
    pub exclude_source: bool,
    /// Excludes the unit that cast the Magic, by its recorded realm identity.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exclude_caster: bool,
    /// Restricts the query to minions with this printed subtype, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtype: Option<SubtypeName>,
    /// Widens `subtype` to minions with either printed subtype ("Demon or Undead").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub or_subtype: Option<SubtypeName>,
    /// Restricts the query to minions that do not have this keyword now, when present. One that
    /// lost a printed keyword to Silence or Disable does not have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub without_keyword: Option<QueryKeyword>,
    /// Restricts the query to minions that are disabled now, when set.
    #[serde(
        default,
        deserialize_with = "only_true",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub disabled: bool,
    /// Restricts the query to units that are untapped now, when set.
    #[serde(
        default,
        deserialize_with = "only_true",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub untapped: bool,
    /// Set only by the lowering of a legacy fact, never by card data: a minion without a
    /// subtype list then answers Demon, Mortal and Undead from its legacy flags, where an
    /// absent flag means no. An authored query always requires the subtype list.
    #[serde(skip)]
    pub legacy_subtype_flags: bool,
}

impl Effect {
    /// Whether this operation reads the declared unit target.
    fn uses_target(&self) -> bool {
        match self {
            Self::Damage { recipients, .. }
            | Self::Untap { recipients }
            | Self::Tap { recipients }
            | Self::SkipNextUntap { recipients }
            | Self::HealUnits { recipients, .. }
            | Self::Banish { recipients }
            | Self::Destroy { recipients }
            | Self::Grant { recipients, .. }
            | Self::GiveStealth { recipients }
            | Self::GiveWard { recipients }
            | Self::Pull { recipients, .. }
            | Self::Step { recipients, .. }
            | Self::Disable { recipients, .. } => *recipients == UnitSet::Target,
            Self::Strike {
                striker,
                recipients,
                die: _,
            } => *striker == Striker::Target || *recipients == UnitSet::Target,
            Self::Teleport { .. } | Self::SwapSites { .. } | Self::CarryForward { .. } => true,
            Self::SummonToken { destination, .. } | Self::ConjureToken { destination, .. } => {
                *destination == TokenDestination::Target
            }
            Self::Submerge { recipients } | Self::DestroyCards { recipients } => {
                matches!(recipients, CardSet::Target(TargetWord::Target))
            }
            Self::Draw { .. }
            | Self::DrawCard { .. }
            | Self::Heal { .. }
            | Self::LoseLife { .. }
            | Self::Mill { .. }
            | Self::If { .. }
            | Self::May { .. }
            | Self::BindUnitSet { .. }
            | Self::ChooseLocation { .. }
            | Self::ChooseDirection { .. }
            | Self::Projectile { .. }
            | Self::DamageGrid { .. }
            | Self::ReplaceSites { .. }
            | Self::ChooseSite { .. }
            | Self::FloodSite { .. }
            | Self::DestroySource { .. }
            | Self::Emerge {}
            | Self::SacrificeSource {}
            | Self::ScorchSurface { .. }
            | Self::MoveSourceWest {}
            | Self::CastFromCollection { .. }
            | Self::CastMarkedFromCollection { .. }
            | Self::PullApart { .. }
            | Self::ReactivateGenesis { .. }
            | Self::UseTrapAgain { .. }
            | Self::ShieldNearby {}
            | Self::RollFromCollection { .. }
            | Self::FireTrail { .. }
            | Self::RearrangeArea {}
            | Self::WardSourceSite {}
            | Self::BurrowArea {}
            | Self::StrikeOwnSite { .. }
            | Self::Push { .. }
            | Self::Slide { .. }
            | Self::DamageWave { .. }
            | Self::ShiftRows {}
            | Self::Snowfall { .. }
            | Self::Snowball {}
            | Self::Throw { .. }
            | Self::FloodSites { .. }
            | Self::SuppressSites { .. }
            | Self::RaiseDamageNearby { .. }
            | Self::TeleportSource { .. }
            | Self::BreakWardsNearby {}
            | Self::Special { .. }
            | Self::ChooseCard { .. }
            | Self::BringInCard { .. }
            | Self::MoveCard { .. }
            | Self::CastCard { .. }
            | Self::DamageSourceSite { .. }
            | Self::RaiseCostsNextTurn { .. }
            | Self::ProvideAffinity { .. }
            | Self::LinkSites { .. }
            | Self::DrawOrPlaySite {}
            | Self::DrawHeldSpell {}
            | Self::ReturnSourceToHand {}
            | Self::ReturnToHand { .. }
            | Self::SacrificeSite { .. }
            | Self::PlayTopSite { .. }
            | Self::TransformSelf { .. }
            | Self::PlaceRubble { .. }
            | Self::Surface { .. } => false,
            Self::ChooseUnit(spec) => spec.from == ChoiceAnchor::Target,
        }
    }

    /// Whether executing this operation asks where the source is at that moment.
    fn needs_source_location(&self) -> bool {
        let at_source = |recipients: &UnitSet| matches!(recipients, UnitSet::Query(query) if query.area.is_at_source());
        match self {
            Self::Damage {
                recipients, amount, ..
            } => {
                at_source(recipients)
                    || matches!(amount, Quantity::Count { count } if count.area.is_at_source())
            }
            Self::Untap { recipients }
            | Self::Tap { recipients }
            | Self::SkipNextUntap { recipients }
            | Self::HealUnits { recipients, .. }
            | Self::Banish { recipients }
            | Self::Destroy { recipients }
            | Self::Grant { recipients, .. }
            | Self::GiveStealth { recipients }
            | Self::GiveWard { recipients }
            | Self::Strike { recipients, .. }
            | Self::Pull { recipients, .. }
            | Self::Step { recipients, .. }
            | Self::Disable { recipients, .. } => at_source(recipients),
            Self::If {
                condition:
                    Condition::TargetDeclared(_)
                    | Condition::SourceSurfaced(_)
                    | Condition::OpponentHoldsMoreCards(_)
                    | Condition::FewerSitesThanOpponent(_)
                    | Condition::SourceCarriesArtifact(_)
                    | Condition::SiteChosen(_)
                    | Condition::SiteSacrificed(_),
                ..
            } => false,
            Self::BindUnitSet { query, .. }
            | Self::If {
                condition: Condition::Exists { query, .. } | Condition::TotalPower { query, .. },
                ..
            } => query.area.is_at_source(),
            // A token carried by a departed source is simply not made.
            Self::ConjureToken {
                placement: ArtifactTokenPlacement::Carried,
                ..
            } => false,
            Self::SummonToken { destination, .. } | Self::ConjureToken { destination, .. } => {
                matches!(
                    destination,
                    TokenDestination::Source
                        | TokenDestination::EachAdjacentToSource
                        | TokenDestination::EachBorderingSource
                )
            }
            Self::ChooseLocation { relation } => *relation != SpatialRelation::Anywhere,
            Self::ChooseUnit(spec) => spec.is_at_source(),
            Self::ChooseSite { .. } | Self::ChooseDirection { .. } | Self::Projectile { .. } => {
                true
            }
            Self::DamageGrid { anchor, .. } => {
                matches!(anchor, GridAnchor::ShotOrigin | GridAnchor::Source)
            }
            Self::SuppressSites {
                sites: SuppressedSites::NearSource | SuppressedSites::Source,
                ..
            } => true,
            Self::RaiseDamageNearby { .. }
            | Self::TeleportSource { .. }
            | Self::BreakWardsNearby {}
            | Self::Special { .. }
            | Self::ChooseCard { .. }
            | Self::BringInCard { .. }
            | Self::MoveCard { .. }
            | Self::CastCard { .. }
            | Self::DamageSourceSite { .. }
            | Self::RaiseCostsNextTurn { .. }
            | Self::ProvideAffinity { .. }
            | Self::LinkSites { .. }
            | Self::ReplaceSites { .. } => true,
            Self::Teleport { .. } | Self::SwapSites { .. } | Self::CarryForward { .. } => true,
            Self::DestroyCards { recipients } => matches!(
                recipients,
                CardSet::Query {
                    query: CardQuery {
                        area: CardArea::NearSource,
                        ..
                    }
                }
            ),
            Self::TransformSelf { .. } | Self::PlaceRubble { .. } => true,
            Self::FloodSite { .. }
            | Self::DestroySource { .. }
            | Self::Emerge {}
            | Self::SacrificeSource {}
            | Self::ScorchSurface { .. }
            | Self::MoveSourceWest {}
            | Self::CastFromCollection { .. }
            | Self::CastMarkedFromCollection { .. }
            | Self::PullApart { .. }
            | Self::ReactivateGenesis { .. }
            | Self::UseTrapAgain { .. }
            | Self::ShieldNearby {}
            | Self::RollFromCollection { .. }
            | Self::FireTrail { .. }
            | Self::RearrangeArea {}
            | Self::WardSourceSite {}
            | Self::BurrowArea {}
            | Self::StrikeOwnSite { .. }
            | Self::Push { .. }
            | Self::Slide { .. }
            | Self::DamageWave { .. }
            | Self::ShiftRows {}
            | Self::Snowfall { .. }
            | Self::Snowball {}
            | Self::Throw { .. }
            | Self::FloodSites { .. }
            | Self::SuppressSites {
                sites: SuppressedSites::Target,
                ..
            }
            | Self::DrawOrPlaySite {}
            | Self::DrawHeldSpell {}
            | Self::Submerge { .. }
            | Self::ReturnToHand { .. }
            | Self::SacrificeSite { .. }
            | Self::PlayTopSite { .. }
            | Self::ReturnSourceToHand {}
            | Self::Surface { .. }
            | Self::May { .. }
            | Self::Heal { .. }
            | Self::Mill { .. }
            | Self::LoseLife { .. }
            | Self::Draw { .. }
            | Self::DrawCard { .. } => false,
        }
    }
}

/// A player named relative to the source's controller, without targeting.
#[derive(Default, Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlayerRef {
    /// The source's controller.
    #[default]
    Controller,
    /// The source controller's opponent.
    Opponent,
}

impl PlayerRef {
    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde skip predicate signature"
    )]
    fn is_controller(&self) -> bool {
        *self == Self::Controller
    }
}

/// The players an untargeted effect applies to.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlayerSet {
    /// The source's controller.
    Controller,
    /// The source controller's opponent.
    Opponent,
    /// Both players, North before South.
    Each,
}

/// A printed subtype name carried inline so that selectors stay `Copy`.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct SubtypeName {
    bytes: [u8; Self::MAX_LEN],
    len: u8,
}

impl SubtypeName {
    /// The longest admitted subtype name, in bytes.
    pub const MAX_LEN: usize = 32;

    /// Admits a nonempty subtype name of at most [`Self::MAX_LEN`] bytes.
    ///
    /// # Errors
    /// Returns the violated length bound.
    pub fn new(name: &str) -> Result<Self, String> {
        if name.is_empty() || name.len() > Self::MAX_LEN {
            return Err(format!("subtype must be 1-{} bytes", Self::MAX_LEN));
        }
        let mut bytes = [0; Self::MAX_LEN];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        let len = u8::try_from(name.len()).map_err(|_| "subtype is too long".to_owned())?;
        Ok(Self { bytes, len })
    }

    /// Returns the subtype name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.len)])
            .expect("constructed from a valid string")
    }
}

impl std::fmt::Debug for SubtypeName {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.as_str().fmt(formatter)
    }
}

impl Serialize for SubtypeName {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for SubtypeName {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        Self::new(&name).map_err(serde::de::Error::custom)
    }
}

/// Continuous rules that only a card or two have.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StaticSpecial {
    /// Minions below the sites near the source die.
    KillBelowNear,
    /// Nothing moves, destroys or modifies the site the source is at.
    FixOwnSite,
    /// The opponent can't destroy sites near the source.
    SpareNearSites,
    /// The first attack each turn by a unit that started at the source can't be defended.
    UndefendedFirstAttack,
    /// No projectile comes in from another square.
    StopProjectiles,
    /// No enemy projectile comes into the source's square or leaves from it.
    StopEnemyProjectiles,
    /// The source's other allies can't enter its site.
    BarAllies,
    /// No minion is summoned here or to the square directly in front.
    BarSummonsAhead,
    /// Minions can't step out of the void onto a site of the same connected land.
    BarVoidExit,
    /// Allies near the source can't be submerged.
    KeepNearAlliesDry,
    /// Nothing the opponent does moves allies near the source.
    HoldNearAllies,
    /// Nothing but a Ward changes the source: no mark, keyword, power, silence or disable.
    Unchangeable,
    /// Ordinary cards can't target or damage the source.
    ShunOrdinary,
    /// The source is a Spellcaster for spells that need no fire.
    CastAllButFire,
    /// The source is a Spellcaster for spells that are not Ordinary.
    CastAllButOrdinary,
    /// Avatars inside can't leave, heal or be defended.
    TrapAvatars,
    /// The controller's first spell each turn that is a Knight costs one less.
    FirstKnightCheaper,
    /// The source is Lethal to Evil minions.
    LethalToEvil,
    /// The source's other allies hit an undefended site they attack for three more.
    AlliesBreakSites,
    /// Each site with an Evil minion on it costs its controller one life at the end of their turn.
    EvilCostsLife,
    /// Other minions at rest at the source's place and those beside it are disabled.
    GazeBeside,
    /// Nothing but a sacrifice makes the source leave the realm.
    Enduring,
    /// When its bearer would die, it is fully healed and the source is banished instead.
    DiesForBearer,
    /// Prevents all damage to allies at its place. One hit of three or more destroys the source.
    Barricade,
}

impl StaticSpecial {
    /// The cards it has been worked out for.
    const fn hosts(self) -> &'static [StaticHost] {
        match self {
            Self::KillBelowNear
            | Self::UndefendedFirstAttack
            | Self::StopProjectiles
            | Self::BarSummonsAhead
            | Self::EvilCostsLife
            | Self::BarVoidExit => &[StaticHost::Site],
            Self::DiesForBearer | Self::Barricade => &[StaticHost::Artifact],
            Self::FixOwnSite
            | Self::SpareNearSites
            | Self::StopEnemyProjectiles
            | Self::BarAllies
            | Self::KeepNearAlliesDry
            | Self::HoldNearAllies
            | Self::Unchangeable
            | Self::ShunOrdinary
            | Self::CastAllButFire
            | Self::LethalToEvil
            | Self::AlliesBreakSites
            | Self::GazeBeside
            | Self::Enduring
            | Self::CastAllButOrdinary => &[StaticHost::Minion],
            Self::TrapAvatars => &[StaticHost::Aura],
            Self::FirstKnightCheaper => &[StaticHost::Avatar],
        }
    }
}

/// Operations that only a card or two ask for.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Special {
    /// Pushes everything atop sites one square in the chosen direction, all at once.
    PushAll,
    /// Slides every unit at a land site of the source's column one square in the chosen
    /// direction, all at once.
    SlideColumn,
    /// Teleports the chosen unit to the source, and then asks for the next one.
    RecallChosen,
    /// Moves the declared target to the source's place, as a forced move.
    HaulTarget,
    /// Sets the chosen direction to the one that leads away from the controller's own edge.
    FaceForward,
    /// The source takes one step of its own in the chosen direction. If it cannot, the program
    /// ends.
    Advance,
    /// The source goes underground where it is.
    BurrowSource,
    /// Keeps the chosen site in mind for `swap-held-site`.
    HoldSite,
    /// Exchanges the held site with the one chosen since.
    SwapHeldSite,
    /// The opponent discards one random card.
    OpponentDiscardsRandom,
    /// The player of each Avatar near the source discards one random card.
    NearAvatarsDiscardRandom,
    /// Takes one random spell from the opponent's hand. The source keeps it until it leaves the
    /// realm, and then its owner has it back.
    StealRandomSpell,
    /// Destroys one random artifact in the realm.
    DestroyRandomArtifact,
    /// Destroys every minion, artifact, Aura and site.
    DestroyEverything,
    /// Destroys every minion, artifact, Aura and site that is Unique or Elite.
    DestroyNoble,
    /// Destroys every minion and artifact below a site.
    DestroyBelow,
    /// Destroys every Weapon and Armor near the source, on its level.
    DestroyArmsNear,
    /// Banishes the chosen site. What was there is in the void then.
    BanishSite,
    /// Shuffles the chosen card into its owner's deck, and then asks for the next one.
    ShuffleInCard,
    /// Keeps the card the opponent chose in mind for `raise-both`.
    HoldCard,
    /// The held card enters at the source under the opponent, and the one chosen since under the
    /// controller, together.
    RaiseBoth,
    /// Whoever chose the card in the realm sacrifices it.
    SacrificeCard,
    /// The same; but if none was chosen, the next two operations are skipped.
    SacrificeCardOrSkip,
    /// The same; and then the program ends, unless none was chosen.
    SacrificeCardThenDone,
    /// The program ends here. After a `may` this makes what follows its alternative.
    Done,
    /// The program ends here if the last `choose-unit` found a unit.
    DoneIfChosen,
    /// The program ends here if no unit was chosen.
    DoneUnlessChosen,
    /// The program ends here unless three minions lie in the controller's cemetery.
    DoneUnlessThreeDead,
    /// The controller draws one spell for each minion in the void.
    DrawPerVoidMinion,
    /// The controller draws a card for each Unique minion they control.
    DrawPerUniqueAlly,
    /// The controller draws a card for each rarity found among the minions they control.
    DrawPerRarity,
    /// The controller draws a card for each differently named Undead minion and Instrument
    /// near the caster.
    DrawPerUndeadOrInstrument,
    /// Every player draws one spell for each Faerie in the realm.
    EachDrawsPerFaerie,
    /// Every player loses 1 life for each Evil minion they control or have in their cemetery.
    LosePerEvil,
    /// Every Avatar is healed to its most life.
    FillLife,
    /// The most life of every Avatar is halved, rounded up.
    HalveMostLife,
    /// The controller shuffles their spellbook.
    ShuffleSpellbook,
    /// The opponent shows their hand.
    RevealOpponentHand,
    /// The opponent shows their top spell. A minion counts as the chosen card then, and
    /// anything else goes to the bottom.
    RevealTopSpell,
    /// The controller looks at their top seven spells, for `choose-card` from `looked`.
    LookTopSeven,
    /// The chosen card goes to the hand, and no other of its name can follow. If none was
    /// chosen, the program goes on with its last operation.
    TakeLooked,
    /// What is left of the cards looked at goes to the bottom of the spellbook.
    LookedToBottom,
    /// The held card goes to the collection, and the one chosen since to the hand.
    TradeHeldCard,
    /// The controller pays one mana. Behind a `may` that is offered only to who has it.
    PayOne,
    /// Keeps the chosen unit in mind for `fight-held`.
    HoldUnit,
    /// The held unit and the one chosen since fight each other.
    FightHeld,
    /// The site the chosen unit is at gains a Ward.
    WardChosenSite,
    /// The site the chosen unit is at turns into the chosen card, whoever controls it.
    TransformChosenSite,
    /// The controller pays for their next spell this turn with life.
    LifePaysNextSpell,
    /// The controller's next Dragon this turn is free if cast to where the source is.
    HostNextDragon,
    /// The controller gains one mana.
    GainOneMana,
    /// The controller shows and draws their top spell, and the source takes its cost in damage.
    DrawShownForPain,
    /// The card that lent the ability goes to the target, which it destroys.
    ThrowLender,
    /// Rolls a 20-sided die. From 14 on, the minion that lent the ability is banished and the
    /// controller draws three spells.
    RollForSpells,
    /// Destroys the chosen card in the realm.
    DestroyChosenCard,
    /// Banishes the chosen artifact in the realm.
    BanishChosenArtifact,
    /// Goes on to the next square in the chosen direction, for a choice `at-shot`. At the edge
    /// of the realm the program ends.
    ShotAhead,
    /// Moves the unit the last projectile hit to the source's place, and it is the chosen one.
    HaulHit,
    /// Both Avatars sacrifice all their minions and keep one power for each.
    SacrificeAllForPower,
    /// The held card and the one chosen since are discarded together.
    DiscardBoth,
    /// Asks the last optional `choose-unit` again, as long as the unit chosen has gone from
    /// where the source is.
    AskAgain,
    /// The source has one random thing this turn: Airborne, Ranged, Lethal or three more power.
    RandomBoon,
    /// The controller's Evil, Spirit and Spellcaster units have Airborne and one more power
    /// this turn.
    WitchingHour,
    /// The controller takes control of every enemy minion near the source that has a Ward.
    TakeWardedNear,
    /// The Genesis ability of the chosen site triggers again.
    SetOffGenesis,
    /// The source untaps.
    UntapSource,
    /// The next strike this turn by an ally of the controller deals double damage.
    DoubleNextStrike,
    /// The source, a minion, is sacrificed. This can be all its ability costs.
    SacrificeSelf,
    /// The controller looks at their next five spells.
    LookNextFive,
    /// What is left of them goes to the bottom in random order.
    LookedToBottomShuffled,
}

impl Special {
    /// Whether it asks which card lent the ability to the unit that uses it.
    pub(crate) const fn needs_lender(self) -> bool {
        matches!(self, Self::ThrowLender | Self::RollForSpells)
    }

    /// Whether the controller draws so many cards, from either deck.
    pub(crate) const fn counts_draws(self) -> bool {
        matches!(
            self,
            Self::DrawPerUniqueAlly | Self::DrawPerRarity | Self::DrawPerUndeadOrInstrument
        )
    }

    /// Where it has been worked out.
    const fn allowed(self) -> &'static [EntryContext] {
        use EntryContext::{Activated, Deathrite, Genesis, Magic, SiteGenesis, TurnEnd, TurnStart};
        match self {
            Self::OpponentDiscardsRandom => &[Deathrite],
            Self::NearAvatarsDiscardRandom | Self::BanishSite => &[TurnEnd],
            Self::StealRandomSpell | Self::DestroyRandomArtifact => &[Genesis],
            Self::DestroyEverything
            | Self::DestroyNoble
            | Self::DestroyBelow
            | Self::ShuffleInCard
            | Self::SacrificeCard
            | Self::SacrificeCardOrSkip
            | Self::DrawPerUniqueAlly
            | Self::DrawPerRarity
            | Self::DrawPerUndeadOrInstrument
            | Self::FillLife
            | Self::HalveMostLife
            | Self::LookTopSeven
            | Self::TakeLooked
            | Self::LookedToBottom
            | Self::WardChosenSite
            | Self::TransformChosenSite => &[Magic],
            Self::PayOne => &[Genesis, SiteGenesis],
            Self::LifePaysNextSpell => &[Magic],
            Self::HostNextDragon
            | Self::GainOneMana
            | Self::DrawShownForPain
            | Self::ThrowLender
            | Self::RollForSpells
            | Self::DestroyChosenCard
            | Self::BanishChosenArtifact
            | Self::HaulHit
            | Self::ShotAhead => &[Activated],
            Self::SacrificeAllForPower | Self::DiscardBoth => &[Magic],
            Self::AskAgain => &[TurnEnd],
            Self::RandomBoon => &[TurnStart],
            Self::WitchingHour => &[Magic],
            Self::SacrificeSelf => &[Activated],
            Self::SetOffGenesis | Self::UntapSource | Self::DoneUnlessChosen => &[Genesis],
            Self::DoubleNextStrike => &[Magic],
            Self::TakeWardedNear => &[Genesis],
            Self::LookNextFive | Self::LookedToBottomShuffled => &[Deathrite],
            Self::HoldUnit | Self::FightHeld => &[Genesis, Activated],
            Self::SacrificeCardThenDone
            | Self::DoneIfChosen
            | Self::DrawPerVoidMinion
            | Self::LosePerEvil => &[Genesis],
            Self::Done => &[Genesis, SiteGenesis, TurnStart, Activated],
            Self::ShuffleSpellbook => &[Genesis, Activated],
            Self::EachDrawsPerFaerie => &[TurnStart],
            Self::DoneUnlessThreeDead | Self::RevealTopSpell => &[TurnEnd],
            Self::RevealOpponentHand | Self::TradeHeldCard => &[SiteGenesis],
            Self::DestroyArmsNear | Self::RaiseBoth => &[SiteGenesis],
            Self::HoldCard => &[SiteGenesis, Magic],
            Self::PushAll | Self::RecallChosen => &[Magic],
            Self::SlideColumn => &[SiteGenesis],
            Self::HaulTarget => &[Genesis],
            Self::FaceForward | Self::Advance => &[Genesis, Activated],
            Self::BurrowSource => &[TurnEnd],
            Self::HoldSite | Self::SwapHeldSite => &[Activated],
        }
    }

    /// What has to come before it.
    fn prepared(self, earlier: &[Effect], selection: Option<SelectionSpec>) -> bool {
        let directed = || {
            earlier.iter().any(|effect| {
                matches!(
                    effect,
                    Effect::ChooseDirection { .. }
                        | Effect::Special {
                            what: Self::FaceForward
                        }
                )
            })
        };
        let card = || match earlier.last() {
            Some(Effect::ChooseCard {
                from,
                cards,
                optional,
                by_opponent,
            }) => Some((*from, cards.kind, *optional, *by_opponent)),
            _ => None,
        };
        match self {
            Self::OpponentDiscardsRandom
            | Self::NearAvatarsDiscardRandom
            | Self::StealRandomSpell
            | Self::DestroyRandomArtifact
            | Self::DestroyEverything
            | Self::DestroyNoble
            | Self::DestroyBelow
            | Self::DestroyArmsNear
            | Self::Done
            | Self::DoneUnlessThreeDead
            | Self::DrawPerVoidMinion
            | Self::DrawPerUniqueAlly
            | Self::DrawPerRarity
            | Self::DrawPerUndeadOrInstrument
            | Self::EachDrawsPerFaerie
            | Self::LosePerEvil
            | Self::FillLife
            | Self::HalveMostLife
            | Self::ShuffleSpellbook
            | Self::RevealOpponentHand
            | Self::RevealTopSpell
            | Self::LookTopSeven
            | Self::LifePaysNextSpell
            | Self::HostNextDragon
            | Self::GainOneMana
            | Self::DrawShownForPain
            | Self::RollForSpells
            | Self::SacrificeAllForPower
            | Self::RandomBoon
            | Self::WitchingHour
            | Self::SacrificeSelf
            | Self::UntapSource
            | Self::DoubleNextStrike
            | Self::TakeWardedNear
            | Self::LookNextFive
            | Self::LookedToBottomShuffled
            | Self::LookedToBottom => true,
            Self::ThrowLender => matches!(
                selection,
                Some(SelectionSpec::Unit {
                    kind: Some(UnitKind::Minion),
                    ..
                })
            ),
            Self::DestroyChosenCard => {
                matches!(card(), Some((CardZone::WallsAndMonumentsBeside, ..)))
            }
            Self::BanishChosenArtifact => matches!(
                card(),
                Some((CardZone::AnyRealm, Some(FilterKind::Artifact), _, false))
            ),
            Self::ShotAhead => directed(),
            Self::HaulHit => matches!(earlier.last(), Some(Effect::Projectile { .. })),
            Self::DiscardBoth => {
                matches!(card(), Some((CardZone::Hand, _, false, true)))
                    && matches!(
                        earlier,
                        [
                            ..,
                            Effect::Special {
                                what: Self::HoldCard
                            },
                            _
                        ]
                    )
            }
            Self::AskAgain => matches!(
                earlier,
                [
                    ..,
                    Effect::ChooseUnit(UnitChoiceSpec {
                        optional: true,
                        relation: SpatialRelation::Here,
                        ..
                    }),
                    Effect::Push { .. }
                ]
            ),
            Self::PayOne => matches!(earlier.last(), Some(Effect::May { .. })),
            Self::FightHeld => {
                matches!(earlier.last(), Some(Effect::ChooseUnit(_)))
                    && earlier.iter().any(|effect| {
                        matches!(
                            effect,
                            Effect::Special {
                                what: Self::HoldUnit
                            }
                        )
                    })
            }
            Self::TransformChosenSite => {
                matches!(
                    card(),
                    Some((CardZone::Collection, Some(FilterKind::Site), _, false))
                ) && earlier
                    .iter()
                    .any(|effect| matches!(effect, Effect::ChooseUnit(_)))
            }
            Self::DoneIfChosen | Self::DoneUnlessChosen | Self::HoldUnit | Self::WardChosenSite => {
                earlier
                    .iter()
                    .any(|effect| matches!(effect, Effect::ChooseUnit(_)))
            }
            Self::TakeLooked => matches!(card(), Some((CardZone::Looked, _, true, false))),
            Self::TradeHeldCard => {
                matches!(card(), Some((CardZone::CollectionLikeHeld, _, _, false)))
            }
            Self::BanishSite | Self::SetOffGenesis => earlier
                .iter()
                .any(|effect| matches!(effect, Effect::ChooseSite { .. })),
            Self::ShuffleInCard => {
                matches!(card(), Some((from, _, true, false)) if from != CardZone::OwnRealm)
            }
            Self::HoldCard => matches!(
                card(),
                Some((_, Some(FilterKind::Minion), _, true) | (CardZone::Hand, _, _, false))
            ),
            Self::RaiseBoth => {
                matches!(card(), Some((_, Some(FilterKind::Minion), _, false)))
                    && earlier.iter().any(|effect| {
                        matches!(
                            effect,
                            Effect::Special {
                                what: Self::HoldCard
                            }
                        )
                    })
            }
            Self::SacrificeCard | Self::SacrificeCardOrSkip | Self::SacrificeCardThenDone => {
                matches!(card(), Some((CardZone::OwnRealm, ..)))
            }
            Self::PushAll | Self::SlideColumn | Self::Advance => directed(),
            Self::RecallChosen => matches!(
                earlier,
                [
                    ..,
                    Effect::ChooseUnit(UnitChoiceSpec {
                        optional: true,
                        only: Some(UnitTrait::Elsewhere),
                        ..
                    })
                ]
            ),
            Self::HaulTarget => matches!(
                selection,
                Some(SelectionSpec::Unit {
                    kind: Some(UnitKind::Minion),
                    ..
                })
            ),
            Self::FaceForward | Self::BurrowSource => true,
            Self::HoldSite => matches!(earlier.last(), Some(Effect::ChooseSite { .. })),
            Self::SwapHeldSite => {
                matches!(earlier.last(), Some(Effect::ChooseSite { .. }))
                    && earlier.iter().any(|effect| {
                        matches!(
                            effect,
                            Effect::Special {
                                what: Self::HoldSite
                            }
                        )
                    })
            }
        }
    }
}

/// A condition evaluated when its operation executes.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Condition {
    /// At least `at_least` distinct units match the query.
    #[serde(rename_all = "camelCase")]
    Exists {
        /// The units to look for.
        query: UnitCohort,
        /// The smallest number of matches that satisfies the condition.
        at_least: u8,
    },
    /// The powers of the minions that match the query add up to at least `at_least`.
    #[serde(rename_all = "camelCase")]
    TotalPower {
        /// The minions added up.
        query: UnitCohort,
        /// The smallest total that satisfies the condition.
        at_least: u8,
    },
    /// Whether the controller declared the optional target. It stays declared when it is later
    /// gone, illegal or protected. A program that asks this goes on without a target; any other
    /// is skipped whole when none is declared.
    TargetDeclared(bool),
    /// Whether the last `surface` step of this program moved its source. What happens to the
    /// source afterwards does not change the answer.
    SourceSurfaced(bool),
    /// Whether the last `choose-site` of this program found a site to choose.
    SiteChosen(bool),
    /// Whether the last `sacrifice-site` of the source's own site did sacrifice it.
    SiteSacrificed(bool),
    /// Whether the opponent holds more cards than the source's controller.
    OpponentHoldsMoreCards(bool),
    /// Whether the source's controller controls fewer sites than the opponent.
    FewerSitesThanOpponent(bool),
    /// Whether the source carries an artifact.
    SourceCarriesArtifact(bool),
}

/// An amount that is either printed or computed when its operation executes.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Quantity {
    /// A printed constant.
    Fixed(u16),
    /// The number of distinct units matching a query when the operation executes.
    Count {
        /// The units to count.
        count: UnitCohort,
    },
    /// The number of site cards matching a query when the operation executes; Rubble is not a site.
    Sites {
        /// The sites to count.
        sites: SiteDestinationQuery,
    },
    /// The total threshold of one element over the cards banished to pay for this ability,
    /// fixed when they were paid.
    Banished {
        /// The element counted.
        #[serde(rename = "banishedThreshold")]
        banished_threshold: crate::facts::Element,
    },
}

/// How much a heal restores to each unit.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum HealAmount {
    /// The same printed amount for every unit.
    Fixed(u16),
    /// For each unit, the number of water sites in the body of water it is in, whoever controls
    /// them, or nothing. A large unit counts a body once; one in two bodies is unsupported.
    BodyOfWater {
        /// Whose body of water, written `"recipient"`.
        #[serde(rename = "bodyOfWater")]
        body_of_water: RecipientWord,
    },
    /// All the damage on each minion.
    Damage {
        /// Whose damage, written `"recipient"`.
        damage: RecipientWord,
    },
}

/// Exactly the string `"recipient"`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct RecipientWord;

impl TryFrom<String> for RecipientWord {
    type Error = String;

    fn try_from(word: String) -> Result<Self, Self::Error> {
        if word == "recipient" {
            Ok(Self)
        } else {
            Err("must be \"recipient\"".to_owned())
        }
    }
}

impl From<RecipientWord> for String {
    fn from(_: RecipientWord) -> Self {
        "recipient".to_owned()
    }
}

impl From<u16> for Quantity {
    fn from(amount: u16) -> Self {
        Self::Fixed(amount)
    }
}

/// A recipient cohort for an effect.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum UnitSet {
    /// The declared unit target.
    Target,
    /// The unit selected by a preceding ordinary choice.
    Chosen,
    /// Units matching a bounded query.
    Query(UnitCohort),
    /// The identities captured by an earlier bind-unit-set operation.
    Bound(u8),
    /// The unit carrying the source artifact; empty while it lies loose or has left.
    Bearer,
    /// The source unit itself; only for a strike or a heal.
    Source,
}

/// The unit that strikes for an effect.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", rename_all = "kebab-case")]
pub enum Striker {
    /// The source unit.
    Source,
    /// The declared unit target.
    Target,
    /// The unit selected by a preceding ordinary choice.
    Chosen,
}

impl TryFrom<String> for Striker {
    type Error = String;

    fn try_from(word: String) -> Result<Self, Self::Error> {
        match word.as_str() {
            "source" => Ok(Self::Source),
            "target" => Ok(Self::Target),
            "chosen" => Ok(Self::Chosen),
            _ => Err("striker must be source, target or chosen".to_owned()),
        }
    }
}

/// Temporary keyword modifiers that an authored program may grant.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TemporaryModifierKind {
    /// Grants the Airborne keyword.
    Airborne,
    /// Nobody can intercept the unit. It can still be defended against.
    CannotBeIntercepted,
    /// Nothing disables the minion.
    CannotBeDisabled,
    /// The unit takes no damage.
    TakesNoDamage,
    /// Grants the Charge keyword.
    Charge,
    /// Grants the First Strike keyword.
    FirstStrike,
    /// Grants the Lethal keyword.
    Lethal,
    /// Doubles damage on the next strike.
    NextStrikeDouble,
    /// Grants movement.
    Movement,
    /// Grants power.
    Power,
    /// Grants the Ranged keyword.
    Ranged,
    /// Grants the Silence keyword.
    Silence,
    /// Grants the Spellcaster keyword.
    Spellcaster,
}

const fn one_card() -> u8 {
    1
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip predicate signature"
)]
const fn is_one_card(count: &u8) -> bool {
    *count == 1
}

/// How long an authored temporary modifier remains active.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum EffectDuration {
    /// Expires at the end of the current turn.
    ThisTurn,
    /// Expires at the source controller's next turn, before untapping.
    UntilYourNextTurn,
    /// Lasts while the exact source is in the realm, whatever becomes of its abilities.
    WhileSourceInRealm,
    /// Lasts as long as the unit is in the realm.
    NoEnd,
}

/// The sites a `suppress-sites` reaches. Rubble is never among them.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SuppressedSites {
    /// The sites nearby the source, its own included.
    NearSource,
    /// The sites the source is at.
    Source,
    /// The declared target site.
    Target,
}

/// What a `suppress-sites` does to a site.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SiteSuppression {
    /// It loses its abilities and keeps providing mana and affinity.
    Silenced,
    /// It loses its abilities and provides mana, but no affinity.
    SilencedWithoutAffinity,
    /// It is disabled: it loses its abilities and provides neither mana nor affinity.
    Disabled,
}

/// A location supplied by the source, a unit binding, or a declared location.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TokenDestination {
    /// The live realm source's location.
    Source,
    /// The ordinarily chosen unit's location.
    Chosen,
    /// The declared target unit's location.
    Target,
    /// The declared target location.
    Location,
    /// The ordinarily chosen location.
    ChosenLocation,
    /// Choose one matching site during resolution, without targeting.
    ChooseSite(SiteDestinationQuery),
    /// Summon at every matching site as one entry group.
    EachSite(SiteDestinationQuery),
    /// Summon one token at every location the source occupies or borders, in the source's
    /// region, as one entry group. Locations the token cannot enter are skipped.
    EachAdjacentToSource,
    /// The same without the locations the source occupies.
    EachBorderingSource,
    /// Nowhere new: the declared target minion turns into the token and stays the same object.
    InsteadOfTarget,
}

/// The bounded geometry of a token site destination.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SiteDestinationArea {
    /// Every site in the realm.
    Realm,
    /// Sites near the captured controller's Avatar, across regions.
    NearControllerAvatar,
    /// Sites at or near any cell the source occupies, across regions. Only a
    /// counted amount may use this; a token destination may not.
    NearSource,
}

/// A non-targeting site predicate; both axes are required.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SiteDestinationQuery {
    /// The site's geometry relative to the controller's Avatar.
    pub area: SiteDestinationArea,
    /// The site's current controller; Rubble matches only Any.
    pub controller: ControllerRelation,
    /// Matches water sites and sites sharing an edge with water, including Rubble.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub adjacent_to: Option<SiteTerrain>,
}

/// Every site matching a query, written `{"query": ...}`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SiteSet {
    /// The sites to find.
    pub query: SiteDestinationQuery,
}

// Keep all query-bearing operations here; new variants require an admission decision.
#[derive(Clone, Copy)]
enum QueryOperation<'a> {
    Effect(&'a Effect),
    Static(&'a StaticEffect),
}

fn check_site_queries(operation: QueryOperation<'_>) -> Result<(), String> {
    let quantity = |amount: &Quantity| match amount {
        Quantity::Sites { sites } => Some(*sites),
        Quantity::Fixed(_) | Quantity::Count { .. } | Quantity::Banished { .. } => None,
    };
    let query = match operation {
        QueryOperation::Effect(effect) => match effect {
            Effect::SummonToken { destination, .. } | Effect::ConjureToken { destination, .. } => {
                match destination {
                    TokenDestination::ChooseSite(query) | TokenDestination::EachSite(query) => {
                        Some(*query)
                    }
                    TokenDestination::Source
                    | TokenDestination::Chosen
                    | TokenDestination::Target
                    | TokenDestination::Location
                    | TokenDestination::ChosenLocation
                    | TokenDestination::EachAdjacentToSource
                    | TokenDestination::EachBorderingSource
                    | TokenDestination::InsteadOfTarget => None,
                }
            }
            Effect::Damage { amount, .. } | Effect::LoseLife { amount, .. } => quantity(amount),
            Effect::Projectile { amount, .. } => match amount {
                Some(ProjectileAmount::Each(amount)) => quantity(amount),
                Some(ProjectileAmount::ByLocation(_)) | None => None,
            },
            Effect::Untap { .. }
            | Effect::Tap { .. }
            | Effect::SkipNextUntap { .. }
            | Effect::Heal { .. }
            | Effect::HealUnits { .. }
            | Effect::Mill { .. }
            | Effect::Banish { .. }
            | Effect::Destroy { .. }
            | Effect::Draw { .. }
            | Effect::ChooseDirection { .. }
            | Effect::Strike { .. }
            | Effect::Pull { .. }
            | Effect::DamageGrid { .. }
            | Effect::ChooseLocation { .. }
            | Effect::ChooseSite { .. }
            | Effect::FloodSite { .. }
            | Effect::DestroySource { .. }
            | Effect::TransformSelf { .. }
            | Effect::PlaceRubble { .. }
            | Effect::Emerge {}
            | Effect::SacrificeSource {}
            | Effect::ScorchSurface { .. }
            | Effect::MoveSourceWest {}
            | Effect::CastFromCollection { .. }
            | Effect::CastMarkedFromCollection { .. }
            | Effect::PullApart { .. }
            | Effect::ReactivateGenesis { .. }
            | Effect::UseTrapAgain { .. }
            | Effect::ShieldNearby {}
            | Effect::RollFromCollection { .. }
            | Effect::FireTrail { .. }
            | Effect::RearrangeArea {}
            | Effect::WardSourceSite {}
            | Effect::BurrowArea {}
            | Effect::StrikeOwnSite { .. }
            | Effect::Push { .. }
            | Effect::Slide { .. }
            | Effect::DamageWave { .. }
            | Effect::ShiftRows {}
            | Effect::Snowfall { .. }
            | Effect::Snowball {}
            | Effect::Throw { .. }
            | Effect::FloodSites { .. }
            | Effect::SuppressSites { .. }
            | Effect::RaiseDamageNearby { .. }
            | Effect::TeleportSource { .. }
            | Effect::BreakWardsNearby {}
            | Effect::Special { .. }
            | Effect::ChooseCard { .. }
            | Effect::BringInCard { .. }
            | Effect::MoveCard { .. }
            | Effect::CastCard { .. }
            | Effect::DamageSourceSite { .. }
            | Effect::RaiseCostsNextTurn { .. }
            | Effect::ProvideAffinity { .. }
            | Effect::LinkSites { .. }
            | Effect::DrawOrPlaySite {}
            | Effect::DrawHeldSpell {}
            | Effect::Submerge { .. }
            | Effect::ReturnToHand { .. }
            | Effect::SacrificeSite { .. }
            | Effect::PlayTopSite { .. }
            | Effect::ReplaceSites { .. }
            | Effect::DestroyCards { .. }
            | Effect::Surface { .. }
            | Effect::ReturnSourceToHand {}
            | Effect::ChooseUnit(_)
            | Effect::Grant { .. }
            | Effect::DrawCard { .. }
            | Effect::Step { .. }
            | Effect::If { .. }
            | Effect::May { .. }
            | Effect::Teleport { .. }
            | Effect::SwapSites { .. }
            | Effect::CarryForward { .. }
            | Effect::BindUnitSet { .. }
            | Effect::GiveStealth { .. }
            | Effect::GiveWard { .. }
            | Effect::Disable { .. } => None,
        },
        QueryOperation::Static(effect) => match effect {
            StaticEffect::ModPower { per, .. } => match per {
                Some(StaticCount::Sites { sites }) => Some(*sites),
                Some(
                    StaticCount::Count { .. }
                    | StaticCount::Cemetery { .. }
                    | StaticCount::BodyOfWater { .. }
                    | StaticCount::ConnectedLand { .. },
                )
                | Some(
                    StaticCount::SourceSites { .. }
                    | StaticCount::Wards { .. }
                    | StaticCount::Voids { .. },
                )
                | None => None,
            },
            StaticEffect::GrantKeyword { .. }
            | StaticEffect::NoPower { .. }
            | StaticEffect::GrantRanged { .. }
            | StaticEffect::ModMovement { .. }
            | StaticEffect::GainControl { .. }
            | StaticEffect::PreventDamage { .. }
            | StaticEffect::Flood { .. }
            | StaticEffect::ReplaceDamage { .. }
            | StaticEffect::Cannot { .. }
            | StaticEffect::SitesCannot { .. }
            | StaticEffect::OpenSites { .. }
            | StaticEffect::Special { .. }
            | StaticEffect::FreeSteps { .. }
            | StaticEffect::JoinedEdges { .. }
            | StaticEffect::LinkedToVoid {}
            | StaticEffect::LoseKeyword { .. }
            | StaticEffect::LosePower { .. }
            | StaticEffect::StripMark { .. }
            | StaticEffect::Suppress { .. }
            | StaticEffect::SuppressSite { .. }
            | StaticEffect::Provide { .. }
            | StaticEffect::ChangeCosts { .. }
            | StaticEffect::NoCrossing { .. } => None,
        },
    };
    if query.is_some_and(|query| query.adjacent_to.is_some()) {
        return Err("adjacentTo is not admitted by this operation".to_owned());
    }
    Ok(())
}

/// The sites an ability may choose as it resolves.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum ChoiceSiteArea {
    /// The source's own site and those bordering it.
    AdjacentToSource,
    /// The sites bordering the source's own.
    BorderingSource,
    /// The source's own site and those near it.
    NearSource,
    /// The body of water the source is in, and the sites near any part of it.
    NearSourceBodyOfWater,
    /// Rubble on the source's own square or bordering it.
    AdjacentRubble,
    /// A site next to the source, or its own, that no Avatar is at.
    AdjacentWithoutAvatar,
    /// Any site the source's controller controls.
    Allied,
    /// Any site but the declared one.
    OtherThanTarget,
    /// A site in the back row of the source's controller with nothing at it.
    EmptyInOwnBackRow,
    /// A site near the source, or its own, with nothing at it.
    EmptyNearSource,
    /// A River near the source, or its own, with a Genesis ability.
    RiverNearSource,
    /// A Desert near the source, or its own, with a Genesis ability.
    DesertNearSource,
}

/// Sites that count as adjacent for movement.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LinkedSites {
    /// Every site of the connected land the declared site is in.
    Land,
    /// Every site of the body of water the declared site is in.
    Water,
    /// The declared site and the chosen one.
    TargetAndChosen,
}

/// The one site an operation can name so far.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum ChosenSite {
    /// The site chosen by a preceding `choose-site`.
    Chosen,
}

/// The site a `sacrifice-site` names.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum SacrificedSite {
    /// The site chosen by a preceding `choose-site`.
    Chosen,
    /// The site the source is at.
    Source,
}

/// Minions and artifacts an operation moves together. Artifacts are not units, so this is
/// kept apart from [`UnitSet`].
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum CardSet {
    /// The declared minion or artifact, written `"target"`, or the minion that `"entered"`.
    Target(TargetWord),
    /// Every matching card when the operation runs. Nothing here is targeted.
    Query {
        /// The cards to find.
        query: CardQuery,
    },
}

/// A query over minions and artifacts together.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CardQuery {
    /// Where the cards are.
    pub area: CardArea,
    /// Which cards count.
    pub kind: CardKind,
}

/// A word a [`CardSet`] can be.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum TargetWord {
    /// The declared target.
    Target,
    /// The minion whose entry triggered the ability. Nothing is targeted.
    Entered,
}

/// Where a [`CardQuery`] looks.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum CardArea {
    /// Everywhere in the realm.
    Realm,
    /// The active declared location or site. A large minion counts if any part of it is there.
    Location,
    /// The locations nearby the source, its own included, in its region.
    NearSource,
    /// The site the source is at.
    SourceSite,
}

/// Which cards a [`CardQuery`] finds.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum CardKind {
    /// Artifacts, and minions that are disabled now, whoever controls them.
    ArtifactOrDisabledMinion,
    /// Minions alone, whoever controls them.
    Minion,
    /// Minions and artifacts, whoever controls them.
    MinionOrArtifact,
}

/// How long a flood lasts.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum FloodDuration {
    /// Ends with the turn.
    ThisTurn,
    /// Ends when the same source floods a site with this ability again.
    UntilUsedAgain,
    /// Lasts as long as the Rubble it was made with. No `flood-site` step can ask for it.
    Lasting,
}

/// Where a pull leads.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum PullToward {
    /// The site that owns the ability.
    Source,
    /// The declared target site.
    Target,
}

/// What a pull leads through.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum PullRoute {
    /// The layer each unit is in; for units found in one body of water, only that water.
    Region,
}

/// The only group that steps onto a declared site.
const MINIONS_BESIDE_TARGET: UnitSet = UnitSet::Query(UnitCohort {
    area: UnitArea::Location,
    relation: Some(SpatialRelation::Adjacent),
    kind: Some(UnitKind::Minion),
    controller: ControllerRelation::Any,
    exclude_source: false,
    exclude_caster: false,
    subtype: None,
    or_subtype: None,
    without_keyword: None,
    disabled: false,
    untapped: false,
    legacy_subtype_flags: false,
});

/// Where a step has to stay.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum StepWithin {
    /// The body of water the source is in.
    BodyOfWater,
    /// A declared target steps closer to the source, within its own layer.
    CloserToSource,
    /// The source steps onto the surface of an adjacent water site.
    AdjacentWaterSite,
    /// Every minion on the surface or under water beside the declared site that can take a step
    /// onto it in its own layer does so, all at once.
    OntoTarget,
    /// Wherever the unit's own step could take it.
    Anywhere,
    /// The same, and it may stay instead.
    AnywhereOrStay,
    /// Wherever its own step takes it farther from the source.
    AwayFromSource,
    /// Onto the source's own square.
    OntoSource,
    /// Flying step after flying step along a shortest way, until it is where the target is.
    FlyToTarget,
}

/// Which layer a step may lead to. Which one a printed card means is not settled for every card,
/// so there is no default.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum StepLayer {
    /// Only the layer the unit is in.
    Same,
    /// Any layer the unit's own abilities let it reach.
    Any,
}

/// Reads a unit enum from exactly its word, so `{"word": null}` is refused.
macro_rules! strict_words {
    ($name:ident { $($variant:ident = $word:literal),+ $(,)? }) => {
        impl TryFrom<String> for $name {
            type Error = String;

            fn try_from(word: String) -> Result<Self, String> {
                match word.as_str() {
                    $($word => Ok(Self::$variant),)+
                    other => Err(format!("unknown word `{other}`")),
                }
            }
        }

        impl From<$name> for &'static str {
            fn from(value: $name) -> Self {
                match value {
                    $($name::$variant => $word,)+
                }
            }
        }
    };
}

strict_words!(SacrificedSite {
    Chosen = "chosen",
    Source = "source",
});
strict_words!(ChoiceSiteArea {
    AdjacentToSource = "adjacent-to-source",
    BorderingSource = "bordering-source",
    NearSource = "near-source",
    NearSourceBodyOfWater = "near-source-body-of-water",
    EmptyInOwnBackRow = "empty-in-own-back-row",
    EmptyNearSource = "empty-near-source",
    RiverNearSource = "river-near-source",
    DesertNearSource = "desert-near-source",
    AdjacentRubble = "adjacent-rubble",
    AdjacentWithoutAvatar = "adjacent-without-avatar",
    Allied = "allied",
    OtherThanTarget = "other-than-target",
});
strict_words!(PullToward {
    Source = "source",
    Target = "target",
});
strict_words!(PullRoute { Region = "region" });
strict_words!(EnteringWho {
    Itself = "self",
    Enemy = "enemy",
    Minion = "minion",
});
strict_words!(EnteredPlace {
    Corner = "corner",
    OwnSiteNearby = "own-site-nearby",
    AffectedWaterSite = "affected-water-site",
});
strict_words!(EntryLimit {
    FirstPerPlace = "first-per-place",
    EveryTime = "every-time",
});
strict_words!(StepWithin {
    BodyOfWater = "body-of-water",
    CloserToSource = "closer-to-source",
    AdjacentWaterSite = "adjacent-water-site",
    OntoTarget = "onto-target",
    Anywhere = "anywhere",
    AnywhereOrStay = "anywhere-or-stay",
    AwayFromSource = "away-from-source",
    OntoSource = "onto-source",
    FlyToTarget = "fly-to-target",
});
strict_words!(StepLayer {
    Same = "same",
    Any = "any",
});
strict_words!(SiteTerrain { Water = "water" });
strict_words!(SourceSitesRelation {
    Adjacent = "adjacent",
    Nearby = "nearby",
});
strict_words!(WardsWhere { Realm = "realm" });
strict_words!(VoidsWhere { SourceRow = "source-row" });
strict_words!(StaticBearer { Bearer = "bearer" });
strict_words!(TargetController { Enemy = "enemy", Allied = "allied" });
strict_words!(TargetPower {
    LessThanSource = "less-than-source",
});
strict_words!(ChoiceAnchor {
    Source = "source",
    Target = "target",
});
strict_words!(ChosenSite {
    Chosen = "chosen"
});
strict_words!(TargetWord {
    Target = "target",
    Entered = "entered",
});
strict_words!(CardArea {
    Realm = "realm",
    Location = "location",
    NearSource = "near-source",
    SourceSite = "source-site",
});
strict_words!(CardKind {
    Minion = "minion",
    ArtifactOrDisabledMinion = "artifact-or-disabled-minion",
    MinionOrArtifact = "minion-or-artifact",
});
strict_words!(FloodDuration {
    ThisTurn = "this-turn",
    UntilUsedAgain = "until-used-again",
    Lasting = "lasting",
});

/// The kind and placement capability required of a referenced token definition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TokenRequirement {
    /// A summonable token minion.
    Minion,
    /// A conjurable artifact, optionally required to be carriable.
    Artifact { carried: bool },
    /// The minion form of a site, which is no token.
    Form,
}

/// Initial holding relationship for a conjured artifact token.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ArtifactTokenPlacement {
    /// Enter loose at the bound location.
    #[default]
    Loose,
    /// Enter carried by the bound unit at the chosen occupied location.
    Carried,
}

impl ArtifactTokenPlacement {
    #[allow(clippy::trivially_copy_pass_by_ref)] // Serde skip predicate takes a reference.
    fn is_loose(&self) -> bool {
        *self == Self::Loose
    }
}

/// The continuous effects of one card, in card data. Unlike an [`AbilityProgram`] nothing
/// here resolves: each effect is read whenever the engine computes the value it changes,
/// for as long as its source is in the realm with its abilities.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StaticProgram {
    /// The effects, which apply independently and in any order.
    pub effects: Box<[StaticEffect]>,
    /// What must hold, each time a value is read, for any of the effects to apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<StaticCondition>,
}

/// An ability that triggers when something enters a place.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EntersPlaceAbility {
    /// Who has to enter.
    pub who: EnteringWho,
    /// Which place counts.
    pub place: EnteredPlace,
    /// How often it triggers.
    pub limit: EntryLimit,
    /// What happens.
    pub program: AbilityProgram,
}

/// An ability that triggers when something happens, wherever its source is in the realm.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MomentAbility {
    /// What sets it off.
    pub when: Moment,
    /// What it does.
    pub program: AbilityProgram,
}

/// An ability units near a card have because of it. They tap to use it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LentAbility {
    /// Who has it.
    pub to: LentTo,
    /// Only minions with this subtype.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtype: Option<SubtypeName>,
    /// What it does. The unit that taps is its source.
    pub program: AbilityProgram,
}

/// Who has a [`LentAbility`].
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", rename_all = "kebab-case")]
pub enum LentTo {
    /// Whoever carries the artifact.
    Bearer,
    /// Every unit where the artifact is.
    Here,
    /// Every minion atop the Aura's sites.
    MinionsInArea,
    /// Every other unit at the card's site, at any level.
    OthersAtSite,
    /// The units of the card's controller at its site, at any level.
    AlliesAtSite,
}

impl TryFrom<String> for LentTo {
    type Error = String;

    fn try_from(word: String) -> Result<Self, Self::Error> {
        Ok(match word.as_str() {
            "bearer" => Self::Bearer,
            "here" => Self::Here,
            "minions-in-area" => Self::MinionsInArea,
            "others-at-site" => Self::OthersAtSite,
            "allies-at-site" => Self::AlliesAtSite,
            _ => return Err(format!("unknown borrower `{word}`")),
        })
    }
}

impl LentAbility {
    /// Reads and checks one.
    ///
    /// # Errors
    ///
    /// Returns what can't be written or isn't worked out.
    pub fn from_json(value: &serde_json::Value, host: StaticHost) -> Result<Self, String> {
        let ability: Self =
            serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
        let fits = match ability.to {
            LentTo::Bearer | LentTo::Here => host == StaticHost::Artifact,
            LentTo::MinionsInArea => host == StaticHost::Aura,
            LentTo::OthersAtSite => host == StaticHost::Minion,
            LentTo::AlliesAtSite => host == StaticHost::Site,
        };
        if !fits {
            return Err("to needs another kind of card".to_owned());
        }
        ability.program.validate()?;
        ability.program.admit(EntryContext::Activated)?;
        for effect in &ability.program.effects {
            let worked = match effect {
                Effect::Special { what } => match what {
                    Special::ThrowLender => host == StaticHost::Artifact,
                    Special::RollForSpells => host == StaticHost::Minion,
                    Special::GainOneMana
                    | Special::DrawShownForPain
                    | Special::DestroyChosenCard => true,
                    _ => false,
                },
                Effect::ChooseCard { .. }
                | Effect::ChooseDirection { .. }
                | Effect::Projectile { .. }
                | Effect::Damage { .. }
                | Effect::Heal { .. }
                | Effect::DrawCard { .. }
                | Effect::Draw { .. } => true,
                _ => false,
            };
            if !worked {
                return Err("program does something not worked out for a lent ability".to_owned());
            }
        }
        Ok(ability)
    }
}

/// Something that sets a [`MomentAbility`] off.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Moment {
    /// A minion near the source dies. The place where it was is the program's chosen location.
    MinionDiesNearby {
        /// Only an enemy of the source's controller.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        enemy: bool,
        /// Only one that was underwater without Submerge. The place is then the top of its site.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        drowned: bool,
    },
    /// The source is dealt damage.
    SourceDamaged {},
    /// A player draws a card.
    PlayerDraws {
        /// Only the opponent of the source's controller.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        opponent: bool,
    },
    /// The source artifact's bearer casts a Magic whose only pick is one allied minion, which is
    /// the program's chosen unit.
    BearerCastsMagicOnAlly {},
    /// The source, or the bearer of the source artifact, casts a spell.
    CasterCasts {},
    /// The source attacks, and an enemy dies in the fight.
    KillsInAttack {},
    /// The source comes up from below a site.
    ComesUp {},
    /// The source was in a fight, for the first time this turn.
    FirstFight {},
}

impl MomentAbility {
    /// Reads and checks one. The place or unit of the event stands where a program would
    /// otherwise have to choose it first.
    ///
    /// # Errors
    ///
    /// Returns what can't be written or isn't worked out.
    pub fn from_json(value: &serde_json::Value, host: StaticHost) -> Result<Self, String> {
        let ability: Self =
            serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
        if value.get("when") != serde_json::to_value(ability.when).ok().as_ref() {
            return Err("when is not spelled the way it would be written back".to_owned());
        }
        let given = match ability.when {
            Moment::MinionDiesNearby { .. } => Some(Effect::ChooseLocation {
                relation: SpatialRelation::Nearby,
            }),
            Moment::BearerCastsMagicOnAlly {} => Some(Effect::ChooseUnit(UnitChoiceSpec {
                kind: Some(UnitKind::Minion),
                relation: SpatialRelation::Nearby,
                from: ChoiceAnchor::Source,
                allied_only: true,
                or_disabled_enemy: false,
                ordinary: false,
                targets: false,
                only: None,
                exclude_source: false,
                optional: false,
                subtype: None,
            })),
            _ => None,
        };
        let mut checked = ability.program.clone();
        checked.effects = given
            .into_iter()
            .chain(ability.program.effects.iter().cloned())
            .collect();
        checked.validate()?;
        let fits = match ability.when {
            Moment::SourceDamaged {} | Moment::ComesUp {} | Moment::FirstFight {} => {
                host == StaticHost::Minion
            }
            Moment::KillsInAttack {} => matches!(host, StaticHost::Minion | StaticHost::Avatar),
            Moment::CasterCasts {} => matches!(
                host,
                StaticHost::Minion | StaticHost::Avatar | StaticHost::Artifact
            ),
            Moment::BearerCastsMagicOnAlly {} => host == StaticHost::Artifact,
            Moment::MinionDiesNearby { .. } | Moment::PlayerDraws { .. } => {
                host != StaticHost::Aura
            }
        };
        if !fits {
            return Err("when needs another kind of source".to_owned());
        }
        if ability.program.selection.is_some()
            || !ability.program.effects.iter().all(|effect| {
                matches!(
                    effect,
                    Effect::May { .. }
                        | Effect::If { .. }
                        | Effect::Heal { .. }
                        | Effect::LoseLife { .. }
                        | Effect::Draw { .. }
                        | Effect::DrawCard { .. }
                        | Effect::ChooseUnit(_)
                        | Effect::ChooseSite { .. }
                        | Effect::Damage {
                            recipients: UnitSet::Chosen,
                            ..
                        }
                        | Effect::Special {
                            what: Special::SetOffGenesis
                                | Special::UntapSource
                                | Special::DoneUnlessChosen,
                        }
                        | Effect::GiveWard {
                            recipients: UnitSet::Chosen
                        }
                        | Effect::SummonToken {
                            destination: TokenDestination::ChosenLocation,
                            count: 1,
                            ..
                        }
                )
            })
        {
            return Err("program does something not worked out for this trigger".to_owned());
        }
        Ok(ability)
    }
}

/// Who an entry ability watches.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum EnteringWho {
    /// The minion that has the ability.
    Itself,
    /// Any minion, whoever controls it.
    Minion,
    /// A unit, an Avatar too, that an opponent controls.
    Enemy,
}

/// The place an entry ability watches.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum EnteredPlace {
    /// A corner of the realm, in any layer.
    Corner,
    /// A water site the Aura covers, in any layer.
    AffectedWaterSite,
    /// The surface of a site near the minion, its own included, that its controller controls.
    OwnSiteNearby,
}

/// How often an entry ability triggers.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum EntryLimit {
    /// Once for each place, declined or not.
    FirstPerPlace,
    /// Each time.
    EveryTime,
}

/// A place on a card that can carry an [`AbilityProgram`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryContext {
    /// A Magic spell's `effectProgram`: the source is a card that is not in the realm.
    Magic,
    /// A minion's `genesisProgram`.
    Genesis,
    /// A site's `genesisProgram`.
    SiteGenesis,
    /// A minion's `atStartOfControllerTurnProgram`.
    TurnStart,
    /// A minion's `atEndOfControllerTurnProgram`.
    TurnEnd,
    /// A minion's or avatar's `activatedProgram`.
    Activated,
    /// A site's `activatedProgram`.
    SiteActivated,
    /// A site's `atStartOfControllerTurnProgram`.
    SiteTurnStart,
    /// A site's `atEndOfControllerTurnProgram`.
    SiteTurnEnd,
    /// A minion's `deathriteProgram`.
    Deathrite,
    /// A minion's `afterSurvivingDamageProgram`.
    SurvivedDamage,
    /// A minion's or Aura's `atEntersPlaceProgram`.
    EntersPlace,
}

impl EntryContext {
    /// The name used in refusals.
    const fn name(self) -> &'static str {
        match self {
            Self::Magic => "Magic",
            Self::Genesis => "Genesis",
            Self::SiteGenesis => "site Genesis",
            Self::TurnStart => "start-of-turn",
            Self::TurnEnd => "end-of-turn",
            Self::Activated => "activated",
            Self::SiteActivated => "site activated",
            Self::SiteTurnStart => "site start-of-turn",
            Self::SiteTurnEnd => "site end-of-turn",
            Self::Deathrite => "Deathrite",
            Self::SurvivedDamage => "after-surviving-damage",
            Self::EntersPlace => "enters-place",
        }
    }
}

/// Something a program asks of the place it is written.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Need {
    LocationAnchor,
    OptionalSelection,
    DeclaredSelection,
    LocationSelection,
    SiteSelection,
    CardSelection,
    SiteTerrain,
    PullToTarget,
    PullToSource,
    WaterSelection,
    Step,
    StepOfUnit,
    StepOntoTarget,
    /// A step to wherever the unit can go.
    OpenStep,
    /// Sites joined for movement.
    LinkSites,
    WardSourceSite,
    RaiseCosts,
    DamageSourceSite,
    ProvideAffinity,
    /// Breaking Wards near the source.
    BreakWards,
    ExcludeSource,
    ExcludeCaster,
    Bearer,
    NamedElement,
    SourceUnit,
    May,
    HealUnits,
    SitesNearSource,
    AdjacentToSource,
    SiteChoice,
    FloodSite,
    FloodSites,
    SuppressSites,
    SuppressTarget,
    RaiseDamage,
    CastFromCollection,
    CastMarkedFromCollection,
    OutsideCards,
    CastCard,
    PullApart,
    ReactivateGenesis,
    UseTrapAgain,
    ShieldNearby,
    RollFromCollection,
    DrawOrPlaySite,
    DrawHeldSpell,
    WhileSource,
    Submerge,
    SubmergeHere,
    DestroyCards,
    DisablingDamage,
    SacrificeSite,
    SourceAnchored,
    DamageWave,
    PlayTopSite,
    ReplaceSites,
    ReturnToHand,
    Entered,
    ReturnSource,
    Surface,
    UnitsAtNearbySites,
    EveryLevel,
    MovesFromSite,
    Push,
    ForMagic,
    ChoiceNearTarget,
    SiteForm,
}

/// One row of the admission table.
struct Admission {
    need: Need,
    /// The contexts that provide it. A context that is not listed refuses the program.
    allowed: &'static [EntryContext],
    /// Why not; `{entry}` is the refusing context's name.
    refusal: &'static str,
}

/// Which need is met where. A new selector, operation or entry context adds a row or a
/// column here, and every parser reads it through [`AbilityProgram::admit`]. Rows are in
/// the order refusals are reported.
const ADMISSION: &[Admission] = {
    use EntryContext::{
        Activated, Deathrite, EntersPlace, Genesis, Magic, SiteActivated, SiteGenesis, SiteTurnEnd,
        SiteTurnStart, SurvivedDamage, TurnEnd, TurnStart,
    };
    &[
        Admission {
            need: Need::LocationAnchor,
            allowed: &[Magic],
            refusal: "orNear requires a Magic program",
        },
        Admission {
            need: Need::OptionalSelection,
            allowed: &[Genesis, TurnStart, TurnEnd, Deathrite],
            refusal: "optional {entry} target declaration is unsupported",
        },
        Admission {
            need: Need::DeclaredSelection,
            allowed: &[
                Magic,
                Genesis,
                SiteGenesis,
                TurnStart,
                TurnEnd,
                Activated,
                SiteActivated,
            ],
            refusal: "declared selection is unsupported for {entry} programs",
        },
        Admission {
            need: Need::ExcludeSource,
            allowed: &[Genesis, TurnStart, TurnEnd, Activated, Deathrite],
            refusal: "excludeSource requires a realm unit source",
        },
        Admission {
            need: Need::ExcludeCaster,
            allowed: &[Magic],
            refusal: "excludeCaster requires a Magic spellcaster",
        },
        // No artifact carries a program yet.
        Admission {
            need: Need::Bearer,
            allowed: &[],
            refusal: "bearer requires an artifact source",
        },
        // Magic takes its element from the spell itself.
        Admission {
            need: Need::NamedElement,
            allowed: &[Genesis, TurnStart, TurnEnd, Activated, Deathrite],
            refusal: "element belongs to a source that is not Magic",
        },
        Admission {
            need: Need::SourceUnit,
            allowed: &[
                Genesis,
                TurnStart,
                TurnEnd,
                Activated,
                SurvivedDamage,
                Deathrite,
            ],
            refusal: "a step that uses the source itself requires a unit source",
        },
        // Among the dead of one wave a pause has its own order, and a site's program is a fixed list.
        Admission {
            need: Need::May,
            allowed: &[
                SiteGenesis,
                Deathrite,
                SiteTurnStart,
                Genesis,
                TurnStart,
                TurnEnd,
                Activated,
                EntersPlace,
            ],
            refusal: "may is unsupported for {entry} programs",
        },
        // Healing among the dead of one wave, or from a site, has not been worked out.
        Admission {
            need: Need::HealUnits,
            allowed: &[
                Magic,
                Genesis,
                TurnStart,
                TurnEnd,
                Activated,
                SurvivedDamage,
            ],
            refusal: "healing units is unsupported for {entry} programs",
        },
        Admission {
            need: Need::SitesNearSource,
            allowed: &[
                Genesis,
                TurnStart,
                TurnEnd,
                Activated,
                Deathrite,
                SiteGenesis,
            ],
            refusal: "near-source sites require a realm source",
        },
        Admission {
            need: Need::AdjacentToSource,
            allowed: &[Genesis, TurnStart, TurnEnd, Activated, Deathrite],
            refusal: "each-adjacent-to-source requires a realm source",
        },
        Admission {
            need: Need::LocationSelection,
            allowed: &[Magic, Genesis, Activated, SiteActivated, Deathrite],
            refusal: "location selection is unsupported for {entry} programs",
        },
        Admission {
            need: Need::SiteSelection,
            allowed: &[SiteGenesis, Magic],
            refusal: "site selection is unsupported for {entry} programs",
        },
        Admission {
            need: Need::SuppressTarget,
            allowed: &[Genesis],
            refusal: "suppressing a target site is unsupported for {entry} programs",
        },
        // A trigger without a legal target is not settled, and only its own site is always there.
        Admission {
            need: Need::SiteTerrain,
            allowed: &[Magic],
            refusal: "site terrain is unsupported for {entry} programs",
        },
        Admission {
            need: Need::PullToTarget,
            allowed: &[Magic],
            refusal: "a pull toward the target is unsupported for {entry} programs",
        },
        // For a site at the start of its controller's turn. A unit
        // source can move or leave before its own pull; that has not been worked out.
        Admission {
            need: Need::PullToSource,
            allowed: &[SiteTurnStart],
            refusal: "a pull toward the source is unsupported for {entry} programs",
        },
        // A site is in one body at most; a large unit can straddle two, which is unresolved.
        Admission {
            need: Need::WaterSelection,
            allowed: &[SiteGenesis],
            refusal: "source-body-of-water selection is unsupported for {entry} programs",
        },
        // A unit source may leave its water before the step; that has not been worked out.
        Admission {
            need: Need::Step,
            allowed: &[SiteGenesis],
            refusal: "a step is unsupported for {entry} programs",
        },
        // Each has been worked out only where a card needs it.
        Admission {
            need: Need::StepOfUnit,
            allowed: &[Activated, TurnStart],
            refusal: "a step of one unit is unsupported for {entry} programs",
        },
        Admission {
            need: Need::OpenStep,
            allowed: &[Magic, Genesis, Activated, SiteActivated, TurnStart, TurnEnd],
            refusal: "a step anywhere is unsupported for {entry} programs",
        },
        Admission {
            need: Need::WardSourceSite,
            allowed: &[
                Genesis,
                TurnStart,
                TurnEnd,
                Activated,
                SurvivedDamage,
                Deathrite,
            ],
            refusal: "ward-source-site requires a unit source",
        },
        Admission {
            need: Need::RaiseCosts,
            allowed: &[
                Magic,
                Genesis,
                SiteGenesis,
                Activated,
                TurnStart,
                TurnEnd,
                Deathrite,
            ],
            refusal: "raise-costs-next-turn is unsupported for {entry} programs",
        },
        Admission {
            need: Need::DamageSourceSite,
            allowed: &[Genesis, Activated, TurnStart, TurnEnd],
            refusal: "damage-source-site is unsupported for {entry} programs",
        },
        Admission {
            need: Need::ProvideAffinity,
            allowed: &[SiteGenesis],
            refusal: "provide-affinity is unsupported for {entry} programs",
        },
        Admission {
            need: Need::BreakWards,
            allowed: &[Genesis, SiteGenesis, Activated, TurnStart, TurnEnd],
            refusal: "break-wards-nearby is unsupported for {entry} programs",
        },
        Admission {
            need: Need::LinkSites,
            allowed: &[Magic],
            refusal: "link-sites is unsupported for {entry} programs",
        },
        Admission {
            need: Need::StepOntoTarget,
            allowed: &[Magic],
            refusal: "a step onto the target is unsupported for {entry} programs",
        },
        // Only a site has a minion form and leaves Rubble behind.
        Admission {
            need: Need::SiteForm,
            allowed: &[SiteActivated],
            refusal: "transform-self and place-rubble are unsupported for {entry} programs",
        },
        Admission {
            need: Need::SiteChoice,
            allowed: &[Magic, Genesis, Activated, SiteActivated, TurnEnd],
            refusal: "choose-site is unsupported for {entry} programs",
        },
        // The flood lasts as long as the source that made it, so only a lasting source has one.
        Admission {
            need: Need::FloodSite,
            allowed: &[Activated, SiteActivated],
            refusal: "flood-site is unsupported for {entry} programs",
        },
        // Only a cast has been worked out; a source of its own could leave or be flooded with them.
        Admission {
            need: Need::FloodSites,
            allowed: &[Magic],
            refusal: "flood-sites is unsupported for {entry} programs",
        },
        // What a Magic or a dead minion would leave behind has no source in the realm.
        Admission {
            need: Need::SuppressSites,
            allowed: &[Genesis, TurnEnd],
            refusal: "suppress-sites is unsupported for {entry} programs",
        },
        Admission {
            need: Need::CastFromCollection,
            allowed: &[SiteGenesis],
            refusal: "cast-from-collection is unsupported for {entry} programs",
        },
        Admission {
            need: Need::OutsideCards,
            allowed: &[
                Magic,
                Genesis,
                SiteGenesis,
                Activated,
                TurnStart,
                TurnEnd,
                Deathrite,
            ],
            refusal: "choose-card is unsupported for {entry} programs",
        },
        Admission {
            need: Need::CastCard,
            allowed: &[Genesis, SiteGenesis],
            refusal: "cast-card is unsupported for {entry} programs",
        },
        Admission {
            need: Need::CastMarkedFromCollection,
            allowed: &[SiteGenesis],
            refusal: "cast-marked-from-collection is unsupported for {entry} programs",
        },
        Admission {
            need: Need::PullApart,
            allowed: &[Activated],
            refusal: "pull-apart is unsupported for {entry} programs",
        },
        Admission {
            need: Need::ShieldNearby,
            allowed: &[EntryContext::SiteGenesis],
            refusal: "shield-nearby is unsupported for {entry} programs",
        },
        Admission {
            need: Need::UseTrapAgain,
            allowed: &[SiteGenesis],
            refusal: "use-trap-again is unsupported for {entry} programs",
        },
        Admission {
            need: Need::ReactivateGenesis,
            allowed: &[SiteGenesis],
            refusal: "reactivate-genesis is unsupported for {entry} programs",
        },
        Admission {
            need: Need::RollFromCollection,
            allowed: &[SiteActivated],
            refusal: "roll-from-collection is unsupported for {entry} programs",
        },
        Admission {
            need: Need::RaiseDamage,
            allowed: &[SiteGenesis],
            refusal: "raise-damage-nearby is unsupported for {entry} programs",
        },
        Admission {
            need: Need::DrawOrPlaySite,
            allowed: &[Genesis],
            refusal: "draw-or-play-site is unsupported for {entry} programs",
        },
        Admission {
            need: Need::DrawHeldSpell,
            allowed: &[Genesis],
            refusal: "draw-held-spell is unsupported for {entry} programs",
        },
        Admission {
            need: Need::WhileSource,
            allowed: &[Genesis, TurnEnd],
            refusal: "disable while-source-in-realm is unsupported for {entry} programs",
        },
        // Only a cast can declare an artifact so far.
        Admission {
            need: Need::CardSelection,
            allowed: &[Magic],
            refusal: "minion-or-artifact selection is unsupported for {entry} programs",
        },
        // How minions that drown order against waiting Deathrites is not settled.
        Admission {
            need: Need::SubmergeHere,
            allowed: &[SiteTurnEnd, TurnEnd],
            refusal: "submerging at the source's site is unsupported for {entry} programs",
        },
        Admission {
            need: Need::Submerge,
            allowed: &[
                SiteTurnEnd,
                Magic,
                Genesis,
                TurnStart,
                TurnEnd,
                Activated,
                EntersPlace,
            ],
            refusal: "submerge is unsupported for {entry} programs",
        },
        Admission {
            need: Need::DestroyCards,
            allowed: &[Magic, Activated],
            refusal: "destroy-cards is unsupported for {entry} programs",
        },
        // Whether a minion that dies in one Deathrite keeps its own is not settled.
        Admission {
            need: Need::DisablingDamage,
            allowed: &[Magic, Genesis, Activated],
            refusal: "damage that disables is unsupported for {entry} programs",
        },
        // Each of these has been worked out only where a card needs it.
        Admission {
            need: Need::SacrificeSite,
            allowed: &[Magic],
            refusal: "sacrifice-site is unsupported for {entry} programs",
        },
        Admission {
            need: Need::SourceAnchored,
            allowed: &[Genesis],
            refusal: "sacrifice-site or a grid at the source is unsupported for {entry} programs",
        },
        Admission {
            need: Need::DamageWave,
            allowed: &[Magic],
            refusal: "a wave, moving rows or snow is unsupported for {entry} programs",
        },
        Admission {
            need: Need::PlayTopSite,
            allowed: &[Genesis],
            refusal: "play-top-site is unsupported for {entry} programs",
        },
        Admission {
            need: Need::ReplaceSites,
            allowed: &[Magic],
            refusal: "replace-sites is unsupported for {entry} programs",
        },
        Admission {
            need: Need::ReturnToHand,
            allowed: &[Genesis],
            refusal: "return-to-hand is unsupported for {entry} programs",
        },
        Admission {
            need: Need::Entered,
            allowed: &[EntersPlace],
            refusal: "entered requires an enters-place program",
        },
        // Only an Aura's own return has been checked.
        Admission {
            need: Need::ReturnSource,
            allowed: &[EntersPlace],
            refusal: "return-source-to-hand is unsupported for {entry} programs",
        },
        // Only an ability has been checked: the others need their own answer on a source that moves.
        Admission {
            need: Need::Surface,
            allowed: &[Activated],
            refusal: "surface is unsupported for {entry} programs",
        },
        Admission {
            need: Need::UnitsAtNearbySites,
            allowed: &[SiteActivated],
            refusal: "sites-near-source is unsupported for {entry} programs",
        },
        Admission {
            need: Need::EveryLevel,
            allowed: &[Genesis, SiteGenesis, SiteActivated],
            refusal: "a relation through every level is unsupported for {entry} programs",
        },
        Admission {
            need: Need::Push,
            allowed: &[SiteActivated, TurnEnd],
            refusal: "push is unsupported for {entry} programs",
        },
        // Each has been worked out only for a card that casts it.
        Admission {
            need: Need::ForMagic,
            allowed: &[Magic],
            refusal: "strike-own-site, slide, fire-trail, rearrange-area, orDisabledEnemy or others-near-chosen is unsupported \
                      for {entry} programs",
        },
        Admission {
            need: Need::MovesFromSite,
            allowed: &[Genesis, Activated, SiteActivated],
            refusal: "throw, swap-sites and carry-forward are unsupported for {entry} programs",
        },
        // A trigger can go on without its target, and what is near it then is not settled.
        Admission {
            need: Need::ChoiceNearTarget,
            allowed: &[Magic, Activated],
            refusal: "choosing a unit near the target is unsupported for {entry} programs",
        },
    ]
};

/// A fact about the source that switches its continuous effects on.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StaticCondition {
    /// The source currently holds a Ward mark.
    SourceHasWard,
    /// The source currently holds a Stealth mark.
    SourceHasStealth,
    /// The source is attacking: from declaring the attack until its fight or strike is over.
    SourceAttacking,
    /// The cemetery of the source's controller holds a site or a minion with `isBear`.
    CemeteryHasSiteOrBear,
    /// It is the opponent's turn.
    EnemyTurn,
    /// The source's controller has lost life this turn.
    LostLifeThisTurn,
    /// A minion of the source's controller died on the opponent's last turn.
    AllyDiedLastEnemyTurn,
    /// The source is further from its controller's own edge than each of their other units.
    AloneFurthestForward,
    /// No enemy unit is where the source is.
    NoEnemyHere,
    /// No allied Ward, on a unit or a site, is at the source's place or next to it.
    NoAlliedWardAdjacent,
    /// A minion carries the source artifact.
    BearerIsMinion,
    /// Either cemetery holds this card.
    AnyCemeteryHas(Box<str>),
    /// The source is in its controller's back row and none of these cards is a unit near it.
    OwnBackRowAwayFrom(Box<[Box<str>]>),
}

impl StaticCondition {
    /// Whether it is read from the source's own marks, attack or cemetery when the source is
    /// gathered.
    pub(crate) const fn asks_position(&self) -> bool {
        !matches!(
            self,
            Self::SourceHasWard
                | Self::SourceHasStealth
                | Self::SourceAttacking
                | Self::CemeteryHasSiteOrBear
        )
    }
}

/// A keyword a continuous effect can give.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StaticKeyword {
    /// Airborne.
    Airborne,
    /// Charge.
    Charge,
    /// Lethal.
    Lethal,
    /// Burrowing.
    Burrowing,
    /// Submerge.
    Submerge,
    /// Voidwalk.
    Voidwalk,
    /// Spellcaster of every element. Never given by a minion, whose own abilities could depend
    /// on who is a Spellcaster.
    Spellcaster,
}

/// Something a continuous effect can forbid.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StaticAct {
    /// Striking in a fight in which the unit was attacked or defended. It still strikes when
    /// it attacks or intercepts, and in a fight an effect made.
    StrikeBack,
    /// Being attacked. Once it defends, it still fights.
    BeAttacked,
    /// Having anyone else defend it.
    BeDefended,
    /// Having the units it attacks defended; sites still can be.
    TargetsBeDefended,
    /// Being the only one in the fight on the defending side.
    DefendAlone,
    /// Untapping, for any reason.
    Untap,
    /// Being hit by projectiles, which pass it.
    BeHitByProjectiles,
    /// Taking steps of its own between the surface and the water below it.
    SubmergeOrSurface,
    /// Taking steps of its own that end where the effect no longer reaches it.
    Leave,
    /// Being the target of Magic.
    BeTargetedByMagic,
    /// Being damaged by Magic.
    BeDamagedByMagic,
}

/// What a counted continuous amount counts, afresh each time it is read.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum StaticCount {
    /// Distinct units matching a query relative to the source.
    Count {
        /// The units to count.
        count: UnitCohort,
    },
    /// Site cards matching a query; Rubble is not a site.
    Sites {
        /// The sites to count.
        sites: SiteDestinationQuery,
    },
    /// Cards in the cemetery of the source's controller.
    Cemetery {
        /// Which of those cards to count.
        cemetery: CemeteryQuery,
    },
    /// Water sites in the body of water the source is in, flooded Rubble included; zero
    /// when the source is not in water.
    #[serde(rename_all = "camelCase")]
    BodyOfWater {
        /// Whose body of water, written `"source"`.
        body_of_water: SourceWord,
    },
    /// Land sites joined edge to edge with the site the source is on or under, that site and
    /// Rubble included; zero when the source is not at a land site.
    #[serde(rename_all = "camelCase")]
    ConnectedLand {
        /// Whose land, written `"source"`.
        connected_land: SourceWord,
    },
    /// Sites around the source, its own included, whoever controls them; never Rubble.
    #[serde(rename_all = "camelCase")]
    SourceSites {
        /// Which of those sites.
        source_sites: SourceSitesQuery,
    },
    /// Ward marks on units and sites anywhere, written `"realm"`.
    Wards {
        /// Where.
        wards: WardsWhere,
    },
    /// Squares without a site or Rubble in the rows the source is in, written `"source-row"`.
    Voids {
        /// Where.
        voids: VoidsWhere,
    },
}

/// Which sites around a source to count.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceSitesQuery {
    /// How far they reach.
    pub relation: SourceSitesRelation,
    /// Only sites that provide this element now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<DamageElement>,
}

/// How far a count of sites around the source reaches.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum SourceSitesRelation {
    /// Its own sites and those bordering them.
    Adjacent,
    /// Its own sites and those near them.
    Nearby,
}

/// Where Ward marks are counted.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum WardsWhere {
    /// Everywhere.
    Realm,
}

/// Where squares without a site are counted.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum VoidsWhere {
    /// The rows the source is in.
    SourceRow,
}

/// A filter over the cards in one cemetery. With no filter every card counts.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CemeteryQuery {
    /// Count only minion cards with this subtype.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtype: Option<SubtypeName>,
    /// Count only copies of the card with this id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_id: Option<Box<str>>,
}

/// One continuous effect.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "op", rename_all = "kebab-case", deny_unknown_fields)]
pub enum StaticEffect {
    /// Each matching unit has this much more power, once or for each thing counted.
    ModPower {
        /// The units affected, relative to the source.
        recipients: StaticRecipients,
        /// The power added, or added per counted thing.
        amount: u8,
        /// What multiplies `amount`, counted afresh each time the power is read.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        per: Option<StaticCount>,
    },
    /// Each matching minion has this keyword as a granted ability.
    GrantKeyword {
        /// The minions affected, relative to the source.
        recipients: StaticRecipients,
        /// The keyword given.
        keyword: StaticKeyword,
        /// Burrowing only: a minion may already be summoned underground where it would have it.
        #[serde(
            default,
            rename = "whileSummoned",
            skip_serializing_if = "std::ops::Not::not"
        )]
        while_summoned: bool,
    },
    /// Each matching minion has 0 printed power. What adds power still does.
    NoPower {
        /// The minions affected, relative to the source.
        recipients: StaticRecipients,
    },
    /// Each matching minion has Ranged of this many steps; the longest of several counts.
    GrantRanged {
        /// The minions affected, relative to the source.
        recipients: StaticRecipients,
        /// How far it shoots.
        steps: u8,
    },
    /// Each matching unit has this much more Movement.
    ModMovement {
        /// The units affected, relative to the source.
        recipients: StaticRecipients,
        /// The steps added.
        amount: u8,
    },
    /// The source's controller controls each matching minion. Applies before power.
    GainControl {
        /// The minions affected: one subtype across the whole realm, whoever controls them.
        recipients: UnitCohort,
    },
    /// Prevents damage to the source itself.
    PreventDamage {
        /// Always the source.
        recipients: StaticSelf,
        /// Which damage is prevented, or all of it when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<PreventedSource>,
        /// How often it is prevented, or always when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<PreventionLimit>,
    },
    /// The site or Rubble the source is on or under is a water site in addition to what it was.
    Flood {
        /// Always the source's own site, written `"source"`.
        site: SourceWord,
    },
    /// Damage the source would take happens as something else instead.
    ReplaceDamage {
        /// Always the source.
        recipients: StaticSelf,
        /// Which damage is replaced: all of it from one source.
        from: ReplacedSource,
        /// What happens instead, once for each source.
        with: DamageReplacementGain,
    },
    /// The source may not do this.
    Cannot {
        /// What is forbidden.
        act: StaticAct,
        /// The units affected, relative to the source.
        recipients: StaticRecipients,
    },
    /// These sites can't have this done to them.
    SitesCannot {
        /// What is forbidden.
        act: SiteAct,
        /// The sites, whoever controls them.
        sites: StaticSites,
    },
    /// These steps cost each matching minion nothing in its own move.
    FreeSteps {
        /// The minions affected, relative to the source.
        recipients: StaticRecipients,
        /// Which steps.
        between: FreeSteps,
    },
    /// Each matching unit moves as if opposite edges of the realm were connected.
    JoinedEdges {
        /// The units affected, relative to the source.
        recipients: StaticRecipients,
        /// Which edges.
        edges: RealmEdges,
    },
    /// Units move between the source, a site, and any void as if they were adjacent.
    LinkedToVoid {},
    /// The player who controls the source has this much more while they do: a bearer's controller
    /// for a carried artifact, nobody for a loose one.
    Provide {
        /// Mana on their own turn.
        #[serde(default, skip_serializing_if = "is_zero")]
        mana: u8,
        /// Each element once per threshold.
        #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
        elements: Box<[crate::facts::Element]>,
        /// Goes to the other player instead.
        #[serde(
            default,
            deserialize_with = "only_true",
            skip_serializing_if = "std::ops::Not::not"
        )]
        opponent: bool,
        /// This much for each.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        per: Option<StaticCount>,
    },
    /// A rule that only a card or two have.
    Special {
        /// Which one.
        what: StaticSpecial,
    },
    /// Minions may be cast to the sites the source is on, whoever controls those.
    OpenSites {
        /// Always the source's own sites, written `"source"`.
        sites: SourceWord,
        /// Both players may; otherwise only the source's controller.
        #[serde(
            default,
            deserialize_with = "only_true",
            skip_serializing_if = "std::ops::Not::not"
        )]
        anyone: bool,
        /// Only these minions, or all of them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cards: Option<OpenCards>,
        /// They need no threshold there.
        #[serde(
            default,
            rename = "noThreshold",
            deserialize_with = "only_true",
            skip_serializing_if = "std::ops::Not::not"
        )]
        no_threshold: bool,
    },
    /// What it costs to cast these cards, whoever casts them. Costs never go below 0.
    ChangeCosts {
        /// Which cards.
        cards: CostedCards,
        /// This much more, 1-20; exactly one of this and `less`.
        #[serde(default, skip_serializing_if = "is_zero")]
        more: u8,
        /// This much less, 1-20.
        #[serde(default, skip_serializing_if = "is_zero")]
        less: u8,
        /// Only for minions cast to these sites.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<CostedSites>,
    },
    /// Each matching minion has this much less power, never below 0.
    LosePower {
        /// The minions affected, relative to the source.
        recipients: StaticRecipients,
        /// How much less, 1-100.
        amount: u8,
    },
    /// Each matching minion is without this keyword, its own or given, whatever gave it.
    LoseKeyword {
        /// The minions affected, relative to the source.
        recipients: StaticRecipients,
        /// What they lose.
        keyword: LostKeyword,
    },
    /// Each matching minion loses this mark for good as soon as it matches.
    StripMark {
        /// The minions affected, relative to the source.
        recipients: StaticRecipients,
        /// What they lose.
        mark: StrippedMark,
        /// Sites near the source lose it too; only for Ward.
        #[serde(
            default,
            deserialize_with = "only_true",
            skip_serializing_if = "std::ops::Not::not"
        )]
        sites: bool,
    },
    /// Each matching minion is silenced or disabled. Of two sources that reach each other the one
    /// that arrived first keeps working.
    Suppress {
        /// The minions affected, relative to the source.
        recipients: StaticRecipients,
        /// Silenced or disabled.
        how: MinionSuppression,
    },
    /// These sites are silenced or disabled.
    SuppressSite {
        /// Which sites.
        sites: ReachedSites,
        /// Silenced or disabled.
        how: MinionSuppression,
    },
    /// Units can't cross this on the ground: a step from one surface to another without flying.
    NoCrossing {
        /// What they can't cross.
        border: StaticBorder,
        /// Whose units.
        #[serde(default)]
        controller: ControllerRelation,
    },
}

/// Somewhere outside the realm where a player's cards are.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CardZone {
    /// The controller's collection.
    Collection,
    /// The controller's hand.
    Hand,
    /// The controller's cemetery.
    OwnCemetery,
    /// Either cemetery.
    AnyCemetery,
    /// The opponent's cemetery.
    OpponentCemetery,
    /// The cemetery the last card was picked from.
    SameCemetery,
    /// The controller's cemetery, only minions that died this turn.
    OwnDeadThisTurn,
    /// What the controller has in the realm, sites aside.
    OwnRealm,
    /// The controller's spellbook.
    Spellbook,
    /// The controller's atlas.
    Atlas,
    /// The controller's hand and spellbook together.
    HandOrSpellbook,
    /// The controller's hand, cemetery and spellbook together.
    HandCemeteryOrSpellbook,
    /// What the controller looks at on top of their spellbook.
    Looked,
    /// The controller's collection, only artifacts of the rarity of the held card.
    CollectionLikeHeld,
    /// Everybody's artifacts in the realm.
    AnyRealm,
    /// Walls and Monuments adjacent to the source, sites too.
    WallsAndMonumentsBeside,
}

/// Where `bring-in-card` puts the card.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChosenCardPlace {
    /// Where the source is or was.
    Source,
    /// Somewhere near the source, its own place included.
    NearSource,
    /// Where the unit picked last is.
    Chosen,
    /// Atop the site picked last.
    ChosenSite,
}

/// Where `move-card` puts the card, always with its owner.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CardDestination {
    /// The hand.
    Hand,
    /// The cemetery.
    Cemetery,
    /// Out of the game.
    Banished,
    /// The top of its deck.
    DeckTop,
    /// The bottom of its deck.
    DeckBottom,
}

/// The kinds of card outside the realm a filter can name.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FilterKind {
    /// Artifacts.
    Artifact,
    /// Auras.
    Aura,
    /// Magic.
    Magic,
    /// Minions.
    Minion,
    /// Sites.
    Site,
    /// Anything but a site.
    Spell,
}

/// Which cards outside the realm something is about. Each field given must hold.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CardFilter {
    /// One named card, by its identity in the manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<Box<str>>,
    /// Of this kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<FilterKind>,
    /// Of this rarity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rarity: Option<crate::deck::Rarity>,
    /// With one of these subtypes.
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    pub subtypes: Box<[SubtypeName]>,
    /// Or, for a minion, with one of these `nameWords`.
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    pub or_name_words: Box<[SubtypeName]>,
    /// Only minions with the Airborne keyword.
    #[serde(
        default,
        deserialize_with = "only_true",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub airborne: bool,
    /// Only minions that are Evil.
    #[serde(
        default,
        deserialize_with = "only_true",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub evil: bool,
    /// Only minions with a printed cost of at most this much.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cost: Option<u8>,
}

impl CardFilter {
    fn validate(&self, path: &str) -> Result<(), String> {
        if self.card.as_deref().is_some_and(str::is_empty)
            || self.subtypes.len() > 8
            || self.or_name_words.len() > 8
        {
            return Err(format!("{path}.cards needs 1-8 words in each list"));
        }
        if !self.subtypes.is_empty()
            && !matches!(self.kind, Some(FilterKind::Minion | FilterKind::Artifact))
        {
            return Err(format!("{path}.cards.subtypes needs minions or artifacts"));
        }
        if !self.or_name_words.is_empty() && self.kind != Some(FilterKind::Minion) {
            return Err(format!("{path}.cards.orNameWords needs minions"));
        }
        if (self.airborne || self.evil || self.max_cost.is_some())
            && self.kind != Some(FilterKind::Minion)
        {
            return Err(format!("{path}.cards needs minions for what it asks"));
        }
        Ok(())
    }

    /// Whether this card is one of them. A token is never outside the realm.
    #[must_use]
    pub fn accepts(&self, id: &str, facts: &crate::facts::CardFacts) -> bool {
        use crate::facts::CardFacts;

        let (kind, rarity, subtypes): (_, _, &[String]) = match facts {
            CardFacts::Avatar(_) => return false,
            CardFacts::Site(facts) => (
                FilterKind::Site,
                facts
                    .rarity
                    .or(facts.ordinary.then_some(crate::deck::Rarity::Ordinary)),
                facts.subtypes.as_deref().unwrap_or_default(),
            ),
            CardFacts::Aura(facts) => (
                FilterKind::Aura,
                facts
                    .rarity
                    .or(facts.ordinary.then_some(crate::deck::Rarity::Ordinary)),
                &[],
            ),
            CardFacts::Magic(facts) => (
                FilterKind::Magic,
                facts
                    .rarity
                    .or(facts.ordinary.then_some(crate::deck::Rarity::Ordinary)),
                &[],
            ),
            CardFacts::Artifact(facts) => (
                FilterKind::Artifact,
                facts.rarity,
                facts.subtypes.as_deref().unwrap_or_default(),
            ),
            CardFacts::Minion(facts) => (
                FilterKind::Minion,
                facts
                    .rarity
                    .or(facts.ordinary.then_some(crate::deck::Rarity::Ordinary)),
                facts.subtypes.as_deref().unwrap_or_default(),
            ),
        };
        let named = |words: &[SubtypeName], own: &[String]| {
            words
                .iter()
                .any(|word| own.iter().any(|own| own == word.as_str()))
        };
        let words_hold = (self.subtypes.is_empty() && self.or_name_words.is_empty())
            || named(&self.subtypes, subtypes)
            || matches!(facts, CardFacts::Minion(facts) if named(&self.or_name_words, &facts.name_words));
        self.card.as_deref().is_none_or(|only| only == id)
            && self.kind.is_none_or(|only| {
                only == kind || (only == FilterKind::Spell && kind != FilterKind::Site)
                    // An Automaton is an artifact as well.
                    || (only == FilterKind::Artifact
                        && kind == FilterKind::Minion
                        && (subtypes.iter().any(|own| own == "Automaton")
                            || matches!(facts, CardFacts::Minion(facts) if facts.also_artifact)))
            })
            && self.rarity.is_none_or(|only| rarity == Some(only))
            && words_hold
            && (!self.airborne || matches!(facts, CardFacts::Minion(facts) if facts.airborne))
            && (!self.evil || matches!(facts, CardFacts::Minion(facts) if facts.is_evil()))
            && self.max_cost.is_none_or(|most| {
                matches!(facts, CardFacts::Minion(facts)
                    if facts.mana_cost.is_some_and(|cost| cost <= u64::from(most)))
            })
    }
}

/// Minions with a subtype, or with a word in their name. They must list their subtypes.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenCards {
    /// Of this subtype.
    pub subtype: SubtypeName,
    /// Or with one of these `nameWords`.
    #[serde(
        default,
        rename = "orNameWords",
        skip_serializing_if = "<[_]>::is_empty"
    )]
    pub or_name_words: Box<[SubtypeName]>,
}

/// The cards whose cost a continuous effect changes.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CostedCards {
    /// Minions alone, or every spell.
    pub kind: CostedKind,
    /// Only of this rarity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rarity: Option<crate::deck::Rarity>,
}

/// The kinds of card a cost change can name.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CostedKind {
    /// Minions.
    Minion,
    /// Artifacts, Auras, Magic and minions.
    Spell,
}

/// The sites a cheaper or dearer minion is cast to.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CostedSites {
    /// The source site.
    Source,
    /// The source site and those near it.
    NearSource,
}

/// A keyword a continuous effect takes away.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LostKeyword {
    /// Airborne.
    Airborne,
    /// Charge.
    Charge,
    /// Stealth, while this lasts.
    Stealth,
}

/// A mark a continuous effect takes away for good.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StrippedMark {
    /// Stealth.
    Stealth,
    /// Ward.
    Ward,
}

/// What a continuous effect does to a minion or a site as a whole.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MinionSuppression {
    /// Without its own abilities.
    Silenced,
    /// Disabled.
    Disabled,
}

/// Sites named from a continuous effect's source.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReachedSites {
    /// The site the source is at.
    Source,
    /// The one in front of it, as its controller looks at the realm.
    AheadOfSource,
    /// Every other site near it.
    OthersNearSource,
}

/// Something a continuous effect can forbid doing to a site.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SiteAct {
    /// Being attacked.
    BeAttacked,
}

/// Sites relative to the source of a continuous effect.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StaticSites {
    /// The source itself, or the sites it is on.
    Source,
    /// Those and every site near them.
    NearSource,
}

/// Steps that cost nothing.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FreeSteps {
    /// From a location at a water site to another, above or below.
    Water,
    /// From a land site to another, neither with a unit besides the one that moves.
    EmptyLand,
    /// To the left or right.
    Sideways,
}

/// Opposite edges of the realm.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RealmEdges {
    /// The top and the bottom.
    TopBottom,
    /// The left and the right.
    Sides,
    /// Both pairs.
    Both,
}

/// A border a continuous effect closes.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StaticBorder {
    /// Every border of the source's square, inward only.
    IntoSource,
    /// The border ahead of the source, as its controller faces, in both directions.
    AheadOfSource,
}

/// Damage told apart by the card that deals it.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PreventedSource {
    /// Damage dealt by a site itself, never by something standing there.
    pub site: PreventedSite,
}

/// The sites whose damage is prevented, whoever controls them.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PreventedSite {
    /// The printed subtype the site must have.
    pub subtype: SubtypeName,
}

/// Damage told apart by an element of the card that deals it, or that its ability names.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReplacedSource {
    /// The element. One of several is enough.
    pub element: DamageElement,
}

/// What a source gains in place of damage.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DamageReplacementGain {
    /// What is gained.
    pub gain: GainedPower,
    /// How much of it, for each source whose damage is replaced.
    pub amount: u8,
    /// How long it stays.
    pub duration: GainDuration,
}

/// Exactly the string `"power"`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct GainedPower;

impl TryFrom<String> for GainedPower {
    type Error = String;

    fn try_from(word: String) -> Result<Self, Self::Error> {
        if word == "power" {
            Ok(Self)
        } else {
            Err("gain must be \"power\"".to_owned())
        }
    }
}

impl From<GainedPower> for String {
    fn from(_: GainedPower) -> Self {
        "power".to_owned()
    }
}

/// Exactly the string `"this-turn"`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct GainDuration;

impl TryFrom<String> for GainDuration {
    type Error = String;

    fn try_from(word: String) -> Result<Self, Self::Error> {
        if word == "this-turn" {
            Ok(Self)
        } else {
            Err("duration must be \"this-turn\"".to_owned())
        }
    }
}

impl From<GainDuration> for String {
    fn from(_: GainDuration) -> Self {
        "this-turn".to_owned()
    }
}

/// How often damage is prevented.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub enum PreventionLimit {
    /// The first time in each turn, any player's, that the source would be dealt damage.
    FirstEachTurn,
}

impl TryFrom<String> for PreventionLimit {
    type Error = String;

    fn try_from(word: String) -> Result<Self, Self::Error> {
        if word == "first-each-turn" {
            Ok(Self::FirstEachTurn)
        } else {
            Err("limit must be \"first-each-turn\"".to_owned())
        }
    }
}

impl From<PreventionLimit> for String {
    fn from(limit: PreventionLimit) -> Self {
        match limit {
            PreventionLimit::FirstEachTurn => "first-each-turn".to_owned(),
        }
    }
}

/// Who a continuous effect applies to.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub enum StaticRecipients {
    /// The source itself, written `"self"`.
    Source(StaticSelf),
    /// Whoever carries the source, an artifact, written `"bearer"`.
    Bearer(StaticBearer),
    /// The units matching a query relative to the source.
    Query(UnitCohort),
}

/// The spelling of [`StaticRecipients::Bearer`].
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum StaticBearer {
    /// Whoever carries the source.
    Bearer,
}

/// What kind of card a continuous program is written on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StaticHost {
    /// A minion.
    Minion,
    /// An avatar.
    Avatar,
    /// A site.
    Site,
    /// An artifact.
    Artifact,
    /// An Aura.
    Aura,
}

/// Exactly the string `"source"`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct SourceWord;

impl TryFrom<String> for SourceWord {
    type Error = String;

    fn try_from(word: String) -> Result<Self, Self::Error> {
        if word == "source" {
            Ok(Self)
        } else {
            Err("must be the word \"source\"".to_owned())
        }
    }
}

impl From<SourceWord> for String {
    fn from(_: SourceWord) -> Self {
        "source".to_owned()
    }
}

/// The spelling of [`StaticRecipients::Source`]: exactly the string `"self"`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct StaticSelf;

impl TryFrom<String> for StaticSelf {
    type Error = String;

    fn try_from(word: String) -> Result<Self, Self::Error> {
        if word == "self" {
            Ok(Self)
        } else {
            Err("recipients must be \"self\" or a unit query".to_owned())
        }
    }
}

impl From<StaticSelf> for String {
    fn from(_: StaticSelf) -> Self {
        "self".to_owned()
    }
}

impl StaticProgram {
    /// Whether it has this rule of a card or two.
    pub(crate) fn has_special(&self, wanted: StaticSpecial) -> bool {
        self.effects
            .iter()
            .any(|effect| matches!(effect, StaticEffect::Special { what } if *what == wanted))
    }

    /// Reads a program from card data, admitting exactly one spelling of each shape:
    /// objects are never written as arrays, and a word is never written as an object.
    ///
    /// # Errors
    ///
    /// Returns the first shape or validation error.
    pub fn from_json(value: &serde_json::Value) -> Result<Self, String> {
        fn strict(value: &serde_json::Value, key: Option<&str>) -> Result<(), String> {
            match value {
                serde_json::Value::Array(items) if key == Some("effects") => {
                    items.iter().try_for_each(|item| match item {
                        serde_json::Value::Object(_) => strict(item, None),
                        _ => Err("each effect must be an object".to_owned()),
                    })
                }
                serde_json::Value::Array(items)
                    if matches!(
                        key,
                        Some("elements" | "orNameWords" | "own-back-row-away-from")
                    ) && items.iter().all(serde_json::Value::is_string) =>
                {
                    Ok(())
                }
                serde_json::Value::Array(_) => {
                    Err("arrays are only admitted for effects".to_owned())
                }
                // A word such as a keyword is never written as an object.
                serde_json::Value::Object(_)
                    if key.is_some_and(|key| {
                        !matches!(
                            key,
                            "area"
                                | "cemetery"
                                | "cards"
                                | "condition"
                                | "count"
                                | "from"
                                | "per"
                                | "realm"
                                | "recipients"
                                | "site"
                                | "sites"
                                | "sourceSites"
                                | "with"
                        )
                    }) =>
                {
                    Err(format!("{} must be a word", key.unwrap_or_default()))
                }
                serde_json::Value::Object(fields) => {
                    fields.iter().try_for_each(|(name, field)| match field {
                        // Optional fields may be null; a null never names a variant.
                        serde_json::Value::Null
                            if !matches!(
                                name.as_str(),
                                "cardId"
                                    | "condition"
                                    | "kind"
                                    | "orSubtype"
                                    | "per"
                                    | "region"
                                    | "relation"
                                    | "subtype"
                            ) =>
                        {
                            Err(format!("{name} cannot be null"))
                        }
                        _ => strict(field, Some(name)),
                    })
                }
                _ => Ok(()),
            }
        }
        if !value.is_object() {
            return Err("must be an object".to_owned());
        }
        strict(value, None)?;
        let program: Self =
            serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
        program.validate()?;
        Ok(program)
    }

    /// Whether any query in the program filters by subtype.
    #[must_use]
    pub fn reads_subtypes(&self) -> bool {
        let cohort = |recipients: &StaticRecipients| matches!(recipients, StaticRecipients::Query(cohort) if cohort.subtype.is_some());
        self.effects.iter().any(|effect| match effect {
            StaticEffect::ModPower {
                recipients, per, ..
            } => {
                cohort(recipients)
                    || match per {
                        Some(StaticCount::Count { count }) => count.subtype.is_some(),
                        // With a card id only that card is asked for its subtypes.
                        Some(StaticCount::Cemetery { cemetery }) => {
                            cemetery.subtype.is_some() && cemetery.card_id.is_none()
                        }
                        Some(
                            StaticCount::Sites { .. }
                            | StaticCount::BodyOfWater { .. }
                            | StaticCount::SourceSites { .. }
                            | StaticCount::Wards { .. }
                            | StaticCount::Voids { .. }
                            | StaticCount::ConnectedLand { .. },
                        )
                        | None => false,
                    }
            }
            StaticEffect::GrantKeyword { recipients, .. }
            | StaticEffect::NoPower { recipients }
            | StaticEffect::GrantRanged { recipients, .. }
            | StaticEffect::ModMovement { recipients, .. }
            | StaticEffect::FreeSteps { recipients, .. }
            | StaticEffect::JoinedEdges { recipients, .. }
            | StaticEffect::LoseKeyword { recipients, .. }
            | StaticEffect::LosePower { recipients, .. }
            | StaticEffect::StripMark { recipients, .. }
            | StaticEffect::Suppress { recipients, .. }
            | StaticEffect::Cannot { recipients, .. } => cohort(recipients),
            StaticEffect::GainControl { recipients } => recipients.subtype.is_some(),
            StaticEffect::Flood { .. }
            | StaticEffect::SitesCannot { .. }
            | StaticEffect::OpenSites { .. }
            | StaticEffect::Special { .. }
            | StaticEffect::LinkedToVoid {}
            | StaticEffect::SuppressSite { .. }
            | StaticEffect::Provide { .. }
            | StaticEffect::ChangeCosts { .. }
            | StaticEffect::NoCrossing { .. } => false,
            StaticEffect::PreventDamage { .. } | StaticEffect::ReplaceDamage { .. } => false,
        })
    }

    /// The element of the damage the source replaces, and the power it gains for each source of
    /// it. The program has at most one such effect.
    #[must_use]
    pub fn damage_replacement(&self) -> Option<(crate::facts::Element, u8)> {
        self.effects.iter().find_map(|effect| match effect {
            StaticEffect::ReplaceDamage { from, with, .. } => {
                Some((from.element.element(), with.amount))
            }
            _ => None,
        })
    }

    /// What the program prevents of the damage to its own source. It has at most one such effect.
    #[must_use]
    pub fn damage_prevention(&self) -> Option<(Option<PreventedSource>, Option<PreventionLimit>)> {
        self.effects.iter().find_map(|effect| match effect {
            StaticEffect::PreventDamage { from, limit, .. } => Some((*from, *limit)),
            _ => None,
        })
    }

    /// The subtype of the minions the program takes control of.
    #[must_use]
    pub fn controlled_subtype(&self) -> Option<&SubtypeName> {
        self.effects.iter().find_map(|effect| match effect {
            StaticEffect::GainControl { recipients } => recipients.subtype.as_ref(),
            _ => None,
        })
    }

    /// Whether the program takes control of minions.
    #[must_use]
    pub fn gains_control(&self) -> bool {
        self.controlled_subtype().is_some()
    }

    /// Whether the source floods the site it is at.
    #[must_use]
    pub fn floods_own_site(&self) -> bool {
        self.effects
            .iter()
            .any(|effect| matches!(effect, StaticEffect::Flood { .. }))
    }

    /// Whether any amount counts the water or land joined to the source's own site.
    #[must_use]
    pub fn counts_connected_sites(&self) -> bool {
        self.effects.iter().any(|effect| {
            matches!(
                effect,
                StaticEffect::ModPower {
                    per: Some(StaticCount::BodyOfWater { .. } | StaticCount::ConnectedLand { .. }),
                    ..
                }
            )
        })
    }

    /// Whether any effect changes power.
    #[must_use]
    pub fn modifies_power(&self) -> bool {
        self.effects
            .iter()
            .any(|effect| matches!(effect, StaticEffect::ModPower { .. }))
    }

    /// The card ids whose cemetery copies the program counts only when they print a subtype.
    pub fn cemetery_subtyped_card_ids(&self) -> impl Iterator<Item = &str> {
        self.effects.iter().filter_map(|effect| match effect {
            StaticEffect::ModPower {
                per: Some(StaticCount::Cemetery { cemetery }),
                ..
            } if cemetery.subtype.is_some() => cemetery.card_id.as_deref(),
            _ => None,
        })
    }

    /// Checks what this kind of card can be the source of.
    ///
    /// # Errors
    /// Returns the first effect that is not settled for it.
    pub fn admit(&self, host: StaticHost) -> Result<(), String> {
        let fits = match &self.condition {
            None => true,
            Some(StaticCondition::NoEnemyHere) => host != StaticHost::Avatar,
            Some(StaticCondition::BearerIsMinion) => host == StaticHost::Artifact,
            Some(StaticCondition::AnyCemeteryHas(card)) if card.is_empty() => false,
            Some(StaticCondition::OwnBackRowAwayFrom(cards))
                if cards.is_empty() || cards.iter().any(|card| card.is_empty()) =>
            {
                false
            }
            Some(_) => host == StaticHost::Minion,
        };
        if !fits {
            return Err("condition needs another kind of source".to_owned());
        }
        for (index, effect) in self.effects.iter().enumerate() {
            let path = format!("effects[{index}]");
            let recipients = match effect {
                StaticEffect::ModPower { recipients, .. }
                | StaticEffect::GrantKeyword { recipients, .. }
                | StaticEffect::NoPower { recipients }
                | StaticEffect::GrantRanged { recipients, .. }
                | StaticEffect::FreeSteps { recipients, .. }
                | StaticEffect::JoinedEdges { recipients, .. }
                | StaticEffect::LoseKeyword { recipients, .. }
                | StaticEffect::LosePower { recipients, .. }
                | StaticEffect::StripMark { recipients, .. }
                | StaticEffect::Suppress { recipients, .. }
                | StaticEffect::ModMovement { recipients, .. } => recipients,
                StaticEffect::Cannot { act, recipients } => {
                    if *act == StaticAct::StrikeBack {
                        if host == StaticHost::Minion {
                            continue;
                        }
                        return Err(format!("{path} needs a minion source"));
                    }
                    recipients
                }
                StaticEffect::Provide { .. } => {
                    if !matches!(
                        host,
                        StaticHost::Minion | StaticHost::Artifact | StaticHost::Site
                    ) || self.condition.is_some()
                    {
                        return Err(format!("{path} needs a minion, site or artifact source"));
                    }
                    continue;
                }
                StaticEffect::ChangeCosts { to, .. } => {
                    if to.is_some() && host != StaticHost::Site {
                        return Err(format!("{path}.to needs a site source"));
                    }
                    if self.condition.is_some() {
                        return Err(format!("{path} cannot depend on a condition"));
                    }
                    continue;
                }
                StaticEffect::SuppressSite { .. } => {
                    if !matches!(host, StaticHost::Site | StaticHost::Artifact) {
                        return Err(format!("{path} needs a site or artifact source"));
                    }
                    continue;
                }
                StaticEffect::Special { what } => {
                    if !what.hosts().contains(&host) || self.condition.is_some() {
                        return Err(format!("{path} is unsupported for this card"));
                    }
                    continue;
                }
                StaticEffect::OpenSites { .. } => {
                    if !matches!(
                        host,
                        StaticHost::Minion | StaticHost::Site | StaticHost::Aura
                    ) || self.condition.is_some()
                    {
                        return Err(format!("{path} needs a minion, site or Aura source"));
                    }
                    continue;
                }
                StaticEffect::SitesCannot { .. } => {
                    if host == StaticHost::Aura {
                        return Err(format!("{path} is unsupported for an Aura"));
                    }
                    continue;
                }
                StaticEffect::NoCrossing {
                    border: StaticBorder::IntoSource,
                    ..
                } if host == StaticHost::Artifact => continue,
                StaticEffect::NoCrossing { .. } | StaticEffect::LinkedToVoid {} => {
                    if host != StaticHost::Site {
                        return Err(format!("{path} needs a site source"));
                    }
                    continue;
                }
                StaticEffect::GainControl { .. }
                | StaticEffect::PreventDamage { .. }
                | StaticEffect::Flood { .. }
                | StaticEffect::ReplaceDamage { .. } => {
                    if host == StaticHost::Minion {
                        continue;
                    }
                    return Err(format!("{path} needs a minion source"));
                }
            };
            match (recipients, host) {
                (StaticRecipients::Source(_), StaticHost::Minion)
                | (StaticRecipients::Bearer(_), StaticHost::Artifact) => {}
                (StaticRecipients::Source(_), StaticHost::Avatar)
                    if matches!(
                        effect,
                        StaticEffect::ModPower { .. } | StaticEffect::ModMovement { .. }
                    ) => {}
                (StaticRecipients::Query(_), _) => {}
                _ => return Err(format!("{path}.recipients is unsupported for this card")),
            }
            if let StaticEffect::GrantKeyword {
                recipients,
                keyword,
                while_summoned: true,
            } = effect
                && !(host != StaticHost::Minion
                    && *keyword == StaticKeyword::Burrowing
                    && matches!(recipients, StaticRecipients::Query(cohort)
                        if cohort.controller == ControllerRelation::Any))
            {
                return Err(format!("{path}.whileSummoned is unsupported here"));
            }
            if host == StaticHost::Minion
                && matches!(
                    effect,
                    StaticEffect::GrantKeyword {
                        keyword: StaticKeyword::Spellcaster,
                        ..
                    }
                )
            {
                return Err(format!(
                    "{path}.keyword spellcaster cannot come from a minion"
                ));
            }
        }
        Ok(())
    }

    /// Checks the bounds and the selector shapes a continuous effect can evaluate.
    ///
    /// # Errors
    /// Returns the first violated rule.
    pub fn validate(&self) -> Result<(), String> {
        if self.effects.is_empty() || self.effects.len() > 8 {
            return Err("effects must contain 1-8 continuous effects".to_owned());
        }
        for (index, effect) in self.effects.iter().enumerate() {
            let path = format!("effects[{index}]");
            check_site_queries(QueryOperation::Static(effect))?;
            match effect {
                StaticEffect::ModPower {
                    recipients,
                    amount,
                    per,
                } => {
                    if *amount == 0 || *amount > 100 {
                        return Err(format!("{path}.amount must be 1-100"));
                    }
                    if let StaticRecipients::Query(cohort) = recipients {
                        validate_static_cohort(cohort)
                            .map_err(|error| format!("{path}.recipients {error}"))?;
                    }
                    match per {
                        Some(StaticCount::Count { count }) => validate_static_cohort(count)
                            .map_err(|error| format!("{path}.per.count {error}"))?,
                        Some(StaticCount::Cemetery { cemetery })
                            if cemetery.card_id.as_deref().is_some_and(str::is_empty) =>
                        {
                            return Err(format!("{path}.per.cemetery.cardId is empty"));
                        }
                        // Every site area can be read at any time from a realm source.
                        None
                        | Some(
                            StaticCount::Sites { .. }
                            | StaticCount::Cemetery { .. }
                            | StaticCount::BodyOfWater { .. }
                            | StaticCount::SourceSites { .. }
                            | StaticCount::Wards { .. }
                            | StaticCount::Voids { .. }
                            | StaticCount::ConnectedLand { .. },
                        ) => {}
                    }
                }
                StaticEffect::JoinedEdges { recipients, .. } => {
                    if let StaticRecipients::Query(cohort) = recipients {
                        validate_static_cohort(cohort)
                            .map_err(|error| format!("{path}.recipients {error}"))?;
                    }
                }
                StaticEffect::ModMovement { recipients, amount } => {
                    if *amount == 0 || *amount > 100 {
                        return Err(format!("{path}.amount must be 1-100"));
                    }
                    if let StaticRecipients::Query(cohort) = recipients {
                        validate_static_cohort(cohort)
                            .map_err(|error| format!("{path}.recipients {error}"))?;
                    }
                }
                StaticEffect::GrantRanged { steps: 0, .. } => {
                    return Err(format!("{path}.steps must be 1-255"));
                }
                StaticEffect::GrantKeyword { recipients, .. }
                | StaticEffect::NoPower { recipients }
                | StaticEffect::FreeSteps { recipients, .. }
                | StaticEffect::GrantRanged { recipients, .. } => {
                    if let StaticRecipients::Query(cohort) = recipients {
                        validate_static_cohort(cohort)
                            .map_err(|error| format!("{path}.recipients {error}"))?;
                        if cohort.kind != Some(UnitKind::Minion) {
                            return Err(format!("{path}.recipients must be kind minion"));
                        }
                    }
                }
                StaticEffect::GainControl { recipients } => {
                    validate_static_cohort(recipients)
                        .map_err(|error| format!("{path}.recipients {error}"))?;
                    // Other queries need an order between sources that is not worked out.
                    if recipients.area != (UnitArea::Realm { region: None })
                        || recipients.controller != ControllerRelation::Any
                        || recipients.exclude_source
                        || recipients.subtype.is_none()
                        || recipients.or_subtype.is_some()
                    {
                        return Err(format!(
                            "{path}.recipients must be every minion of one subtype across the realm"
                        ));
                    }
                    if self.condition.is_some() {
                        return Err(format!("{path} cannot have a condition"));
                    }
                    if self.effects[..index]
                        .iter()
                        .any(|earlier| matches!(earlier, StaticEffect::GainControl { .. }))
                    {
                        return Err("effects can gain control once".to_owned());
                    }
                }
                StaticEffect::PreventDamage { from, limit, .. } => {
                    // "The first time" of some damage or of any damage is not settled.
                    if from.is_some() && limit.is_some() {
                        return Err(format!("{path} cannot use both from and limit"));
                    }
                    if self.condition.is_some()
                        && (self.condition != Some(StaticCondition::SourceAttacking)
                            || from.is_some()
                            || limit.is_some())
                    {
                        return Err(format!("{path} cannot depend on a condition"));
                    }
                }
                StaticEffect::Flood { .. } => {
                    // It is read while the terrain is worked out, which other effects ask about.
                    if self.effects.len() > 1 || self.condition.is_some() {
                        return Err(format!(
                            "{path} must be the only effect, without a condition"
                        ));
                    }
                }
                StaticEffect::ReplaceDamage { with, .. } => {
                    if !(1..=100).contains(&with.amount) {
                        return Err(format!("{path}.with.amount must be 1-100"));
                    }
                    if self.condition.is_some() {
                        return Err(format!("{path} cannot depend on a condition"));
                    }
                }
                StaticEffect::Cannot { act, recipients } => match recipients {
                    StaticRecipients::Query(_) if *act == StaticAct::StrikeBack => {
                        return Err(format!("{path}.recipients must be self"));
                    }
                    StaticRecipients::Query(cohort) => {
                        validate_static_cohort(cohort)
                            .map_err(|error| format!("{path}.recipients {error}"))?;
                        let minions_only = matches!(
                            act,
                            StaticAct::Untap | StaticAct::SubmergeOrSurface | StaticAct::Leave
                        );
                        if minions_only && cohort.kind != Some(UnitKind::Minion) {
                            return Err(format!("{path}.recipients must be kind minion"));
                        }
                    }
                    StaticRecipients::Source(_) | StaticRecipients::Bearer(_) => {
                        if *act == StaticAct::Leave {
                            return Err(format!("{path}.recipients must be a query"));
                        }
                    }
                },
                StaticEffect::LosePower {
                    amount: 0 | 101.., ..
                } => return Err(format!("{path}.amount must be 1-100")),
                StaticEffect::LosePower { recipients, .. }
                | StaticEffect::LoseKeyword { recipients, .. }
                | StaticEffect::StripMark { recipients, .. }
                | StaticEffect::Suppress { recipients, .. } => {
                    let StaticRecipients::Query(cohort) = recipients else {
                        return Err(format!("{path}.recipients must be a query"));
                    };
                    validate_static_cohort(cohort)
                        .map_err(|error| format!("{path}.recipients {error}"))?;
                    if cohort.kind != Some(UnitKind::Minion) || cohort.disabled {
                        return Err(format!("{path}.recipients must be kind minion"));
                    }
                    if let StaticEffect::StripMark {
                        mark: StrippedMark::Stealth,
                        sites: true,
                        ..
                    } = effect
                    {
                        return Err(format!("{path}.sites goes with ward"));
                    }
                    if matches!(effect, StaticEffect::Suppress { .. }) && self.condition.is_some() {
                        return Err(format!("{path} cannot depend on a condition"));
                    }
                }
                StaticEffect::ChangeCosts {
                    cards,
                    more,
                    less,
                    to,
                } => {
                    if (*more == 0) == (*less == 0) || *more > 20 || *less > 20 {
                        return Err(format!("{path} must be 1-20 more or less"));
                    }
                    if to.is_some() && cards.kind != CostedKind::Minion {
                        return Err(format!("{path}.to goes with minions"));
                    }
                }
                StaticEffect::Provide {
                    mana,
                    elements,
                    per,
                    ..
                } => {
                    match per {
                        None => {}
                        Some(StaticCount::Count { count }) if count.subtype.is_none() => {
                            validate_static_cohort(count)
                                .map_err(|error| format!("{path}.per {error}"))?;
                        }
                        Some(_) => {
                            return Err(format!("{path}.per must count units of any type"));
                        }
                    }
                    if *mana > 20 || elements.len() > 8 || (*mana == 0 && elements.is_empty()) {
                        return Err(format!("{path} must provide 1-20 mana or 1-8 thresholds"));
                    }
                }
                StaticEffect::Special { .. } => {}
                StaticEffect::OpenSites {
                    cards,
                    no_threshold,
                    ..
                } => {
                    if *no_threshold && cards.is_none() {
                        return Err(format!("{path}.noThreshold goes with cards"));
                    }
                    if cards
                        .as_ref()
                        .is_some_and(|cards| cards.or_name_words.len() > 8)
                    {
                        return Err(format!("{path}.cards names too many words"));
                    }
                }
                StaticEffect::SitesCannot { .. }
                | StaticEffect::SuppressSite { .. }
                | StaticEffect::NoCrossing { .. }
                | StaticEffect::LinkedToVoid {} => {}
            }
        }
        // Players would choose the order of two such effects.
        let answers = self.effects.iter().filter(|effect| {
            matches!(
                effect,
                StaticEffect::PreventDamage { .. } | StaticEffect::ReplaceDamage { .. }
            )
        });
        if answers.count() > 1 {
            return Err("effects can prevent or replace damage only once".to_owned());
        }
        Ok(())
    }
}

/// A continuous effect has no declared location and measures only "nearby": the source's
/// own region and footprint, or the whole realm.
fn validate_static_cohort(cohort: &UnitCohort) -> Result<(), String> {
    if cohort.exclude_caster {
        return Err("excludeCaster requires a Magic spellcaster".to_owned());
    }
    match (cohort.area, cohort.relation) {
        (
            UnitArea::Source,
            Some(
                SpatialRelation::Nearby
                | SpatialRelation::Adjacent
                | SpatialRelation::Here
                | SpatialRelation::SourceSite,
            ),
        )
        | (
            UnitArea::Realm { .. }
            | UnitArea::SitesNearSource
            | UnitArea::SourceBodyOfWater
            | UnitArea::AboveSource,
            None,
        ) => {}
        (UnitArea::Source, _) => {
            return Err(
                "near the source must use relation nearby, adjacent, here or source-site"
                    .to_owned(),
            );
        }
        (UnitArea::Realm { .. }, Some(_)) => {
            return Err("across the realm cannot use a relation".to_owned());
        }
        (UnitArea::Location, _) => return Err("cannot use a declared location".to_owned()),
        (UnitArea::ChosenSite, _) => return Err("cannot use a chosen site".to_owned()),
        (UnitArea::Impact, _) => return Err("cannot use an impact".to_owned()),
        (UnitArea::SourceBodyOfWater | UnitArea::SitesNearSource | UnitArea::AboveSource, _) => {
            return Err("sites around the source cannot use a relation".to_owned());
        }
        (UnitArea::OthersNearChosen, _) => {
            return Err("cannot use a chosen unit".to_owned());
        }
    }
    if cohort.or_subtype.is_some() && cohort.subtype.is_none() {
        return Err("orSubtype requires subtype".to_owned());
    }
    if cohort.subtype.is_some() && cohort.kind != Some(UnitKind::Minion) {
        return Err("subtype requires kind minion".to_owned());
    }
    if cohort.without_keyword.is_some() {
        return Err("cannot use withoutKeyword".to_owned());
    }
    // Asking who is disabled while working out what is in effect would go in a circle.
    if cohort.disabled {
        return Err("cannot use disabled".to_owned());
    }
    Ok(())
}

/// What a projectile deals to a unit it hits.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ProjectileAmount {
    /// The same amount to every unit hit, without a range limit.
    Each(Quantity),
    /// An amount for each location in order, the shooter's own first. A location without a hit
    /// still uses up its amount, and the projectile ends after the last one. Unlike a single
    /// amount, which lands as one group, each location settles before the next is reached.
    ByLocation(Box<[u8]>),
}

/// Which sites a `replace-sites` replaces, and in which order.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReplacedSites {
    /// The caster's column, from its controller's own back row forward.
    ColumnForward,
}

/// The square a damage grid is measured from.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", rename_all = "kebab-case")]
pub enum GridAnchor {
    /// The declared target location. The grid must look the same from every side.
    Target,
    /// Where the last projectile hit. A projectile that hit nothing leaves no grid. The grid must
    /// look the same from every side.
    Impact,
    /// The location the chosen direction starts from.
    ShotOrigin,
    /// Where the source stands. The grid must look the same from every side, and spares the
    /// source itself.
    Source,
}

impl TryFrom<String> for GridAnchor {
    type Error = String;

    fn try_from(word: String) -> Result<Self, Self::Error> {
        match word.as_str() {
            "target" => Ok(Self::Target),
            "impact" => Ok(Self::Impact),
            "shot-origin" => Ok(Self::ShotOrigin),
            "source" => Ok(Self::Source),
            _ => Err("anchor must be target, impact, shot-origin or source".to_owned()),
        }
    }
}

/// One numbered square of a damage grid.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GridSquare {
    /// Squares ahead of the anchor in the chosen direction, negative behind it.
    pub forward: i8,
    /// Squares to the right of the anchor when facing that direction, negative to the left.
    pub side: i8,
    /// The damage dealt there.
    pub amount: u8,
}

/// A flag is written `true` or left out, so each shape has one spelling.
fn only_true<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    if bool::deserialize(deserializer)? {
        Ok(true)
    } else {
        Err(serde::de::Error::custom("a flag must be true or left out"))
    }
}

/// Accepts an optional field that is left out, but not one that is null.
fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

fn validate_grid(
    anchor: GridAnchor,
    squares: &[GridSquare],
    one_sided: bool,
) -> Result<(), String> {
    if one_sided && anchor != GridAnchor::ShotOrigin {
        return Err("can be one-sided only from the shot's origin".to_owned());
    }
    // The realm is five by four, so nothing further than four squares away exists.
    if squares.is_empty() || squares.len() > 81 {
        return Err("must list 1-81 squares".to_owned());
    }
    for (index, square) in squares.iter().enumerate() {
        if square.amount == 0 {
            return Err("must have amounts of 1-255".to_owned());
        }
        if !(-4..=4).contains(&square.forward) || !(-4..=4).contains(&square.side) {
            return Err("must be at most 4 away".to_owned());
        }
        if squares[..index]
            .iter()
            .any(|other| (other.forward, other.side) == (square.forward, square.side))
        {
            return Err("must not repeat a square".to_owned());
        }
        // A printed grid may be turned and mirrored. Only a chosen direction settles a turn, and
        // only the one-sided mark rules out a mirroring, so what is left open must not change it.
        let same = |forward, side| {
            squares.contains(&GridSquare {
                forward,
                side,
                amount: square.amount,
            })
        };
        if !one_sided && !same(square.forward, -square.side) {
            return Err("must be the same on its left and right".to_owned());
        }
        if anchor != GridAnchor::ShotOrigin && !same(square.side, square.forward) {
            return Err(
                "must look the same from every side unless it starts at the shot".to_owned(),
            );
        }
    }
    Ok(())
}

/// An element named by a damaging operation.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", rename_all = "kebab-case")]
pub enum DamageElement {
    /// Air.
    Air,
    /// Earth.
    Earth,
    /// Fire.
    Fire,
    /// Water.
    Water,
}

impl DamageElement {
    pub(crate) const fn element(self) -> crate::facts::Element {
        match self {
            Self::Air => crate::facts::Element::Air,
            Self::Earth => crate::facts::Element::Earth,
            Self::Fire => crate::facts::Element::Fire,
            Self::Water => crate::facts::Element::Water,
        }
    }
}

impl TryFrom<String> for DamageElement {
    type Error = String;

    fn try_from(word: String) -> Result<Self, Self::Error> {
        match word.as_str() {
            "air" => Ok(Self::Air),
            "earth" => Ok(Self::Earth),
            "fire" => Ok(Self::Fire),
            "water" => Ok(Self::Water),
            _ => Err("element must be air, earth, fire or water".to_owned()),
        }
    }
}

/// The end of a deck cards are drawn from.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", rename_all = "kebab-case")]
pub enum DeckEnd {
    /// The next cards in order.
    #[default]
    Top,
    /// The last cards of the deck.
    Bottom,
}

impl DeckEnd {
    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde skip predicate signature"
    )]
    fn is_top(&self) -> bool {
        *self == Self::Top
    }
}

impl TryFrom<String> for DeckEnd {
    type Error = String;

    fn try_from(word: String) -> Result<Self, Self::Error> {
        match word.as_str() {
            "top" => Ok(Self::Top),
            "bottom" => Ok(Self::Bottom),
            _ => Err("from must be \"top\" or \"bottom\"".to_owned()),
        }
    }
}

/// An affinity a player needs for an effect.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionRequirement {
    /// The element counted.
    pub affinity: crate::facts::Element,
    /// The least of it that is enough.
    pub at_least: u8,
}

/// One executable operation in an ordered ability program.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "op", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Effect {
    /// Conjures a simultaneous group of artifact tokens at a bound location.
    ConjureToken {
        /// Referenced token artifact definition.
        token: String,
        /// Number of artifacts entering together.
        count: u8,
        /// Location binding used for entry.
        destination: TokenDestination,
        /// Create the artifact loose or already carried, without taking a pickup action.
        #[serde(default, skip_serializing_if = "ArtifactTokenPlacement::is_loose")]
        placement: ArtifactTokenPlacement,
    },
    /// Creates a simultaneous group of tokens at a bound location.
    SummonToken {
        /// Referenced token minion definition.
        token: String,
        /// Number of tokens entering together.
        count: u8,
        /// Location binding used for the entry.
        destination: TokenDestination,
        /// The player who owns and controls the tokens.
        #[serde(default, skip_serializing_if = "PlayerRef::is_controller")]
        controller: PlayerRef,
    },
    /// Deals damage to a recipient cohort.
    Damage {
        /// The cohort receiving damage.
        recipients: UnitSet,
        /// The damage amount.
        amount: Quantity,
        /// Disables the minions among them in the same event, even those whose damage was
        /// prevented. One that dies of the damage is already disabled then.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        disables: Option<EffectDuration>,
    },
    /// Untaps a recipient cohort.
    Untap {
        /// The cohort receiving untap.
        recipients: UnitSet,
    },
    /// Taps a minion recipient cohort.
    Tap {
        /// The cohort receiving tap.
        recipients: UnitSet,
    },
    /// Makes each minion skip the next untap that would happen to it. One minion never owes
    /// more than one: whether repeated skips add up is unsettled.
    SkipNextUntap {
        /// The minions that skip an untap.
        recipients: UnitSet,
    },
    /// Heals a player's Avatar, up to its printed life and never from zero.
    Heal {
        /// The player whose Avatar is healed.
        who: PlayerRef,
        /// The life restored.
        amount: u16,
    },
    /// Heals each recipient, all at once and untargeted: a minion of up to that much damage, an
    /// Avatar up to its printed life and never from zero. It never touches Ward. An undamaged
    /// unit is a recipient that nothing happens to.
    HealUnits {
        /// The units healed.
        recipients: UnitSet,
        /// How much each is healed.
        amount: HealAmount,
    },
    /// Moves cards from the top of a player's deck to that player's cemetery.
    /// A deck with fewer cards is emptied; this is not a draw and cannot lose the game.
    Mill {
        /// The player whose deck is milled.
        who: PlayerRef,
        /// The deck milled.
        zone: DeckZone,
        /// The number of cards.
        count: u8,
    },
    /// Makes players lose life. This is not damage: nothing prevents or redirects it.
    LoseLife {
        /// The players losing life.
        who: PlayerSet,
        /// The life lost. A count of sites is read from each losing player's side, so
        /// `allied` sites are the sites that player controls.
        amount: Quantity,
    },
    /// Banishes a minion recipient cohort: each leaves the game without dying.
    Banish {
        /// The minions banished, in instance order.
        recipients: UnitSet,
    },
    /// Destroys a minion recipient cohort as one event. A Ward breaks instead, whoever
    /// controls the source; the rest die together and trigger their Deathrites.
    Destroy {
        /// The minions destroyed, in instance order.
        recipients: UnitSet,
    },
    /// Destroys minions and artifacts as one event, an artifact apart from its bearer. A Ward
    /// breaks instead for its own minion only.
    DestroyCards {
        /// The cards destroyed.
        recipients: CardSet,
    },
    /// Returns each recipient minion to its owner's hand; a token is banished instead. It drops
    /// what it carries. Nothing here is targeted, so a Ward stays and does not stop it.
    ReturnToHand {
        /// The minions returned.
        recipients: UnitSet,
    },
    /// Sacrifices a site its controller controls, which leaves Rubble. A Ward does not stop a
    /// sacrifice.
    SacrificeSite {
        /// The site sacrificed.
        site: SacrificedSite,
    },
    /// Plays the controller's top atlas card onto the chosen Rubble without tapping the Avatar,
    /// then resolves that site's own Genesis. Nothing happens without a card or the Rubble.
    PlayTopSite {
        /// The Rubble replaced.
        site: ChosenSite,
    },
    /// Draws cards from a specific deck.
    Draw {
        /// The deck to draw from.
        zone: DeckZone,
        /// The number of cards to draw.
        count: u8,
        /// The end of the deck the cards come from.
        #[serde(default, skip_serializing_if = "DeckEnd::is_top")]
        from: DeckEnd,
    },
    /// The source's controller picks a direction, and which of the shooter's locations a
    /// projectile leaves from. Every later projectile of the program uses it, until another
    /// direction is chosen.
    ChooseDirection {
        /// Only a direction this program has not used yet.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        another: bool,
        /// Only to the left or the right.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        sideways: bool,
        /// Offers only north and south.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        lengthways: bool,
    },
    /// Shoots a projectile from the source unit, or from the caster of a Magic. It does not
    /// target. Allies at the shooter's location and Stealthed minions are passed; the first
    /// other unit is hit, or one unit at each location when piercing.
    #[serde(rename_all = "camelCase")]
    Projectile {
        /// The damage dealt to each unit hit. Omitted when the projectile deals none itself
        /// and a later `damage-grid` spreads from where it hit.
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        amount: Option<ProjectileAmount>,
        /// Continues past the unit hit, to the end of the region.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        piercing: bool,
        /// The controller may leave a unit that was hit undamaged. Requires `piercing`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        optional_damage: bool,
        /// How many steps it flies at most, or to the end of the region when absent.
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        range: Option<u8>,
        /// The element this damage counts as when its source has none. Magic brings its own.
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        element: Option<DamageElement>,
    },
    /// A unit strikes every recipient at once: a separate strike at its full current power for
    /// each, with its strike bonuses. They do not strike back. Without a recipient, or when the
    /// striker is gone or disabled, nothing is struck and nothing is used up.
    Strike {
        /// The unit that strikes.
        striker: Striker,
        /// The units it strikes, which may include itself.
        recipients: UnitSet,
        /// Rolls a die with this many sides and uses the result in place of its power.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        die: Option<u8>,
    },
    /// Pulls every unit one square up, down, left or right, closer to one place, all at once and
    /// before anything they cause. It is forced: Immobile and disabled units move too, nobody
    /// changes layer, and nobody attacks or defends because of it. A unit already there, or kept
    /// out of the closer square, stays. The ability's controller picks the square a large unit is
    /// pulled by, and breaks ties.
    Pull {
        /// The units pulled.
        recipients: UnitSet,
        /// Where they are pulled.
        toward: PullToward,
        /// What they are pulled through. The straight way and the connected way must agree.
        through: PullRoute,
    },
    /// The declared unit takes one step of its own, to a location the ability's controller picks
    /// while it resolves. The unit's own abilities and limits apply, so an Immobile or disabled
    /// one stays. When a step is possible it has to be taken.
    Step {
        /// The unit, always the target.
        recipients: UnitSet,
        /// Where the step has to stay.
        within: StepWithin,
        /// Which layer it may lead to.
        layer: StepLayer,
    },
    /// Damages every unit on the numbered squares around an anchor, all at once. A unit on
    /// several of them takes the sum. Only the anchor's region is reached; squares outside the
    /// realm are ignored and gaps between squares do not matter.
    #[serde(rename_all = "camelCase")]
    DamageGrid {
        /// The square the offsets are measured from.
        anchor: GridAnchor,
        /// The numbered squares. A square that is not listed deals nothing.
        squares: Box<[GridSquare]>,
        /// Disables the minions on those squares in the same event, as for `damage`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        disables: Option<EffectDuration>,
        /// Reaches units atop, under and in the water of each square's site instead of the
        /// anchor's region. Squares in the void are passed, and a grid from the void does nothing.
        #[serde(
            default,
            deserialize_with = "only_true",
            skip_serializing_if = "std::ops::Not::not"
        )]
        at_sites: bool,
        /// Spares the unit that cast the Magic.
        #[serde(
            default,
            deserialize_with = "only_true",
            skip_serializing_if = "std::ops::Not::not"
        )]
        exclude_caster: bool,
        /// The squares are printed on one side only. They turn with the chosen direction and are
        /// never mirrored.
        #[serde(
            default,
            deserialize_with = "only_true",
            skip_serializing_if = "std::ops::Not::not"
        )]
        one_sided: bool,
    },
    /// Banishes each of these sites and plays the top of its controller's atlas in its place, one
    /// after another: each Genesis is done before the next site goes. Rubble stays.
    ReplaceSites {
        /// The sites and their order.
        sites: ReplacedSites,
    },
    /// Performs an ordinary location choice, independent of declared targets.
    ChooseLocation {
        /// Geometry relative to the source; anywhere spans all existing regions.
        relation: SpatialRelation,
    },
    /// Chooses a site as the ability resolves, Rubble included, without targeting it.
    ChooseSite {
        /// Which sites may be chosen.
        area: ChoiceSiteArea,
    },
    /// Throws the chosen unit to the chosen site's surface. It is forced, passes over whatever is
    /// between, and enters there as by any other move.
    Throw {
        /// The unit thrown, the chosen one or the target.
        recipients: UnitSet,
        /// Where it lands.
        site: ChosenSite,
    },
    /// The source, which is underground, comes up at a place the entering unit just entered.
    Emerge {},
    /// Sacrifices the carried artifact this program belongs to. Without it the program ends. Only
    /// an artifact's own fixed ability uses it.
    SacrificeSource {},
    /// Damages every minion on the surface at once: one amount inside the source Aura's squares,
    /// another everywhere else. Only an Aura's own fixed ability uses it.
    ScorchSurface {
        /// Inside the Aura's squares.
        here: u8,
        /// Everywhere else.
        elsewhere: u8,
    },
    /// Moves the source Aura one column west, or dispels it where that is not possible. Only an
    /// Aura's own fixed ability uses it.
    MoveSourceWest {},
    /// Lets the controller cast one named minion from their collection onto the source site, at
    /// its usual cost. Nothing happens without the card or the affinity.
    CastFromCollection {
        /// The card's identity in the manifest.
        card: String,
        /// The affinity the controller needs as this resolves.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        requires: Option<CollectionRequirement>,
    },
    /// Lets the controller cast one minion of a subtype whose card carries the collection mark from
    /// their collection onto the source site. It arrives disabled until their next turn.
    CastMarkedFromCollection {
        /// The subtype the minion needs.
        subtype: String,
    },
    /// Opens a row or column: a run of neighbouring sites that ends at the void moves one square
    /// that way. Rubble fills the gap and damages every minion near it.
    PullApart {
        /// What the Rubble deals to each of them.
        #[serde(rename = "rubbleDamage")]
        rubble_damage: u8,
    },
    /// Until the controller's next turn their units near the source are affected only by units.
    ShieldNearby {},

    /// The controller may use one Trap that lies face up beside the source again, whoever has it,
    /// for this much less mana.
    UseTrapAgain {
        /// How much less it costs.
        discount: u8,
    },
    /// The Genesis of each nearby site of this subtype that the controller has happens again. The
    /// source is not one of them.
    ReactivateGenesis {
        /// The sites' subtype.
        subtype: String,
    },
    /// Puts one named rolling artifact from the controller's collection on the source site and
    /// rolls it as far as it goes in the chosen direction. It damages every unit it passes.
    RollFromCollection {
        /// The card's identity in the manifest.
        card: String,
    },
    /// This turn, each time the chosen unit has finished a move, this spell damages every unit at
    /// the locations it left on the way, each once, before any attack.
    FireTrail {
        /// The unit that burns, written `"chosen"`.
        recipients: UnitSet,
        /// The damage.
        amount: u8,
    },
    /// Lets the controller pick a two-by-two area and put the sites there in any order. Squares
    /// without a site stay empty. One-square cards at a site go along and enter nothing.
    RearrangeArea {},
    /// Burrows every minion and artifact atop the sites of the area picked by `rearrange-area`.
    BurrowArea {},
    /// Destroys the Aura this program belongs to, and with `here` also the site it is on and every
    /// minion, artifact and Aura there, at every level. Only an Aura's own fixed ability uses it.
    DestroySource {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        here: bool,
    },
    /// The chosen unit strikes the site it is at, and the controller of that site loses that much
    /// life. Rubble and the void have no one to lose any.
    StrikeOwnSite {
        /// The unit that strikes, written `"chosen"`.
        striker: UnitSet,
    },
    /// Forces the chosen unit one square on, in a direction the controller picks as it resolves. It
    /// stays in its layer and never goes into the void.
    Push {
        /// The unit pushed, written `"chosen"`.
        recipients: UnitSet,
    },
    /// Forces the chosen unit in the chosen direction, square by square, as far as it can go in its
    /// layer.
    Slide {
        /// The unit that slides, written `"chosen"`.
        recipients: UnitSet,
    },
    /// The source's site and the chosen one change places. Cards that take up one square at
    /// either go along, above and below, and enter nothing.
    SwapSites {
        /// The other site.
        site: ChosenSite,
    },
    /// Carries every unit on the surface from the source's site forward, and those on the way,
    /// until the sites end.
    CarryForward {
        /// Disables each minion met, for this long.
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        disables: Option<EffectDuration>,
    },
    /// Rolls over the realm from one edge in the chosen direction and damages every unit atop a
    /// site, all at once. A unit that reaches over two columns is damaged in each.
    DamageWave {
        /// The damage in each column, the first one reached first. Later columns take none.
        amounts: Box<[u8]>,
    },
    /// Moves every site one row in the chosen direction, the last row around to the other side.
    /// One-square cards go along.
    ShiftRows {},
    /// The controller picks any number of their sites. From each, snow carries every surface unit
    /// forward until the sites end, and then harms everyone where it stopped.
    Snowfall {
        /// The damage to each unit there.
        amount: u8,
        /// Disables each minion there, for this long.
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        disables: Option<EffectDuration>,
    },
    /// A piercing projectile from the caster that gathers every other unit it meets, takes them
    /// to where it stops and deals each of them one damage for every unit gathered.
    Snowball {},
    /// Floods the chosen site: it is a water site in addition to what it was.
    FloodSite {
        /// The site flooded.
        site: ChosenSite,
        /// When the flood ends.
        duration: FloodDuration,
    },
    /// Floods every matching site at once, Rubble included. Which sites match is read once, before
    /// any of them is water, so the flood does not spread. Nothing is chosen or targeted.
    FloodSites {
        /// The sites flooded.
        sites: SiteSet,
        /// When the floods end.
        duration: FloodDuration,
    },
    /// Turns the source, a site, into its minion form. It stays the same card and the same realm
    /// object: it neither leaves nor enters, and keeps its controller.
    TransformSelf {
        /// The definition of the form, which is never in a deck.
        form: String,
    },
    /// Puts Rubble that nobody controls under the source, where its site was.
    PlaceRubble {
        /// Where the Rubble goes.
        at: SourceWord,
        /// Whether that Rubble is flooded for as long as it is there.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flooded: bool,
    },
    /// Moves minions and artifacts from the surface of water sites to underwater, all at once.
    /// Avatars, cards that are not on the surface, and minions partly on land stay. A minion
    /// takes what it carries along; an artifact that sinks without its bearer is dropped. A
    /// minion that cannot live there then dies, which is not damage.
    Submerge {
        /// The cards moved.
        recipients: CardSet,
    },
    /// Returns the source to its owner's hand. Nothing happens when it already left the realm.
    ReturnSourceToHand {},
    /// Moves the source from underwater to the surface of the sites it is under. Nothing happens
    /// when it is anywhere else. It does not enter those sites again.
    Surface {
        /// Always the source itself.
        recipients: SourceWord,
    },
    /// Performs an ordinary unit choice.
    ChooseUnit(UnitChoiceSpec),
    /// Grants a temporary modifier to a recipient cohort.
    Grant {
        /// The cohort receiving the modifier.
        recipients: UnitSet,
        /// The modifier to grant.
        modifier: TemporaryModifierKind,
        /// The modifier amount.
        amount: u16,
        /// The modifier duration.
        duration: EffectDuration,
    },
    /// Draws cards from either deck. For several, the player first says how many come from
    /// each deck, and then draws them.
    DrawCard {
        /// How many cards.
        #[serde(default = "one_card", skip_serializing_if = "is_one_card")]
        count: u8,
    },
    /// Runs the next `then` operations only when the condition holds as this executes.
    If {
        /// The condition checked when this operation executes.
        condition: Condition,
        /// How many following operations the condition guards.
        then: u8,
    },
    /// The controller says, as this executes, whether the next `then` operations happen. It is not
    /// asked when none of them could do anything.
    May {
        /// How many following operations a "no" skips.
        then: u8,
    },
    /// Moves the declared target minion to the source's location and region by teleport. One that
    /// is already there, or that may not enter, does not move and the program goes on.
    Teleport {
        /// The unit that moves.
        recipients: TargetWord,
        /// Where it goes.
        destination: SourceWord,
    },
    /// The source teleports to another place its controller picks as this resolves, in its own
    /// layer. With nowhere to go it stays.
    TeleportSource {
        /// Which places may be picked.
        to: SourceSitesRelation,
    },
    /// The opponent's spells cost this much more on their next turn.
    RaiseCostsNextTurn {
        /// How much more, 1-20.
        amount: u8,
    },
    /// Damage to the site the source is at, above or below it too. Its Ward takes it, or its
    /// controller loses that much life.
    DamageSourceSite {
        /// How much, 1-100.
        amount: u8,
    },
    /// The source site also provides these thresholds until the turn ends, while it is there.
    ProvideAffinity {
        /// Each element once per threshold.
        elements: Box<[crate::facts::Element]>,
    },
    /// Breaks the Ward of everything near the source, units and sites, whoever controls them.
    BreakWardsNearby {},
    /// The controller picks one card somewhere outside the realm for later operations. The only
    /// card there is picked without asking, unless none may be.
    ChooseCard {
        /// Where the card is.
        from: CardZone,
        /// Which cards can be picked.
        cards: CardFilter,
        /// Whether the controller may pick none.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        optional: bool,
        /// The opponent picks instead, and the zones are seen from there.
        #[serde(
            default,
            rename = "byOpponent",
            deserialize_with = "only_true",
            skip_serializing_if = "std::ops::Not::not"
        )]
        by_opponent: bool,
    },
    /// The card picked last enters the realm under the controller, without being cast.
    BringInCard {
        /// Where it enters.
        at: ChosenCardPlace,
    },
    /// The card picked last goes to another place outside the realm.
    MoveCard {
        /// Where it goes.
        to: CardDestination,
    },
    /// Lets the controller cast one card from a collection or cemetery at its usual cost, as soon
    /// as everything before it has settled.
    CastCard {
        /// Where the card is.
        from: CardZone,
        /// Which cards may be cast.
        cards: CardFilter,
        /// Only the source may cast it.
        #[serde(
            default,
            rename = "bySource",
            skip_serializing_if = "std::ops::Not::not"
        )]
        by_source: bool,
        /// A minion only onto the source's own square.
        #[serde(
            default,
            rename = "atSource",
            skip_serializing_if = "std::ops::Not::not"
        )]
        at_source: bool,
        /// The Magic is banished instead of staying in a cemetery.
        #[serde(
            default,
            rename = "thenBanished",
            skip_serializing_if = "std::ops::Not::not"
        )]
        then_banished: bool,
    },
    /// One of the operations that only a card or two ask for.
    Special {
        /// Which one.
        what: Special,
    },
    /// Captures the current identities matching a query for later operations.
    BindUnitSet {
        /// Small program-local identifier referenced by `UnitSet::Bound`.
        id: u8,
        /// The cohort to capture when this operation executes.
        query: UnitCohort,
    },
    /// Grants stealth to a minion recipient cohort.
    GiveStealth {
        /// The cohort receiving stealth.
        recipients: UnitSet,
    },
    /// Puts a Ward on a minion recipient cohort. An Evil or already warded minion stays as it is.
    GiveWard {
        /// The cohort receiving a Ward.
        recipients: UnitSet,
    },
    /// Puts a Ward on every site the source is at.
    WardSourceSite {},
    /// Until the turn ends, units move between these sites as if they were adjacent.
    LinkSites {
        /// The sites.
        sites: LinkedSites,
        /// Whose units.
        #[serde(default)]
        controller: ControllerRelation,
    },
    /// Raises every damage dealt this turn to a unit nearby the site this comes from, before
    /// anything prevents it. The place stays even if the site leaves.
    RaiseDamageNearby {
        /// How much each damage is raised by.
        amount: u8,
    },
    /// The controller draws a site or plays one from their hand without tapping their Avatar,
    /// whichever can be done. Nothing happens when neither can.
    DrawOrPlaySite {},
    /// The source draws its controller's top spell for itself. It waits outside the hand, only
    /// the source may cast it, and it is buried when the source leaves the realm.
    DrawHeldSpell {},
    /// Silences or disables sites.
    SuppressSites {
        /// The sites reached, fixed when this resolves.
        sites: SuppressedSites,
        /// What they lose.
        how: SiteSuppression,
        /// How long it lasts.
        duration: EffectDuration,
    },
    /// Disables a minion recipient cohort.
    Disable {
        /// The cohort receiving disable.
        recipients: UnitSet,
        /// The supported duration for this operation.
        duration: EffectDuration,
        /// The source also carries the minion, which only a teleport frees.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        swallows: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_has_one_spelling() {
        use serde_json::json;
        let read = |effect: serde_json::Value| {
            serde_json::from_value::<AbilityProgram>(json!({"effects":[effect]}))
                .map_err(|error| error.to_string())
        };
        let token = |field: &str, value: serde_json::Value| {
            let mut effect = json!({"op":"summon-token","token":"cub","count":1,
                "destination":"target"});
            if field == "placement" {
                effect["op"] = json!("conjure-token");
            }
            effect[field] = value;
            effect
        };
        for good in [
            json!({"op":"draw-card"}),
            token("controller", json!("controller")),
            token("placement", json!("loose")),
            json!({"op":"damage","amount":1,"recipients":{"query":{"kind":null,"relation":null,
                "area":{"realm":{"region":null}},"excludeSource":false,"subtype":null}}}),
        ] {
            assert!(read(good.clone()).is_ok(), "{good}");
        }
        for (bad, message) in [
            (json!({"op":"draw-card","cards":7}), "unknown field"),
            (json!({"op":"draw-card","junk":null}), "unknown field"),
            (token("controller", json!({"controller":null})), "spelling"),
            (token("controller", json!({"opponent":null})), "spelling"),
            (token("placement", json!({"loose":null})), "spelling"),
            (
                json!({"op":"draw","zone":{"atlas":null},"count":1}),
                "spelling",
            ),
        ] {
            let error = read(bad.clone()).expect_err("odd spelling");
            assert!(error.contains(message), "{bad}: {error}");
        }
    }

    #[test]
    fn serde_rejects_unknown_effect_fields() {
        let error = serde_json::from_str::<AbilityProgram>(
            r#"{"effects":[{"op":"draw","zone":"atlas","count":1,"extra":true}]}"#,
        )
        .expect_err("unknown effect field must be rejected");
        assert!(error.to_string().contains("unknown field"));
    }

    #[test]
    fn cohort_subtype_requires_minion_kind_and_round_trips() {
        let json = r#"{"effects":[{"op":"damage","amount":2,"recipients":{"query":{"area":{"realm":{"region":null}},"kind":"minion","controller":"any","excludeSource":false,"subtype":"Undead"}}}]}"#;
        let program = serde_json::from_str::<AbilityProgram>(json).expect("subtype cohort");
        program.validate().expect("valid program");
        assert!(
            serde_json::to_string(&program)
                .expect("serialize")
                .contains(r#""subtype":"Undead""#)
        );
        let any_kind = json.replace(r#""kind":"minion","#, "");
        let program = serde_json::from_str::<AbilityProgram>(&any_kind).expect("parse");
        assert!(program.validate().is_err());
        assert!(SubtypeName::new("").is_err());
        assert!(SubtypeName::new(&"x".repeat(33)).is_err());
    }

    #[test]
    fn damage_amount_is_a_constant_or_a_count_of_matching_units() {
        let fixed = r#"{"effects":[{"op":"damage","amount":2,"recipients":{"query":{"area":{"realm":{"region":null}},"kind":"minion","controller":"enemy","excludeSource":false}}}]}"#;
        let program = serde_json::from_str::<AbilityProgram>(fixed).expect("fixed amount");
        program.validate().expect("valid");
        assert!(
            serde_json::to_string(&program)
                .expect("serialize")
                .contains(r#""amount":2"#)
        );

        let counted = fixed.replace(
            r#""amount":2"#,
            r#""amount":{"count":{"area":{"realm":{"region":null}},"kind":"minion","controller":"allied","excludeSource":false}}"#,
        );
        let program = serde_json::from_str::<AbilityProgram>(&counted).expect("counted amount");
        program.validate().expect("valid");
        assert!(matches!(
            program.effects[0],
            Effect::Damage {
                amount: Quantity::Count { .. },
                ..
            }
        ));
        let sites = fixed.replace(
            r#""amount":2"#,
            r#""amount":{"sites":{"area":"realm","controller":"allied"}}"#,
        );
        let program = serde_json::from_str::<AbilityProgram>(&sites).expect("site count");
        program.validate().expect("valid");
        assert!(matches!(
            program.effects[0],
            Effect::Damage {
                amount: Quantity::Sites { .. },
                ..
            }
        ));
        let extra = counted.replacen(r#"{"count":"#, r#"{"multiply":2,"count":"#, 1);
        assert_ne!(extra, counted);
        assert!(
            serde_json::from_str::<AbilityProgram>(&extra).is_err(),
            "an unknown operand must be rejected at load"
        );
        let zero = fixed.replace(r#""amount":2"#, r#""amount":0"#);
        let program = serde_json::from_str::<AbilityProgram>(&zero).expect("parse");
        assert!(program.validate().is_err());
    }

    #[test]
    fn condition_guards_following_operations_and_rejects_guarded_choices() {
        let query = r#"{"area":{"realm":{"region":null}},"kind":"minion","controller":"enemy","excludeSource":false}"#;
        let json = format!(
            r#"{{"effects":[{{"op":"if","condition":{{"exists":{{"query":{query},"atLeast":2}}}},"then":1}},{{"op":"draw-card"}},{{"op":"draw-card"}}]}}"#
        );
        let program = serde_json::from_str::<AbilityProgram>(&json).expect("conditional program");
        program.validate().expect("valid");
        for invalid in [
            json.replace(r#""then":1"#, r#""then":0"#),
            json.replace(r#""then":1"#, r#""then":3"#),
            json.replace(r#""atLeast":2"#, r#""atLeast":0"#),
            json.replacen(
                r#"{"op":"draw-card"}"#,
                r#"{"op":"choose-unit","relation":"adjacent"}"#,
                1,
            ),
        ] {
            let program = serde_json::from_str::<AbilityProgram>(&invalid).expect("parse");
            assert!(program.validate().is_err(), "{invalid}");
        }
    }

    #[test]
    fn tap_is_a_composable_operation() {
        let program = serde_json::from_str::<AbilityProgram>(
            r#"{"selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},"effects":[{"op":"tap","recipients":"target"},{"op":"draw-card"}]}"#,
        )
        .expect("tap composes with other operations");
        program.validate().expect("valid program");
        assert!(matches!(
            program.effects[0],
            Effect::Tap {
                recipients: UnitSet::Target
            }
        ));
        let avatar = serde_json::from_str::<AbilityProgram>(
            r#"{"selection":{"kind":"unit","unitKind":"avatar","relation":"anywhere"},"effects":[{"op":"tap","recipients":"target"}]}"#,
        )
        .expect("parse");
        avatar.validate().expect("a declared Avatar may be tapped");
    }

    #[test]
    fn either_subtype_requires_a_first_subtype_and_round_trips() {
        let json = r#"{"effects":[{"op":"banish","recipients":{"query":{"area":{"realm":{"region":null}},"kind":"minion","controller":"any","excludeSource":false,"subtype":"Demon","orSubtype":"Undead"}}}]}"#;
        let program = serde_json::from_str::<AbilityProgram>(json).expect("union cohort");
        program.validate().expect("valid union");
        assert!(
            serde_json::to_string(&program)
                .expect("serialize")
                .contains(r#""orSubtype":"Undead""#)
        );
        let alone = json.replace(r#""subtype":"Demon","#, "");
        let program = serde_json::from_str::<AbilityProgram>(&alone).expect("parse");
        assert!(program.validate().is_err());
    }

    #[test]
    fn summon_token_names_a_controller_and_can_fill_the_sources_adjacent_locations() {
        let plain =
            r#"{"effects":[{"op":"summon-token","token":"t","count":1,"destination":"source"}]}"#;
        let program = serde_json::from_str::<AbilityProgram>(plain).expect("parse");
        program.validate().expect("valid");
        // The default controller is not written, so existing programs keep their bytes.
        let written = serde_json::to_string(&program).expect("write");
        assert!(written.ends_with(&plain[1..]), "{written}");
        assert!(!written.contains("controller"), "{written}");
        assert!(!program.summons_around_source());
        let around = r#"{"effects":[{"op":"summon-token","token":"t","count":1,"destination":"each-adjacent-to-source","controller":"opponent"},{"op":"draw-card"}]}"#;
        let program = serde_json::from_str::<AbilityProgram>(around).expect("parse");
        program.validate().expect("valid");
        let written = serde_json::to_string(&program).expect("write");
        assert!(written.ends_with(&around[1..]), "{written}");
        assert!(program.summons_around_source());
        assert!(program.uses_source_geometry());
        for invalid in [
            r#"{"effects":[{"op":"summon-token","token":"t","count":2,"destination":"each-adjacent-to-source"}]}"#,
            r#"{"effects":[{"op":"draw-card"},{"op":"summon-token","token":"t","count":1,"destination":"each-adjacent-to-source"}]}"#,
            r#"{"effects":[{"op":"conjure-token","token":"t","count":1,"destination":"each-adjacent-to-source"}]}"#,
        ] {
            let program = serde_json::from_str::<AbilityProgram>(invalid).expect(invalid);
            assert!(program.validate().is_err(), "{invalid}");
        }
        for unparsed in [
            r#"{"effects":[{"op":"summon-token","token":"t","count":1,"destination":"source","controller":"each"}]}"#,
            r#"{"effects":[{"op":"conjure-token","token":"t","count":1,"destination":"source","controller":"opponent"}]}"#,
        ] {
            assert!(
                serde_json::from_str::<AbilityProgram>(unparsed).is_err(),
                "{unparsed}"
            );
        }
    }

    #[test]
    fn static_programs_admit_only_selectors_a_continuous_effect_can_read() {
        for valid in [
            r#"{"effects":[{"op":"mod-power","amount":1,"recipients":{"area":"source","relation":"nearby","controller":"allied","excludeSource":true}}]}"#,
            r#"{"effects":[{"op":"mod-power","amount":2,"recipients":{"area":{"realm":{"region":null}},"kind":"minion","subtype":"Beast","orSubtype":"Undead"}}]}"#,
        ] {
            serde_json::from_str::<StaticProgram>(valid)
                .expect(valid)
                .validate()
                .expect(valid);
        }
        for invalid in [
            r#"{"effects":[]}"#,
            r#"{"effects":[{"op":"mod-power","amount":0,"recipients":{"area":{"realm":{}}}}]}"#,
            r#"{"effects":[{"op":"mod-power","amount":101,"recipients":{"area":{"realm":{}}}}]}"#,
            r#"{"effects":[{"op":"mod-power","amount":1,"recipients":{"area":"source"}}]}"#,
            r#"{"effects":[{"op":"mod-power","amount":1,"recipients":{"area":"source","relation":"anywhere"}}]}"#,
            r#"{"effects":[{"op":"mod-power","amount":1,"recipients":{"area":"location"}}]}"#,
            r#"{"effects":[{"op":"mod-power","amount":1,"recipients":{"area":{"realm":{}},"relation":"nearby"}}]}"#,
            r#"{"effects":[{"op":"mod-power","amount":1,"recipients":{"area":{"realm":{}},"subtype":"Beast"}}]}"#,
            r#"{"effects":[{"op":"mod-power","amount":1,"recipients":{"area":{"realm":{}},"kind":"minion","orSubtype":"Beast"}}]}"#,
        ] {
            let program = serde_json::from_str::<StaticProgram>(invalid).expect(invalid);
            assert!(program.validate().is_err(), "{invalid}");
        }
        for unparsed in [
            r#"{"effects":[{"op":"draw-card"}]}"#,
            r#"{"effects":[{"op":"mod-power","amount":1,"recipients":"target"}]}"#,
            r#"{"effects":[{"op":"mod-power","amount":1,"recipients":{"area":{"realm":{}}},"duration":"this-turn"}]}"#,
            r#"{"effects":[],"selection":null}"#,
        ] {
            assert!(
                serde_json::from_str::<StaticProgram>(unparsed).is_err(),
                "{unparsed}"
            );
        }
    }

    #[test]
    fn life_loss_takes_a_fixed_or_site_counted_amount_for_a_player_set() {
        let near = r#"{"effects":[{"op":"lose-life","who":"each","amount":{"sites":{"area":"near-source","controller":"allied"}}}]}"#;
        let program = serde_json::from_str::<AbilityProgram>(near).expect("parse");
        program.validate().expect("valid");
        assert!(program.counts_sites_near_source());
        let fixed = r#"{"effects":[{"op":"lose-life","who":"opponent","amount":2}]}"#;
        let program = serde_json::from_str::<AbilityProgram>(fixed).expect("parse");
        program.validate().expect("valid");
        assert!(!program.counts_sites_near_source());
        for invalid in [
            r#"{"effects":[{"op":"lose-life","who":"each","amount":0}]}"#,
            r#"{"effects":[{"op":"lose-life","who":"each","amount":{"count":{"area":{"realm":{"region":null}},"kind":"minion"}}}]}"#,
            r#"{"effects":[{"op":"summon-token","token":"t","count":1,"destination":{"each-site":{"area":"near-source","controller":"allied"}}}]}"#,
        ] {
            let program = serde_json::from_str::<AbilityProgram>(invalid).expect(invalid);
            assert!(program.validate().is_err(), "{invalid}");
        }
        // A near-source count is admitted only as the first operation, whatever precedes it.
        let near = r#"{"sites":{"area":"near-source","controller":"allied"}}"#;
        let here = r#"{"query":{"area":"source","kind":"minion"}}"#;
        let earlier = [
            format!(r#"{{"op":"banish","recipients":{here}}}"#),
            format!(r#"{{"op":"damage","amount":1,"recipients":{here}}}"#),
            format!(r#"{{"op":"disable","duration":"until-your-next-turn","recipients":{here}}}"#),
            r#"{"op":"summon-token","token":"t","count":1,"destination":"source"}"#.to_owned(),
            r#"{"op":"conjure-token","token":"t","count":1,"destination":"source"}"#.to_owned(),
            r#"{"op":"choose-unit","relation":"adjacent"}"#.to_owned(),
            r#"{"op":"draw-card"}"#.to_owned(),
            r#"{"op":"heal","who":"controller","amount":1}"#.to_owned(),
        ];
        let counters = [
            format!(r#"{{"op":"lose-life","who":"each","amount":{near}}}"#),
            format!(r#"{{"op":"damage","amount":{near},"recipients":{here}}}"#),
        ];
        for first in &earlier {
            for counter in &counters {
                let after = format!(r#"{{"effects":[{first},{counter}]}}"#);
                let program = serde_json::from_str::<AbilityProgram>(&after).expect(&after);
                assert!(program.validate().is_err(), "{after}");
                // Counting first is fine.
                let before = format!(r#"{{"effects":[{counter},{first}]}}"#);
                let program = serde_json::from_str::<AbilityProgram>(&before).expect(&before);
                program.validate().expect(&before);
            }
            // So is a later count that does not use the source's footprint.
            let realm = format!(
                r#"{{"effects":[{first},{{"op":"lose-life","who":"each","amount":{{"sites":{{"area":"realm","controller":"allied"}}}}}}]}}"#
            );
            let program = serde_json::from_str::<AbilityProgram>(&realm).expect(&realm);
            program.validate().expect(&realm);
        }
        for malformed in [r#"{"effects":[{"op":"lose-life","who":"target","amount":1}]}"#] {
            assert!(serde_json::from_str::<AbilityProgram>(malformed).is_err());
        }
    }

    #[test]
    fn heal_and_mill_parse_and_bound_their_operands() {
        let program = serde_json::from_str::<AbilityProgram>(
            r#"{"effects":[{"op":"heal","who":"controller","amount":3},{"op":"mill","who":"opponent","zone":"spellbook","count":2}]}"#,
        )
        .expect("heal and mill parse");
        program.validate().expect("valid");
        for invalid in [
            r#"{"effects":[{"op":"heal","who":"controller","amount":0}]}"#,
            r#"{"effects":[{"op":"mill","who":"controller","zone":"atlas","count":0}]}"#,
            r#"{"effects":[{"op":"mill","who":"controller","zone":"atlas","count":33}]}"#,
        ] {
            let program = serde_json::from_str::<AbilityProgram>(invalid).expect("parse");
            assert!(program.validate().is_err());
        }
        for malformed in [
            r#"{"effects":[{"op":"heal","who":"each","amount":1}]}"#,
            r#"{"effects":[{"op":"heal","who":"controller","amount":1,"cap":false}]}"#,
            r#"{"effects":[{"op":"mill","who":"controller","zone":"hand","count":1}]}"#,
        ] {
            assert!(serde_json::from_str::<AbilityProgram>(malformed).is_err());
        }
    }

    #[test]
    fn banish_takes_only_minion_recipients() {
        let program = serde_json::from_str::<AbilityProgram>(
            r#"{"selection":{"kind":"unit","unitKind":"minion","relation":"anywhere"},"effects":[{"op":"banish","recipients":"target"}]}"#,
        )
        .expect("banish parses");
        program.validate().expect("minion target");
        let any_unit = serde_json::from_str::<AbilityProgram>(
            r#"{"selection":{"kind":"unit","relation":"anywhere"},"effects":[{"op":"banish","recipients":"target"}]}"#,
        )
        .expect("parse");
        assert!(any_unit.validate().is_err());
        assert!(
            serde_json::from_str::<AbilityProgram>(
                r#"{"effects":[{"op":"banish","recipients":"bearer","zone":"hand"}]}"#,
            )
            .is_err()
        );
    }

    #[test]
    fn serde_uses_camel_case_choice_fields() {
        let program = serde_json::from_str::<AbilityProgram>(
            r#"{"effects":[{"op":"choose-unit","relation":"adjacent","alliedOnly":true}]}"#,
        )
        .expect("choice fields use the public camelCase contract");
        assert_eq!(
            serde_json::to_value(program).expect("serialize program")["effects"][0]["alliedOnly"],
            true
        );
    }

    #[test]
    fn grant_requires_an_explicit_supported_duration() {
        let grant = serde_json::json!({
            "op": "grant",
            "recipients": {"query": {
                "area": {"realm": {"region": null}},
                "kind": "minion",
                "controller": "any",
                "excludeSource": false,
            }},
            "modifier": "power",
            "amount": 1,
        });
        assert!(serde_json::from_value::<Effect>(grant.clone()).is_err());
        for duration in ["this-turn", "until-your-next-turn"] {
            let mut valid = grant.clone();
            valid["duration"] = serde_json::json!(duration);
            let effect: Effect = serde_json::from_value(valid.clone()).unwrap();
            assert_eq!(serde_json::to_value(effect).unwrap(), valid);
        }
        let mut invalid = grant.clone();
        invalid["duration"] = serde_json::json!("permanent");
        assert!(serde_json::from_value::<Effect>(invalid).is_err());
        let mut obsolete = grant;
        obsolete["op"] = serde_json::json!("grant-this-turn");
        assert!(serde_json::from_value::<Effect>(obsolete).is_err());
    }

    #[test]
    fn validation_rejects_bounds_and_unbound_recipients() {
        let too_many = AbilityProgram {
            selection: None,
            optional_selection: false,
            effects: (0..65)
                .map(|_| Effect::Draw {
                    zone: DeckZone::Atlas,
                    count: 1,
                    from: crate::ability::DeckEnd::Top,
                })
                .collect(),
        };
        assert!(too_many.validate().is_err());

        let unbound = AbilityProgram {
            selection: None,
            optional_selection: false,
            effects: vec![Effect::Damage {
                disables: None,
                recipients: UnitSet::Target,
                amount: Quantity::Fixed(1),
            }]
            .into_boxed_slice(),
        };
        assert!(unbound.validate().unwrap_err().contains("unit selection"));
    }

    #[test]
    fn validation_requires_choice_before_chosen_and_restricts_grants() {
        let chosen = AbilityProgram {
            selection: None,
            optional_selection: false,
            effects: vec![Effect::Untap {
                recipients: UnitSet::Chosen,
            }]
            .into_boxed_slice(),
        };
        assert!(
            chosen
                .validate()
                .unwrap_err()
                .contains("preceding choose-unit")
        );

        let avatar_grant = AbilityProgram {
            selection: Some(SelectionSpec::Unit {
                controller: None,
                kind: None,
                relation: SpatialRelation::Anywhere,
                power: None,
                exclude_source: false,
                disabled: false,
                or_immobile: false,
                subtype: None,
            }),
            optional_selection: false,
            effects: vec![Effect::Grant {
                recipients: UnitSet::Target,
                modifier: TemporaryModifierKind::Airborne,
                amount: 1,
                duration: EffectDuration::ThisTurn,
            }]
            .into_boxed_slice(),
        };
        assert!(avatar_grant.validate().unwrap_err().contains("minion-only"));
    }

    #[test]
    fn grants_require_bound_recipients_and_supported_amounts() {
        let unbound = AbilityProgram {
            selection: None,
            optional_selection: false,
            effects: vec![Effect::Grant {
                recipients: UnitSet::Target,
                modifier: TemporaryModifierKind::Power,
                amount: 1,
                duration: EffectDuration::ThisTurn,
            }]
            .into_boxed_slice(),
        };
        assert!(unbound.validate().unwrap_err().contains("unit selection"));

        let boolean_amount = AbilityProgram {
            selection: Some(SelectionSpec::Unit {
                controller: None,
                kind: Some(UnitKind::Minion),
                relation: SpatialRelation::Anywhere,
                power: None,
                exclude_source: false,
                disabled: false,
                or_immobile: false,
                subtype: None,
            }),
            optional_selection: false,
            effects: vec![Effect::Grant {
                recipients: UnitSet::Target,
                modifier: TemporaryModifierKind::Charge,
                amount: 2,
                duration: EffectDuration::ThisTurn,
            }]
            .into_boxed_slice(),
        };
        assert!(boolean_amount.validate().unwrap_err().contains("exactly 1"));

        let power_overflow = AbilityProgram {
            selection: Some(SelectionSpec::Unit {
                controller: None,
                kind: Some(UnitKind::Minion),
                relation: SpatialRelation::Anywhere,
                power: None,
                exclude_source: false,
                disabled: false,
                or_immobile: false,
                subtype: None,
            }),
            optional_selection: false,
            effects: vec![Effect::Grant {
                recipients: UnitSet::Target,
                modifier: TemporaryModifierKind::Power,
                amount: 256,
                duration: EffectDuration::ThisTurn,
            }]
            .into_boxed_slice(),
        };
        assert!(power_overflow.validate().unwrap_err().contains("1-255"));

        let silence = AbilityProgram {
            selection: None,
            optional_selection: false,
            effects: vec![Effect::Grant {
                recipients: UnitSet::Query(UnitCohort {
                    untapped: false,
                    area: UnitArea::Realm { region: None },
                    kind: Some(UnitKind::Minion),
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
                modifier: TemporaryModifierKind::Silence,
                amount: 1,
                duration: EffectDuration::ThisTurn,
            }]
            .into_boxed_slice(),
        };
        assert!(
            silence
                .validate()
                .unwrap_err()
                .contains("silence is unsupported")
        );
    }

    #[test]
    fn cohorts_round_trip_and_reject_unknown_or_invalid_scopes() {
        let value = serde_json::json!({
            "query": {
                "area": {"realm": {"region": "underwater"}},
                "kind": "minion",
                "controller": "enemy",
                "excludeSource": true,
            }
        });
        let set: UnitSet = serde_json::from_value(value.clone()).expect("valid cohort");
        assert_eq!(serde_json::to_value(set).expect("serialize cohort"), value);

        let unknown = serde_json::json!({
            "query": {"area": "source", "unexpected": true}
        });
        assert!(serde_json::from_value::<UnitSet>(unknown).is_err());

        let bad_scope = serde_json::json!({
            "query": {"area": "bogus"}
        });
        assert!(serde_json::from_value::<UnitSet>(bad_scope).is_err());
    }

    #[test]
    fn bound_cohorts_require_a_single_prior_valid_binding() {
        let query = UnitCohort {
            untapped: false,
            area: UnitArea::Source,
            relation: None,
            kind: Some(UnitKind::Minion),
            controller: ControllerRelation::Any,
            exclude_source: false,
            exclude_caster: false,
            subtype: None,
            or_subtype: None,
            legacy_subtype_flags: false,
            without_keyword: None,
            disabled: false,
        };
        let damage = |id| Effect::Damage {
            disables: None,
            recipients: UnitSet::Bound(id),
            amount: Quantity::Fixed(1),
        };
        let bind = || Effect::BindUnitSet { id: 7, query };
        let valid = AbilityProgram {
            selection: None,
            optional_selection: false,
            effects: vec![bind(), damage(7)].into_boxed_slice(),
        };
        valid
            .validate()
            .expect("bound cohort is available after binding");
        assert!(
            serde_json::from_value::<Effect>(serde_json::json!({
                "op": "bind-unit-set", "id": 256,
                "query": {"area":"source", "kind":"minion"}
            }))
            .is_err(),
            "binding identifier must fit its encoded slot"
        );

        let before_binding = AbilityProgram {
            effects: vec![damage(7), bind()].into_boxed_slice(),
            ..valid.clone()
        };
        assert!(
            before_binding
                .validate()
                .unwrap_err()
                .contains("no preceding binding")
        );

        let duplicate = AbilityProgram {
            effects: vec![bind(), bind()].into_boxed_slice(),
            ..valid
        };
        assert!(duplicate.validate().unwrap_err().contains("duplicates"));

        let anyone = AbilityProgram {
            effects: vec![
                Effect::BindUnitSet {
                    id: 3,
                    query: UnitCohort {
                        kind: None,
                        ..query
                    },
                },
                Effect::Disable {
                    recipients: UnitSet::Bound(3),
                    duration: EffectDuration::UntilYourNextTurn,
                    swallows: false,
                },
            ]
            .into_boxed_slice(),
            selection: None,
            optional_selection: false,
        };
        anyone.validate().expect("Avatars in the group are skipped");
    }

    #[test]
    fn location_cohorts_require_location_selection() {
        let location = UnitSet::Query(UnitCohort {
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
        });
        let program = AbilityProgram {
            selection: None,
            optional_selection: false,
            effects: vec![Effect::Untap {
                recipients: location,
            }]
            .into_boxed_slice(),
        };
        assert!(
            program
                .validate()
                .unwrap_err()
                .contains("location selection")
        );

        let realm = UnitSet::Query(UnitCohort {
            untapped: false,
            area: UnitArea::Realm { region: None },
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
        });
        let valid = AbilityProgram {
            selection: None,
            optional_selection: false,
            effects: vec![Effect::Untap { recipients: realm }].into_boxed_slice(),
        };
        valid
            .validate()
            .expect("realm query needs no declared location");

        for (area, relation) in [
            (UnitArea::Realm { region: None }, SpatialRelation::Nearby),
            (UnitArea::Source, SpatialRelation::Measured(0)),
        ] {
            let mut invalid = valid.clone();
            invalid.effects[0] = Effect::Untap {
                recipients: UnitSet::Query(UnitCohort {
                    untapped: false,
                    area,
                    relation: Some(relation),
                    kind: None,
                    controller: ControllerRelation::Any,
                    exclude_source: false,
                    exclude_caster: false,
                    subtype: None,
                    or_subtype: None,
                    legacy_subtype_flags: false,
                    without_keyword: None,
                    disabled: false,
                }),
            };
            assert!(invalid.validate().is_err());
        }
    }

    #[test]
    fn stealth_requires_minion_only_recipients() {
        let avatar = AbilityProgram {
            selection: Some(SelectionSpec::Unit {
                controller: None,
                kind: Some(UnitKind::Avatar),
                relation: SpatialRelation::Anywhere,
                power: None,
                exclude_source: false,
                disabled: false,
                or_immobile: false,
                subtype: None,
            }),
            optional_selection: false,
            effects: vec![Effect::GiveStealth {
                recipients: UnitSet::Target,
            }]
            .into_boxed_slice(),
        };
        assert!(avatar.validate().unwrap_err().contains("minion-only"));

        let minion = AbilityProgram {
            selection: None,
            optional_selection: false,
            effects: vec![Effect::GiveStealth {
                recipients: UnitSet::Query(UnitCohort {
                    untapped: false,
                    area: UnitArea::Realm { region: None },
                    kind: Some(UnitKind::Minion),
                    controller: ControllerRelation::Allied,
                    relation: None,
                    exclude_source: true,
                    exclude_caster: false,
                    subtype: None,
                    or_subtype: None,
                    legacy_subtype_flags: false,
                    without_keyword: None,
                    disabled: false,
                }),
            }]
            .into_boxed_slice(),
        };
        minion
            .validate()
            .expect("minion cohort can receive stealth");
    }

    #[test]
    fn disable_requires_until_next_turn_and_more_than_avatars() {
        let mut program = AbilityProgram {
            selection: Some(SelectionSpec::Unit {
                controller: None,
                kind: Some(UnitKind::Minion),
                relation: SpatialRelation::Nearby,
                power: None,
                exclude_source: false,
                disabled: false,
                or_immobile: false,
                subtype: None,
            }),
            optional_selection: false,
            effects: vec![Effect::Disable {
                recipients: UnitSet::Target,
                duration: EffectDuration::UntilYourNextTurn,
                swallows: false,
            }]
            .into_boxed_slice(),
        };
        program.validate().expect("valid timed minion disable");

        program.effects[0] = Effect::Disable {
            recipients: UnitSet::Target,
            duration: EffectDuration::ThisTurn,
            swallows: false,
        };
        assert!(
            program
                .validate()
                .unwrap_err()
                .contains("until-your-next-turn")
        );

        program.selection = Some(SelectionSpec::Unit {
            controller: None,
            kind: Some(UnitKind::Avatar),
            relation: SpatialRelation::Nearby,
            power: None,
            exclude_source: false,
            disabled: false,
            or_immobile: false,
            subtype: None,
        });
        program.effects[0] = Effect::Disable {
            recipients: UnitSet::Target,
            duration: EffectDuration::UntilYourNextTurn,
            swallows: false,
        };
        assert!(program.validate().unwrap_err().contains("can be disabled"));
    }
}
