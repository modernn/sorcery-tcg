use serde_json::{Value, json};
use sorcery_engine::synthetic::synthetic_demo_manifest_json;

use sorcery_engine::facts::{
    self, ArtifactEffect, CardFacts, Element, EndTurnStealth, MagicEffect, RequiredCastRegion,
    Thresholds, parse_card_definition,
};

fn thresholds() -> Value {
    json!({ "earth": 0, "fire": 0, "water": 0, "air": 0 })
}

fn avatar() -> Value {
    json!({
        "attack": 1,
        "cardType": "avatar",
        "defense": 2,
        "drawSpell": false,
        "life": 20
    })
}

fn minion() -> Value {
    json!({
        "attack": 2,
        "cardType": "minion",
        "defense": 3,
        "manaCost": 1,
        "thresholds": thresholds()
    })
}

fn spell(card_type: &str, effect: (&str, Value)) -> Value {
    let mut value = json!({
        "cardType": card_type,
        "manaCost": 1,
        "thresholds": thresholds()
    });
    value
        .as_object_mut()
        .expect("spell fixture object")
        .insert(effect.0.to_owned(), effect.1);
    value
}

fn with(mut value: Value, field: &str, added: Value) -> Value {
    value
        .as_object_mut()
        .expect("card fixture object")
        .insert(field.to_owned(), added);
    value
}

#[test]
fn parse_should_accept_each_typed_card_kind() {
    let cases = [
        ("avatar", avatar(), "avatar"),
        (
            "site",
            json!({
                "cardType": "site",
                "connectsBurrowedAllies": false,
                "elements": ["earth", "water"],
                "genesisGainMana": 2
            }),
            "site",
        ),
        (
            "artifact",
            spell("artifact", ("grantsBearerPower", json!(2))),
            "artifact",
        ),
        (
            "aura",
            spell(
                "aura",
                (
                    "immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns",
                    json!(true),
                ),
            ),
            "aura",
        ),
        (
            "magic",
            spell("magic", ("damageTargetUnit", json!(2))),
            "magic",
        ),
        ("minion", minion(), "minion"),
    ];

    for (card_id, definition, expected) in cases {
        let actual = match parse_card_definition(card_id, &definition).expect("valid card facts") {
            CardFacts::Avatar(_) => "avatar",
            CardFacts::Artifact(_) => "artifact",
            CardFacts::Aura(_) => "aura",
            CardFacts::Magic(_) => "magic",
            CardFacts::Minion(_) => "minion",
            CardFacts::Site(_) => "site",
        };
        assert_eq!(actual, expected, "{card_id}");
    }
}

#[test]
fn parse_should_accept_site_with_mixed_genesis_mana() {
    let definition = json!({
        "cardType": "site",
        "elements": ["earth"],
        "genesisGainMana": 2,
        "genesisGainManaIfOnlyControlledCopy": 1,
    });
    let CardFacts::Site(facts) =
        parse_card_definition("mixed-mana-site", &definition).expect("valid mixed mana site")
    else {
        panic!("expected site facts");
    };
    assert_eq!(facts.genesis_gain_mana, Some(2));
    assert!(facts.genesis_gain_mana_if_only_controlled_copy);
}

#[test]
fn parse_should_normalize_optional_false_and_canonical_element_order() {
    let definition = with(
        with(
            with(minion(), "airborne", json!(false)),
            "charge",
            json!(false),
        ),
        "thresholds",
        json!({ "air": 4, "water": 3, "fire": 2, "earth": 1 }),
    );

    let CardFacts::Minion(facts) =
        parse_card_definition("normalized", &definition).expect("valid normalized facts")
    else {
        panic!("expected minion facts");
    };
    assert_eq!(facts.thresholds.canonical(), [1, 2, 3, 4]);
    assert!(!facts.airborne && !facts.charge);
}

#[test]
fn parse_should_use_utf16_length_and_ecmascript_whitespace_for_card_ids() {
    let valid = "😀".repeat(128);
    let too_long = "😀".repeat(129);
    let next_line = "\u{0085}";
    let cases = [
        (valid.as_str(), true),
        (too_long.as_str(), false),
        ("\u{FEFF}", false),
        (next_line, true),
    ];

    for (card_id, accepted) in cases {
        assert_eq!(
            parse_card_definition(card_id, &avatar()).is_ok(),
            accepted,
            "card ID {card_id:?}"
        );
    }
}

#[test]
#[expect(clippy::too_many_lines)]
fn parse_should_accept_every_artifact_aura_and_magic_effect_shape() {
    let artifact_effects = [
        ("atEndOfControllerTurnUntapNearbyAllies", json!(true)),
        ("atEndOfEachTurnSiteControllerLosesLife", json!(2)),
        (
            "atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn",
            json!(2),
        ),
        ("bearerControllerChoosesExtraRandomOutcome", json!(true)),
        ("grantsBearerLethal", json!(true)),
        ("grantsBearerPower", json!(2)),
        (
            "sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves",
            json!(true),
        ),
        ("nearbyMinionsMustAttackIfAble", json!(true)),
        ("nearbyStrikesAgainstUnitsDealDoubleDamage", json!(true)),
        (
            "tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps",
            json!(true),
        ),
        (
            "tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps",
            json!(3),
        ),
        (
            "tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath",
            json!(4),
        ),
    ];
    for (field, value) in artifact_effects {
        assert!(
            parse_card_definition(field, &spell("artifact", (field, value))).is_ok(),
            "Artifact effect {field}"
        );
    }
    let composed_mask = with(
        spell("artifact", ("nearbyMinionsMustAttackIfAble", json!(true))),
        "nearbyStrikesAgainstUnitsDealDoubleDamage",
        json!(true),
    );
    let CardFacts::Artifact(facts) =
        parse_card_definition("composed-mask", &composed_mask).expect("composed Mask")
    else {
        panic!("expected Artifact facts");
    };
    assert_eq!(facts.effect, ArtifactEffect::NearbyMinionsMustAttackIfAble);
    assert!(facts.nearby_strikes_against_units_deal_double_damage);

    let monument = with(
        spell(
            "artifact",
            ("atEndOfControllerTurnUntapNearbyAllies", json!(true)),
        ),
        "cannotBeCarried",
        json!(true),
    );
    let CardFacts::Artifact(monument_facts) =
        parse_card_definition("monument", &monument).expect("Monument")
    else {
        panic!("expected Artifact facts");
    };
    assert_eq!(
        monument_facts.effect,
        ArtifactEffect::AtEndOfControllerTurnUntapNearbyAllies
    );
    assert!(monument_facts.cannot_be_carried);

    let aura_effects = [
        ("affectedSitesAreFlooded", json!(true)),
        (
            "affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold",
            json!(true),
        ),
        (
            "affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities",
            json!(true),
        ),
        (
            "atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep",
            json!(3),
        ),
        (
            "atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent",
            json!(3),
        ),
        (
            "atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf",
            json!(true),
        ),
        (
            "immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns",
            json!(true),
        ),
    ];
    for (field, value) in aura_effects {
        assert!(
            parse_card_definition(field, &spell("aura", (field, value))).is_ok(),
            "Aura effect {field}"
        );
    }

    let magic_effects = [
        ("burrowAllMinionsAndArtifactsAtTargetLandSite", json!(true)),
        ("burrowTargetAdjacentMinion", json!(true)),
        ("burrowTargetMinionOrArtifact", json!(true)),
        ("damageChainNearbyUnits", json!(true)),
        ("damageEachAbovegroundMinion", json!(1)),
        ("damageEachUnitAtLocationWithinTwoSteps", json!(2)),
        ("damageRandomUnitAtLocation", json!(2)),
        ("damageTargetUnit", json!(2)),
        (
            "destroyArtifactsAndAurasAtLocationWithinTwoSteps",
            json!(true),
        ),
        ("destroyMinionsAtWaterSiteWithinTwoSteps", json!(true)),
        ("destroyOwnArtifactAtLocationForAreaDamage", json!(3)),
        (
            "destroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps",
            json!(true),
        ),
        ("destroyTargetArtifact", json!(true)),
        ("destroyTargetAura", json!(true)),
        ("destroyTargetSite", json!(true)),
        ("disableTargetMinionWithinTwoStepsUntilDamaged", json!(true)),
        ("disableTargetNearbyMinionUntilNextTurn", json!(true)),
        ("fightAllyWithAdjacentEnemy", json!(true)),
        ("gainControlOfTargetEnemyMinionThisTurn", json!(true)),
        (
            "gainControlOfTargetEnemyMinionUntilStealthLost",
            json!(true),
        ),
        ("gainControlOfTargetNearbyMinion", json!(true)),
        ("grantAirborneToAllyThisTurn", json!(true)),
        ("grantAirborneToAllyThisTurnThenDrawSpell", json!(true)),
        ("grantAirborneToTargetMinion", json!(true)),
        ("grantChargeToAllyThisTurn", json!(true)),
        ("grantDoubleDamageToAllyNextStrikeThisTurn", json!(true)),
        ("grantFirstStrikeToAllyThisTurn", json!(true)),
        ("grantLethalToAllyThisTurn", json!(true)),
        ("grantLethalToAllyThisTurnThenDrawSpell", json!(true)),
        ("grantMovementOneToAllyThisTurnThenDrawSpell", json!(true)),
        ("grantRangedToAllyThisTurn", json!(true)),
        ("grantPowerToAllyThisTurn", json!(2)),
        ("grantPowerTwoToAllyThisTurnThenDrawSpell", json!(true)),
        ("grantStealthToAlliedMinionsThenDrawSpell", json!(true)),
        (
            "grantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell",
            json!(true),
        ),
        ("grantStealthToTargetMinion", json!(true)),
        ("grantWardToTargetMinion", json!(true)),
        ("wardEachAlliedMinionAtTargetWaterSite", json!(true)),
        ("wardNearbyMinionOrSite", json!(true)),
        ("healController", json!(2)),
        ("healTargetMinion", json!(1)),
        ("drawSites", json!(2)),
        ("drawSiteThenMayPlayLandSite", json!(true)),
        ("drawSiteThenMayPlayWaterSite", json!(true)),
        ("drawSpells", json!(2)),
        ("killMortalMinionsAtLocationWithinTwoSteps", json!(true)),
        ("killTargetMinion", json!(true)),
        ("killTargetWoundedMinion", json!(true)),
        ("leapAttackAlly", json!(true)),
        ("lureEnemyMinionOneStepCloser", json!(true)),
        (
            "pullAdjacentAbovegroundUnitToTargetWaterSiteThenDrawSpell",
            json!(true),
        ),
        ("millSites", json!(2)),
        ("millSpells", json!(2)),
        ("targetPlayerDrawsSites", json!(1)),
        ("targetPlayerDrawsSpells", json!(1)),
        ("returnMinionFromOwnCemetery", json!(true)),
        (
            "returnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell",
            json!(true),
        ),
        ("returnTargetArtifactFromOwnCemetery", json!(true)),
        ("returnTargetAuraFromOwnCemetery", json!(true)),
        ("returnTargetMagicFromOwnCemetery", json!(true)),
        ("returnTargetArtifactToOwnerHand", json!(true)),
        ("returnTargetAuraToOwnerHand", json!(true)),
        ("returnTargetMinionToOwnerHand", json!(true)),
        ("returnTargetSiteFromOwnCemetery", json!(true)),
        ("returnTargetSiteToOwnerHand", json!(true)),
        ("allyStrikesEachEnemyAtItsLocation", json!(true)),
        ("allySubmergesTargetNearbyMinion", json!(true)),
        ("allyTakesUpToTwoSteps", json!(true)),
        (
            "banishDemonAndUndeadMinionsAtLocationWithinTwoSteps",
            json!(true),
        ),
        ("submergeTargetMinion", json!(true)),
        ("summonRandomMinionFromAnyCemetery", json!(true)),
        (
            "summonTokenToAlliedMinionThenDrawSpell",
            json!("frog-token"),
        ),
        (
            "summonTokenToEachControlledSiteBorderingEnemySite",
            json!("foot-soldier"),
        ),
        ("targetPlayerDiscardsCards", json!(1)),
        ("targetPlayerGainsLife", json!(2)),
        ("targetPlayerLosesLife", json!(2)),
        ("silenceAndTapNearbyMinionThenMayDrawSpell", json!(true)),
        ("tapTargetMinion", json!(true)),
        ("teleportAllyToTargetSite", json!(true)),
        ("teleportNearbyAllyThenDrawCard", json!(true)),
        ("teleportTargetMinionArtifactOrAuraOneDiagonal", json!(true)),
        ("untapTargetMinion", json!(true)),
    ];
    for (field, value) in magic_effects {
        assert!(
            parse_card_definition(field, &spell("magic", (field, value))).is_ok(),
            "Magic effect {field}"
        );
    }

    let grid = with(
        with(
            spell(
                "magic",
                (
                    "damageUnitsAboveAndBelowTargetSiteByManhattanDistance",
                    json!([1, 2, 3, 4, 5]),
                ),
            ),
            "discardSiteAsAdditionalCost",
            json!(true),
        ),
        "destroyTargetSite",
        json!(true),
    );
    assert!(parse_card_definition("damage-grid", &grid).is_ok());
    assert!(
        parse_card_definition(
            "chosen-discard-cost",
            &with(
                spell("magic", ("drawSites", json!(1))),
                "discardCardAsAdditionalCost",
                json!(true),
            ),
        )
        .is_ok()
    );
    assert!(
        parse_card_definition(
            "pay-life-cost",
            &with(
                spell("magic", ("healController", json!(1))),
                "payLifeAsAdditionalCost",
                json!(2),
            ),
        )
        .is_ok()
    );
}

#[test]
fn rule_06_should_reject_unknown_or_noncanonical_facts() {
    let invalid = [
        (
            "unknown field",
            with(avatar(), "futureRule", json!(true)),
            "futureRule",
        ),
        (
            "obsolete fact",
            with(minion(), "genesisDrawSpell", json!(true)),
            "obsolete",
        ),
        (
            "unknown card type",
            json!({ "cardType": "realm" }),
            "cardType",
        ),
        (
            "aboveground damage must use its supported amount",
            spell("magic", ("damageEachAbovegroundMinion", json!(0))),
            "must be 1",
        ),
        (
            "true-only false",
            with(minion(), "token", json!(false)),
            "must be true",
        ),
        (
            "fractional integer",
            with(minion(), "manaCost", json!(1.5)),
            "safe integer",
        ),
        (
            "unsafe integer",
            with(minion(), "manaCost", json!(9_007_199_254_740_992_u64)),
            "safe integer",
        ),
    ];

    for (name, definition, expected_error) in invalid {
        let error = parse_card_definition(name, &definition).expect_err(name);
        assert!(
            error.to_string().contains(expected_error),
            "{name}: {error}"
        );
    }
}

#[test]
fn rule_06_typescript_parity_fixture_card_facts_should_parse() {
    let manifest_json = synthetic_demo_manifest_json(31).expect("synthetic manifest");
    let manifest: Value = serde_json::from_str(&manifest_json).expect("valid manifest JSON");
    let cards = manifest["cards"].as_object().expect("manifest cards");

    for (card_id, definition) in cards {
        parse_card_definition(card_id, definition).expect("TypeScript-supported card facts");
    }
}

#[test]
fn rule_06_should_validate_elements_thresholds_and_token_reference_ids() {
    let invalid = [
        (
            "element order",
            json!({ "cardType": "site", "elements": ["air", "earth"] }),
            "canonical order",
        ),
        (
            "duplicate element",
            json!({ "cardType": "site", "elements": ["earth", "earth"] }),
            "canonical order",
        ),
        (
            "unknown element",
            json!({ "cardType": "site", "elements": ["aether"] }),
            "unsupported element",
        ),
        (
            "missing threshold",
            with(
                minion(),
                "thresholds",
                json!({ "earth": 0, "fire": 0, "water": 0 }),
            ),
            "thresholds.air",
        ),
        (
            "unknown threshold",
            with(
                minion(),
                "thresholds",
                json!({ "earth": 0, "fire": 0, "water": 0, "air": 0, "aether": 0 }),
            ),
            "aether",
        ),
        (
            "negative threshold",
            with(
                minion(),
                "thresholds",
                json!({ "earth": -1, "fire": 0, "water": 0, "air": 0 }),
            ),
            "between 0",
        ),
        (
            "blank token reference",
            spell(
                "magic",
                (
                    "summonTokenToEachControlledSiteBorderingEnemySite",
                    json!("\u{FEFF}"),
                ),
            ),
            "UTF-16",
        ),
    ];

    for (name, definition, expected_error) in invalid {
        let error = parse_card_definition(name, &definition).expect_err(name);
        assert!(
            error.to_string().contains(expected_error),
            "{name}: {error}"
        );
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one table documents every fail-closed Magic auxiliary pairing"
)]
fn exclusive_effects_and_magic_auxiliary_facts_should_fail_closed() {
    let invalid = [
        (
            "artifact no effect",
            json!({ "cardType": "artifact", "manaCost": 0, "thresholds": thresholds() }),
            "exactly one",
        ),
        (
            "artifact two effects",
            with(
                spell("artifact", ("grantsBearerPower", json!(2))),
                "grantsBearerLethal",
                json!(true),
            ),
            "exactly one",
        ),
        (
            "nearby-must-attack flag",
            spell("artifact", ("nearbyMinionsMustAttackIfAble", json!(false))),
            "must be true",
        ),
        (
            "nearby-double-strike flag",
            spell(
                "artifact",
                ("nearbyStrikesAgainstUnitsDealDoubleDamage", json!(false)),
            ),
            "must be true",
        ),
        (
            "mask plus exclusive",
            with(
                spell("artifact", ("grantsBearerLethal", json!(true))),
                "nearbyStrikesAgainstUnitsDealDoubleDamage",
                json!(true),
            ),
            "competing artifact",
        ),
        (
            "aura two effects",
            with(
                spell(
                    "aura",
                    (
                        "immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns",
                        json!(true),
                    ),
                ),
                "atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep",
                json!(3),
            ),
            "exactly one",
        ),
        (
            "magic two effects",
            with(
                spell("magic", ("damageTargetUnit", json!(2))),
                "healController",
                json!(2),
            ),
            "exactly one",
        ),
        (
            "heal target minion exclusive",
            with(
                spell("magic", ("healTargetMinion", json!(1))),
                "healController",
                json!(2),
            ),
            "exactly one",
        ),
        (
            "heal target minion range",
            spell("magic", ("healTargetMinion", json!(0))),
            "must be between",
        ),
        (
            "targetNearby false still needs target damage",
            with(
                spell("magic", ("healController", json!(2))),
                "targetNearby",
                json!(false),
            ),
            "requires damageTargetUnit",
        ),
        (
            "untap needs target damage",
            with(
                spell("magic", ("healController", json!(2))),
                "untapTargetMinionAfterDamage",
                json!(true),
            ),
            "requires damageTargetUnit",
        ),
        (
            "incomplete damage grid",
            spell(
                "magic",
                (
                    "damageUnitsAboveAndBelowTargetSiteByManhattanDistance",
                    json!([1, 2, 3, 4, 5]),
                ),
            ),
            "defined together",
        ),
        (
            "destroy plus discard without grid",
            with(
                spell("magic", ("destroyTargetSite", json!(true))),
                "discardSiteAsAdditionalCost",
                json!(true),
            ),
            "defined together",
        ),
        (
            "chosen discard without an effect",
            spell("magic", ("discardCardAsAdditionalCost", json!(true))),
            "exactly one supported effect",
        ),
        (
            "chosen discard is not a boolean false",
            with(
                spell("magic", ("drawSites", json!(1))),
                "discardCardAsAdditionalCost",
                json!(false),
            ),
            "must be true when defined",
        ),
        (
            "competing additional discard costs",
            with(
                with(
                    with(
                        spell(
                            "magic",
                            (
                                "damageUnitsAboveAndBelowTargetSiteByManhattanDistance",
                                json!([1, 2, 3, 4, 5]),
                            ),
                        ),
                        "discardSiteAsAdditionalCost",
                        json!(true),
                    ),
                    "destroyTargetSite",
                    json!(true),
                ),
                "discardCardAsAdditionalCost",
                json!(true),
            ),
            "competing additional discard costs",
        ),
        (
            "pay life is not zero",
            with(
                spell("magic", ("healController", json!(1))),
                "payLifeAsAdditionalCost",
                json!(0),
            ),
            "must be between",
        ),
        (
            "pay life is not a boolean",
            with(
                spell("magic", ("healController", json!(1))),
                "payLifeAsAdditionalCost",
                json!(true),
            ),
            "must be a supported safe integer",
        ),
        (
            "pay life competes with chosen discard",
            with(
                with(
                    spell("magic", ("healController", json!(1))),
                    "discardCardAsAdditionalCost",
                    json!(true),
                ),
                "payLifeAsAdditionalCost",
                json!(2),
            ),
            "competing additional costs",
        ),
        (
            "bad damage grid value",
            with(
                with(
                    spell(
                        "magic",
                        (
                            "damageUnitsAboveAndBelowTargetSiteByManhattanDistance",
                            json!([1, 2, 0, 4, 5]),
                        ),
                    ),
                    "discardSiteAsAdditionalCost",
                    json!(true),
                ),
                "destroyTargetSite",
                json!(true),
            ),
            "positive damage",
        ),
    ];

    for (name, definition, expected_error) in invalid {
        let error = parse_card_definition(name, &definition).expect_err(name);
        assert!(
            error.to_string().contains(expected_error),
            "{name}: {error}"
        );
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one visible table documents the cross-field fail-closed contract"
)]
fn site_and_minion_mutual_exclusions_should_fail_closed() {
    let invalid = [
        (
            "alternative payments",
            with(
                with(minion(), "discardRandomCardInsteadOfMana", json!(true)),
                "sacrificeMinionAtSummoningLocationForManaDiscount",
                json!(2),
            ),
            "alternative summon payments",
        ),
        (
            "end-turn Stealth modes",
            with(
                with(minion(), "gainsStealthAtEndOfTurn", json!(true)),
                "gainsStealthAtEndOfTurnIfNoEnemiesNearby",
                json!(true),
            ),
            "end-turn Stealth",
        ),
        (
            "Ranged movement requires Ranged",
            with(
                minion(),
                "mayRangedStrikeOnceDuringBasicMovement",
                json!(true),
            ),
            "requires ranged",
        ),
        (
            "random teleport requires Voidwalk",
            with(
                minion(),
                "atStartOfControllerTurnTeleportToRandomSiteOrVoid",
                json!(true),
            ),
            "requires voidwalk",
        ),
        (
            "movement restrictions",
            with(
                with(minion(), "movesOnlyForward", json!(true)),
                "movesOnlySideways",
                json!(true),
            ),
            "only forward and only sideways",
        ),
        (
            "cast region ability",
            with(minion(), "mustBeCastBurrowed", json!(true)),
            "requires Burrowing",
        ),
        (
            "damage prevention",
            with(
                with(minion(), "ward", json!(true)),
                "takesLessDamage",
                json!(1),
            ),
            "damage prevention",
        ),
        (
            "start-turn draw range",
            with(minion(), "atStartOfControllerTurnDrawSpells", json!(0)),
            "must be between",
        ),
        (
            "start-turn Atlas draw range",
            with(minion(), "atStartOfControllerTurnDrawSites", json!(0)),
            "must be between",
        ),
        (
            "start-turn mill range",
            with(minion(), "atStartOfControllerTurnMillSpells", json!(0)),
            "must be between",
        ),
        (
            "start-turn Atlas mill range",
            with(minion(), "atStartOfControllerTurnMillSites", json!(0)),
            "must be between",
        ),
        (
            "must-attack flag",
            with(minion(), "mustAttackAUnitIfAble", json!(false)),
            "must be true",
        ),
        (
            "does-not-untap flag",
            with(
                minion(),
                "doesNotUntapDuringControllersStartPhase",
                json!(false),
            ),
            "must be true",
        ),
        (
            "forced-attack source flag",
            with(minion(), "enemiesMustAttackThisIfAble", json!(false)),
            "must be true",
        ),
        (
            "Landbound and Waterbound",
            with(
                with(minion(), "landbound", json!(true)),
                "waterbound",
                json!(true),
            ),
            "Landbound with Waterbound",
        ),
        (
            "start-turn mana gain range",
            with(
                minion(),
                "atStartOfControllerTurnControllerGainsMana",
                json!(0),
            ),
            "must be between",
        ),
        (
            "start-turn here damage range",
            with(
                minion(),
                "atStartOfControllerTurnDamageEachOtherUnitHere",
                json!(0),
            ),
            "must be between",
        ),
        (
            "end-turn here damage range",
            with(
                minion(),
                "atEndOfControllerTurnDamageEachOtherUnitHere",
                json!(0),
            ),
            "must be between",
        ),
        (
            "end-turn controller life gain range",
            with(
                minion(),
                "atEndOfControllerTurnControllerGainsLife",
                json!(0),
            ),
            "must be between",
        ),
        (
            "end-turn controller life loss range",
            with(
                minion(),
                "atEndOfControllerTurnControllerLosesLife",
                json!(0),
            ),
            "must be between",
        ),
        (
            "start-turn lure flag",
            with(
                minion(),
                "atStartOfControllerTurnLureNearbyEnemyMinion",
                json!(false),
            ),
            "must be true",
        ),
        (
            "Deathrite spell-draw flag",
            with(minion(), "deathriteDrawSpells", json!(1)),
            "must be boolean",
        ),
        (
            "Deathrite spell-mill flag",
            with(minion(), "deathriteMillSpells", json!(1)),
            "must be boolean",
        ),
        (
            "Deathrite site-mill flag",
            with(minion(), "deathriteMillSites", json!(1)),
            "must be boolean",
        ),
    ];

    for (name, definition, expected_error) in invalid {
        let error = parse_card_definition(name, &definition).expect_err(name);
        assert!(
            error.to_string().contains(expected_error),
            "{name}: {error}"
        );
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one function retains every normalized start-turn draw fact"
)]
fn typed_effects_should_retain_only_normalized_values() {
    let definition = with(
        with(
            spell("magic", ("damageTargetUnit", json!(3.0))),
            "targetNearby",
            json!(true),
        ),
        "untapTargetMinionAfterDamage",
        json!(true),
    );
    let CardFacts::Magic(facts) =
        parse_card_definition("lash", &definition).expect("valid targeted Magic")
    else {
        panic!("expected Magic facts");
    };
    assert_eq!(
        facts.effect,
        MagicEffect::DamageTargetUnit {
            amount: 3,
            target_nearby: true,
            untap_target_minion_after_damage: true,
        }
    );

    let CardFacts::Minion(facts) =
        parse_card_definition("draw-two", &with(minion(), "genesisDrawSpells", json!(2)))
            .expect("valid Genesis minion")
    else {
        panic!("expected minion facts");
    };
    assert_eq!(facts.genesis_draw_spells, Some(2));
    let CardFacts::Minion(facts) = parse_card_definition(
        "start-turn-draw",
        &with(minion(), "atStartOfControllerTurnDrawSpells", json!(2)),
    )
    .expect("valid start-turn draw minion") else {
        panic!("expected minion facts");
    };
    assert_eq!(facts.at_start_of_controller_turn_draw_spells, Some(2));
    let CardFacts::Minion(facts) = parse_card_definition(
        "start-turn-atlas-draw",
        &with(minion(), "atStartOfControllerTurnDrawSites", json!(2)),
    )
    .expect("valid start-turn Atlas draw minion") else {
        panic!("expected minion facts");
    };
    assert_eq!(facts.at_start_of_controller_turn_draw_sites, Some(2));
    let CardFacts::Minion(facts) = parse_card_definition(
        "start-turn-mill",
        &with(minion(), "atStartOfControllerTurnMillSpells", json!(2)),
    )
    .expect("valid start-turn mill minion") else {
        panic!("expected minion facts");
    };
    assert_eq!(facts.at_start_of_controller_turn_mill_spells, Some(2));
    let CardFacts::Minion(facts) = parse_card_definition(
        "start-turn-atlas-mill",
        &with(minion(), "atStartOfControllerTurnMillSites", json!(2)),
    )
    .expect("valid start-turn Atlas mill minion") else {
        panic!("expected minion facts");
    };
    assert_eq!(facts.at_start_of_controller_turn_mill_sites, Some(2));
    let CardFacts::Minion(facts) = parse_card_definition(
        "start-turn-draw-mill-stack",
        &with(
            with(minion(), "atStartOfControllerTurnDrawSpells", json!(1)),
            "atStartOfControllerTurnMillSpells",
            json!(1),
        ),
    )
    .expect("valid stacked start-turn draw and mill minion") else {
        panic!("expected minion facts");
    };
    assert_eq!(facts.at_start_of_controller_turn_draw_spells, Some(1));
    assert_eq!(facts.at_start_of_controller_turn_mill_spells, Some(1));
    let CardFacts::Minion(facts) = parse_card_definition(
        "start-turn-draw-life-gain-stack",
        &with(
            with(minion(), "atStartOfControllerTurnDrawSpells", json!(1)),
            "atStartOfControllerTurnControllerGainsLife",
            json!(2),
        ),
    )
    .expect("valid stacked start-turn draw and life gain minion") else {
        panic!("expected minion facts");
    };
    assert_eq!(facts.at_start_of_controller_turn_draw_spells, Some(1));
    assert_eq!(
        facts.at_start_of_controller_turn_controller_gains_life,
        Some(2)
    );
    let CardFacts::Minion(facts) = parse_card_definition(
        "start-turn-draw-life-loss-stack",
        &with(
            with(minion(), "atStartOfControllerTurnDrawSpells", json!(1)),
            "atStartOfControllerTurnControllerLosesLife",
            json!(1),
        ),
    )
    .expect("valid stacked start-turn draw and life loss minion") else {
        panic!("expected minion facts");
    };
    assert_eq!(facts.at_start_of_controller_turn_draw_spells, Some(1));
    assert_eq!(
        facts.at_start_of_controller_turn_controller_loses_life,
        Some(1)
    );
    let CardFacts::Minion(facts) = parse_card_definition(
        "end-turn-gain-loss-stack",
        &with(
            with(
                minion(),
                "atEndOfControllerTurnControllerGainsLife",
                json!(2),
            ),
            "atEndOfControllerTurnControllerLosesLife",
            json!(1),
        ),
    )
    .expect("valid stacked end-turn life gain and loss minion") else {
        panic!("expected minion facts");
    };
    assert_eq!(
        facts.at_end_of_controller_turn_controller_gains_life,
        Some(2)
    );
    assert_eq!(
        facts.at_end_of_controller_turn_controller_loses_life,
        Some(1)
    );
    let CardFacts::Minion(facts) = parse_card_definition(
        "end-turn-gain-here-damage-stack",
        &with(
            with(
                minion(),
                "atEndOfControllerTurnControllerGainsLife",
                json!(2),
            ),
            "atEndOfControllerTurnDamageEachOtherUnitHere",
            json!(1),
        ),
    )
    .expect("valid stacked end-turn life gain and here damage minion") else {
        panic!("expected minion facts");
    };
    assert_eq!(
        facts.at_end_of_controller_turn_controller_gains_life,
        Some(2)
    );
    assert_eq!(
        facts.at_end_of_controller_turn_damage_each_other_unit_here,
        Some(1)
    );
    let CardFacts::Site(facts) = parse_card_definition(
        "site-discard-draw-stack",
        &with(
            with(
                json!({ "cardType": "site", "elements": [] }),
                "genesisDiscardTopSpells",
                json!(2),
            ),
            "genesisDrawSpellPerAdjacentSameCard",
            json!(true),
        ),
    )
    .expect("valid stacked site Genesis discard and draw") else {
        panic!("expected site facts");
    };
    assert!(facts.genesis_discard_top_spells);
    assert!(facts.genesis_draw_spell_per_adjacent_same_card);
    let CardFacts::Minion(facts) = parse_card_definition(
        "deathrite-draw-spells",
        &with(minion(), "deathriteDrawSpells", json!(true)),
    )
    .expect("valid Deathrite spell-draw minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.deathrite_draw_spells);
    let CardFacts::Minion(facts) = parse_card_definition(
        "deathrite-mill-spells",
        &with(minion(), "deathriteMillSpells", json!(true)),
    )
    .expect("valid Deathrite spell-mill minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.deathrite_mill_spells);
    let CardFacts::Minion(facts) = parse_card_definition(
        "deathrite-mill-sites",
        &with(minion(), "deathriteMillSites", json!(true)),
    )
    .expect("valid Deathrite site-mill minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.deathrite_mill_sites);
    let CardFacts::Minion(facts) = parse_card_definition(
        "start-turn-lure",
        &with(
            minion(),
            "atStartOfControllerTurnLureNearbyEnemyMinion",
            json!(true),
        ),
    )
    .expect("valid start-turn lure minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.at_start_of_controller_turn_lure_nearby_enemy_minion);
    let CardFacts::Minion(facts) = parse_card_definition(
        "start-turn-life-loss",
        &with(
            minion(),
            "atStartOfControllerTurnControllerLosesLife",
            json!(2),
        ),
    )
    .expect("valid start-turn life-loss minion") else {
        panic!("expected minion facts");
    };
    assert_eq!(
        facts.at_start_of_controller_turn_controller_loses_life,
        Some(2)
    );
    let CardFacts::Minion(facts) = parse_card_definition(
        "start-turn-life-gain",
        &with(
            minion(),
            "atStartOfControllerTurnControllerGainsLife",
            json!(2),
        ),
    )
    .expect("valid start-turn life-gain minion") else {
        panic!("expected minion facts");
    };
    assert_eq!(
        facts.at_start_of_controller_turn_controller_gains_life,
        Some(2)
    );
    let CardFacts::Minion(facts) = parse_card_definition(
        "start-turn-mana-gain",
        &with(
            minion(),
            "atStartOfControllerTurnControllerGainsMana",
            json!(1),
        ),
    )
    .expect("valid start-turn mana-gain minion") else {
        panic!("expected minion facts");
    };
    assert_eq!(
        facts.at_start_of_controller_turn_controller_gains_mana,
        Some(1)
    );
    let CardFacts::Minion(facts) = parse_card_definition(
        "start-turn-here-damage",
        &with(
            minion(),
            "atStartOfControllerTurnDamageEachOtherUnitHere",
            json!(1),
        ),
    )
    .expect("valid start-turn here-damage minion") else {
        panic!("expected minion facts");
    };
    assert_eq!(
        facts.at_start_of_controller_turn_damage_each_other_unit_here,
        Some(1)
    );
    let CardFacts::Minion(facts) = parse_card_definition(
        "end-turn-here-damage",
        &with(
            minion(),
            "atEndOfControllerTurnDamageEachOtherUnitHere",
            json!(1),
        ),
    )
    .expect("valid end-turn here-damage minion") else {
        panic!("expected minion facts");
    };
    assert_eq!(
        facts.at_end_of_controller_turn_damage_each_other_unit_here,
        Some(1)
    );
    let CardFacts::Minion(facts) = parse_card_definition(
        "end-turn-life-gain",
        &with(
            minion(),
            "atEndOfControllerTurnControllerGainsLife",
            json!(2),
        ),
    )
    .expect("valid end-turn life-gain minion") else {
        panic!("expected minion facts");
    };
    assert_eq!(
        facts.at_end_of_controller_turn_controller_gains_life,
        Some(2)
    );
    let CardFacts::Minion(facts) = parse_card_definition(
        "end-turn-life-loss",
        &with(
            minion(),
            "atEndOfControllerTurnControllerLosesLife",
            json!(2),
        ),
    )
    .expect("valid end-turn life-loss minion") else {
        panic!("expected minion facts");
    };
    assert_eq!(
        facts.at_end_of_controller_turn_controller_loses_life,
        Some(2)
    );
    let CardFacts::Minion(facts) = parse_card_definition(
        "end-turn-life-gain-with-ignited",
        &with(
            with(
                minion(),
                "atEndOfControllerTurnControllerGainsLife",
                json!(2),
            ),
            "diesAtEndOfControllerTurn",
            json!(true),
        ),
    )
    .expect("Ignited may coexist with an end-turn life pulse") else {
        panic!("expected minion facts");
    };
    assert_eq!(
        facts.at_end_of_controller_turn_controller_gains_life,
        Some(2)
    );
    assert!(facts.dies_at_end_of_controller_turn);
    let CardFacts::Minion(facts) = parse_card_definition(
        "must-attack",
        &with(minion(), "mustAttackAUnitIfAble", json!(true)),
    )
    .expect("valid must-attack minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.must_attack_a_unit_if_able);
    let CardFacts::Minion(facts) = parse_card_definition(
        "does-not-untap",
        &with(
            minion(),
            "doesNotUntapDuringControllersStartPhase",
            json!(true),
        ),
    )
    .expect("valid does-not-untap minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.does_not_untap_during_controllers_start_phase);
    let CardFacts::Minion(facts) = parse_card_definition(
        "forced-attack-source",
        &with(minion(), "enemiesMustAttackThisIfAble", json!(true)),
    )
    .expect("valid forced-attack source minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.enemies_must_attack_this_if_able);
    assert_eq!(facts.thresholds, Thresholds::default());
    assert_eq!(facts.provides, None::<Element>);

    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-draw",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "genesisDrawSpells",
            json!(1),
        ),
    )
    .expect("valid oversized Genesis minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert_eq!(facts.genesis_draw_spells, Some(1));

    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-caster",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "spellcaster",
            json!(true),
        ),
    )
    .expect("valid oversized Spellcaster") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.spellcaster);

    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-deathrite",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "deathriteDamageEachUnitHere",
            json!(1),
        ),
    )
    .expect("valid oversized Deathrite minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert_eq!(facts.deathrite_damage_each_unit_here, Some(1));

    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-here",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "genesisDamageEachOtherUnitHere",
            json!(1),
        ),
    )
    .expect("valid oversized Genesis here minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.genesis_damage_each_other_unit_here);
}

#[test]
fn oversized_discard_here_and_any_site_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-discard-here",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "discardSpellToDamageRandomOtherUnitHere",
            json!(1),
        ),
    )
    .expect("valid oversized discard-here minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert_eq!(
        facts.discard_spell_to_damage_random_other_unit_here,
        Some(1)
    );

    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-any-site",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "summonToAnySite",
            json!(true),
        ),
    )
    .expect("valid oversized summon-to-any-site minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.summon_to_any_site);
}

#[test]
fn oversized_waterbound_and_threshold_suppression_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-waterbound",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "waterbound",
            json!(true),
        ),
    )
    .expect("valid oversized Waterbound minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.waterbound);

    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-landbound",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "landbound",
            json!(true),
        ),
    )
    .expect("valid oversized Landbound minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.landbound);

    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-rats",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "siteProvidesNoThreshold",
            json!(true),
        ),
    )
    .expect("valid oversized threshold-suppression minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.site_provides_no_threshold);
}

#[test]
fn oversized_ranged_and_tower_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-ranged",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "ranged",
            json!(true),
        ),
    )
    .expect("valid oversized Ranged minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.ranged);

    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-tower",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "gainsPowerRangedAndSpellcasterAtopTower",
            json!(2),
        ),
    )
    .expect("valid oversized Tower-conditional minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.gains_power_ranged_and_spellcaster_atop_tower);
}

#[test]
fn oversized_ordinary_and_sacrifice_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-ordinary",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "ordinary",
            json!(true),
        ),
    )
    .expect("valid oversized Ordinary minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.ordinary);

    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-sacrifice",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "sacrificeMinionAtSummoningLocationForManaDiscount",
            json!(2),
        ),
    )
    .expect("valid oversized sacrifice-discount minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert_eq!(
        facts.alternative_summon_payment,
        Some(facts::AlternativeSummonPayment::SacrificeMinionAtSummoningLocationForManaDiscountTwo)
    );
}

#[test]
fn genesis_disable_with_lose_controller_life_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "disable-lose-life",
        &with(
            with(minion(), "genesisDisableSelfUntilDamaged", json!(true)),
            "genesisLoseControllerLife",
            json!(2),
        ),
    )
    .expect("valid disable plus lose-life minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.genesis_disable_self_until_damaged);
    assert!(facts.genesis_lose_controller_life);
}

#[test]
fn genesis_draw_spells_with_heal_controller_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "draw-heal",
        &with(
            with(minion(), "genesisDrawSpells", json!(1)),
            "genesisHealController",
            json!(2),
        ),
    )
    .expect("valid stacked draw-spell and heal minion") else {
        panic!("expected minion facts");
    };
    assert_eq!(facts.genesis_draw_spells, Some(1));
    assert!(facts.genesis_heal_controller);
}

#[test]
fn genesis_disable_with_heal_controller_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "disable-heal",
        &with(
            with(minion(), "genesisDisableSelfUntilDamaged", json!(true)),
            "genesisHealController",
            json!(2),
        ),
    )
    .expect("valid disable plus heal minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.genesis_disable_self_until_damaged);
    assert!(facts.genesis_heal_controller);
}

#[test]
fn genesis_disable_with_targeted_damage_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "disable-targeted-damage",
        &with(
            with(minion(), "genesisDisableSelfUntilDamaged", json!(true)),
            "genesisMayDamageTargetAdjacentUnit",
            json!(2),
        ),
    )
    .expect("valid disable plus targeted damage minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.genesis_disable_self_until_damaged);
    assert!(facts.genesis_may_damage_target_adjacent_unit);
}

#[test]
fn genesis_disable_with_draw_spells_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "disable-draw-spells",
        &with(
            with(minion(), "genesisDisableSelfUntilDamaged", json!(true)),
            "genesisDrawSpells",
            json!(1),
        ),
    )
    .expect("valid disable plus draw-spells minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.genesis_disable_self_until_damaged);
    assert_eq!(facts.genesis_draw_spells, Some(1));
}

#[test]
fn genesis_disable_with_each_other_unit_here_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "disable-here-damage",
        &with(
            with(minion(), "genesisDisableSelfUntilDamaged", json!(true)),
            "genesisDamageEachOtherUnitHere",
            json!(1),
        ),
    )
    .expect("valid disable plus here-damage minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.genesis_disable_self_until_damaged);
    assert!(facts.genesis_damage_each_other_unit_here);
}

#[test]
fn genesis_disable_with_draw_site_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "disable-draw-site",
        &with(
            with(minion(), "genesisDisableSelfUntilDamaged", json!(true)),
            "genesisDrawSite",
            json!(true),
        ),
    )
    .expect("valid disable plus draw-site minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.genesis_disable_self_until_damaged);
    assert!(facts.genesis_draw_site);
}

#[test]
fn genesis_disable_with_strike_here_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "disable-strike-here",
        &with(
            with(minion(), "genesisDisableSelfUntilDamaged", json!(true)),
            "genesisStrikeEachEnemyHere",
            json!(true),
        ),
    )
    .expect("valid disable plus strike-here minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.genesis_disable_self_until_damaged);
    assert!(facts.genesis_strike_each_enemy_here);
}

#[test]
fn genesis_tapped_minion_control_here_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "genesis-tapped-control",
        &with(
            minion(),
            "genesisGainControlOfTappedMinionsHereUntilThisLeaves",
            json!(true),
        ),
    )
    .expect("valid Genesis tapped-minion control minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.genesis_gain_control_of_tapped_minions_here_until_this_leaves);
}

#[test]
fn genesis_previous_player_control_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "genesis-previous-player-control",
        &with(
            minion(),
            "genesisEachPlayerControlledByPreviousPlayerNextTurn",
            json!(true),
        ),
    )
    .expect("valid Genesis previous-player control minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.genesis_each_player_controlled_by_previous_player_next_turn);
}

#[test]
fn genesis_untap_adjacent_allies_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "genesis-untap-adjacent",
        &with(minion(), "genesisUntapAdjacentAllies", json!(true)),
    )
    .expect("valid Genesis untap-adjacent-allies minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.genesis_untap_adjacent_allies);
}

#[test]
fn return_up_to_three_cemetery_cards_to_deck_bottom_then_draw_spell_should_parse() {
    let CardFacts::Magic(facts) = parse_card_definition(
        "cemetery-to-bottom-then-draw",
        &spell(
            "magic",
            (
                "returnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell",
                json!(true),
            ),
        ),
    )
    .expect("valid cemetery-to-bottom then draw-spell Magic") else {
        panic!("expected Magic facts");
    };
    assert_eq!(
        facts.effect,
        MagicEffect::ReturnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell
    );
}

#[test]
fn pull_adjacent_aboveground_unit_to_target_water_site_then_draw_spell_should_parse() {
    let CardFacts::Magic(facts) = parse_card_definition(
        "pull-adjacent-to-water-then-draw",
        &spell(
            "magic",
            (
                "pullAdjacentAbovegroundUnitToTargetWaterSiteThenDrawSpell",
                json!(true),
            ),
        ),
    )
    .expect("valid pull-adjacent-to-water-site then draw-spell Magic") else {
        panic!("expected Magic facts");
    };
    assert_eq!(
        facts.effect,
        MagicEffect::PullAdjacentAbovegroundUnitToTargetWaterSiteThenDrawSpell
    );
}

#[test]
fn ward_each_allied_minion_at_target_water_site_should_parse() {
    let CardFacts::Magic(facts) = parse_card_definition(
        "ward-each-ally-at-water-site",
        &spell(
            "magic",
            ("wardEachAlliedMinionAtTargetWaterSite", json!(true)),
        ),
    )
    .expect("valid ward-each-allied-minion-at-water-site Magic") else {
        panic!("expected Magic facts");
    };
    assert_eq!(
        facts.effect,
        MagicEffect::WardEachAlliedMinionAtTargetWaterSite
    );
}

#[test]
fn ward_nearby_minion_or_site_should_parse() {
    let CardFacts::Magic(facts) = parse_card_definition(
        "ward-nearby-minion-or-site",
        &spell("magic", ("wardNearbyMinionOrSite", json!(true))),
    )
    .expect("valid ward-nearby-minion-or-site Magic") else {
        panic!("expected Magic facts");
    };
    assert_eq!(facts.effect, MagicEffect::WardNearbyMinionOrSite);
}

#[test]
fn burrow_target_adjacent_minion_should_parse() {
    let CardFacts::Magic(facts) = parse_card_definition(
        "burrow-target-adjacent-minion",
        &spell("magic", ("burrowTargetAdjacentMinion", json!(true))),
    )
    .expect("valid burrow-target-adjacent-minion Magic") else {
        panic!("expected Magic facts");
    };
    assert_eq!(facts.effect, MagicEffect::BurrowTargetAdjacentMinion);
}

#[test]
fn ally_strikes_each_enemy_at_its_location_should_parse() {
    let CardFacts::Magic(facts) = parse_card_definition(
        "ally-strikes-each-enemy-at-its-location",
        &spell("magic", ("allyStrikesEachEnemyAtItsLocation", json!(true))),
    )
    .expect("valid ally-strikes-each-enemy-at-its-location Magic") else {
        panic!("expected Magic facts");
    };
    assert_eq!(facts.effect, MagicEffect::AllyStrikesEachEnemyAtItsLocation);
}

#[test]
fn ally_submerges_target_nearby_minion_should_parse() {
    let CardFacts::Magic(facts) = parse_card_definition(
        "ally-submerges-target-nearby-minion",
        &spell("magic", ("allySubmergesTargetNearbyMinion", json!(true))),
    )
    .expect("valid ally-submerges-target-nearby-minion Magic") else {
        panic!("expected Magic facts");
    };
    assert_eq!(facts.effect, MagicEffect::AllySubmergesTargetNearbyMinion);
}

#[test]
fn ally_takes_up_to_two_steps_should_parse() {
    let CardFacts::Magic(facts) = parse_card_definition(
        "ally-takes-up-to-two-steps",
        &spell("magic", ("allyTakesUpToTwoSteps", json!(true))),
    )
    .expect("valid ally-takes-up-to-two-steps Magic") else {
        panic!("expected Magic facts");
    };
    assert_eq!(facts.effect, MagicEffect::AllyTakesUpToTwoSteps);
}

#[test]
fn teleport_target_one_diagonal_should_parse() {
    let CardFacts::Magic(facts) = parse_card_definition(
        "teleport-target-one-diagonal",
        &spell(
            "magic",
            ("teleportTargetMinionArtifactOrAuraOneDiagonal", json!(true)),
        ),
    )
    .expect("valid teleport-target-one-diagonal Magic") else {
        panic!("expected Magic facts");
    };
    assert_eq!(
        facts.effect,
        MagicEffect::TeleportTargetMinionArtifactOrAuraOneDiagonal
    );
}

#[test]
fn banish_demon_and_undead_minions_at_location_within_two_steps_should_parse() {
    let CardFacts::Magic(facts) = parse_card_definition(
        "banish-demon-and-undead-minions-at-location-within-two-steps",
        &spell(
            "magic",
            (
                "banishDemonAndUndeadMinionsAtLocationWithinTwoSteps",
                json!(true),
            ),
        ),
    )
    .expect("valid banish-demon-and-undead-minions-at-location-within-two-steps Magic") else {
        panic!("expected Magic facts");
    };
    assert_eq!(
        facts.effect,
        MagicEffect::BanishDemonAndUndeadMinionsAtLocationWithinTwoSteps
    );
}

#[test]
fn banish_demon_and_undead_must_not_combine_with_kill_mortal() {
    let error = parse_card_definition(
        "banish-plus-kill-mortal",
        &with(
            spell(
                "magic",
                (
                    "banishDemonAndUndeadMinionsAtLocationWithinTwoSteps",
                    json!(true),
                ),
            ),
            "killMortalMinionsAtLocationWithinTwoSteps",
            json!(true),
        ),
    )
    .expect_err("banish stays exclusive of kill-mortal location Magic");
    assert!(error.to_string().contains("exactly one"), "{error}");
}

#[test]
fn demon_and_undead_minion_flags_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "demon-undead-minion",
        &with(with(minion(), "demon", json!(true)), "undead", json!(true)),
    )
    .expect("valid demon+undead minion") else {
        panic!("expected Minion facts");
    };
    assert!(facts.demon);
    assert!(facts.undead);
}

#[test]
fn demon_and_undead_minion_flags_must_be_true_when_defined() {
    let demon_error = parse_card_definition("false-demon", &with(minion(), "demon", json!(false)))
        .expect_err("demon stays true-only");
    assert!(demon_error.to_string().contains("demon"), "{demon_error}");
    let undead_error =
        parse_card_definition("false-undead", &with(minion(), "undead", json!(false)))
            .expect_err("undead stays true-only");
    assert!(
        undead_error.to_string().contains("undead"),
        "{undead_error}"
    );
}

#[test]
fn kill_mortal_minions_at_location_within_two_steps_should_parse() {
    let CardFacts::Magic(facts) = parse_card_definition(
        "kill-mortal-minions-at-location-within-two-steps",
        &spell(
            "magic",
            ("killMortalMinionsAtLocationWithinTwoSteps", json!(true)),
        ),
    )
    .expect("valid kill-mortal-minions-at-location-within-two-steps Magic") else {
        panic!("expected Magic facts");
    };
    assert_eq!(
        facts.effect,
        MagicEffect::KillMortalMinionsAtLocationWithinTwoSteps
    );
}

#[test]
fn destroy_artifacts_and_auras_at_location_within_two_steps_should_parse() {
    let CardFacts::Magic(facts) = parse_card_definition(
        "destroy-artifacts-and-auras-at-location",
        &spell(
            "magic",
            (
                "destroyArtifactsAndAurasAtLocationWithinTwoSteps",
                json!(true),
            ),
        ),
    )
    .expect("valid destroy-artifacts-and-auras-at-location Magic") else {
        panic!("expected Magic facts");
    };
    assert_eq!(
        facts.effect,
        MagicEffect::DestroyArtifactsAndAurasAtLocationWithinTwoSteps
    );
}

#[test]
fn destroy_minions_at_water_site_within_two_steps_should_parse() {
    let CardFacts::Magic(facts) = parse_card_definition(
        "destroy-minions-at-water-site-within-two-steps",
        &spell(
            "magic",
            ("destroyMinionsAtWaterSiteWithinTwoSteps", json!(true)),
        ),
    )
    .expect("valid destroy-minions-at-water-site-within-two-steps Magic") else {
        panic!("expected Magic facts");
    };
    assert_eq!(
        facts.effect,
        MagicEffect::DestroyMinionsAtWaterSiteWithinTwoSteps
    );
}

#[test]
fn destroy_undead_minions_and_artifacts_at_location_within_two_steps_should_parse() {
    let CardFacts::Magic(facts) = parse_card_definition(
        "destroy-undead-minions-and-artifacts-at-location",
        &spell(
            "magic",
            (
                "destroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps",
                json!(true),
            ),
        ),
    )
    .expect("valid destroy-undead-minions-and-artifacts-at-location Magic") else {
        panic!("expected Magic facts");
    };
    assert_eq!(
        facts.effect,
        MagicEffect::DestroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps
    );
}

#[test]
fn destroy_minions_at_water_site_must_not_combine_with_location_damage() {
    let error = parse_card_definition(
        "boil-plus-location-damage",
        &with(
            spell(
                "magic",
                ("destroyMinionsAtWaterSiteWithinTwoSteps", json!(true)),
            ),
            "damageEachUnitAtLocationWithinTwoSteps",
            json!(3),
        ),
    )
    .expect_err("Boil stays exclusive of damageEachUnitAtLocationWithinTwoSteps");
    assert!(error.to_string().contains("exactly one"), "{error}");
}

#[test]
fn destroy_undead_minions_and_artifacts_must_not_combine_with_destroy_artifacts_and_auras() {
    let error = parse_card_definition(
        "unravel-plus-unmake",
        &with(
            spell(
                "magic",
                (
                    "destroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps",
                    json!(true),
                ),
            ),
            "destroyArtifactsAndAurasAtLocationWithinTwoSteps",
            json!(true),
        ),
    )
    .expect_err("Unravel stays exclusive of destroyArtifactsAndAurasAtLocationWithinTwoSteps");
    assert!(error.to_string().contains("exactly one"), "{error}");
}

#[test]
fn destroy_minions_at_water_site_must_not_combine_with_kill_mortal_here() {
    let error = parse_card_definition(
        "boil-plus-kill-mortal-here",
        &with(
            spell(
                "magic",
                ("destroyMinionsAtWaterSiteWithinTwoSteps", json!(true)),
            ),
            "killMortalMinionsAtLocationWithinTwoSteps",
            json!(true),
        ),
    )
    .expect_err("Boil stays exclusive of killMortalMinionsAtLocationWithinTwoSteps");
    assert!(error.to_string().contains("exactly one"), "{error}");
}

#[test]
fn destroy_undead_minions_and_artifacts_must_not_combine_with_kill_mortal() {
    let error = parse_card_definition(
        "unravel-plus-mortality",
        &with(
            spell(
                "magic",
                (
                    "destroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps",
                    json!(true),
                ),
            ),
            "killMortalMinionsAtLocationWithinTwoSteps",
            json!(true),
        ),
    )
    .expect_err("Unravel stays exclusive of killMortalMinionsAtLocationWithinTwoSteps");
    assert!(error.to_string().contains("exactly one"), "{error}");
}

#[test]
fn destroy_artifacts_and_auras_at_location_must_not_combine_with_destroy_target_artifact() {
    let error = parse_card_definition(
        "destroy-relics-here-plus-destroy-target-artifact",
        &with(
            spell(
                "magic",
                (
                    "destroyArtifactsAndAurasAtLocationWithinTwoSteps",
                    json!(true),
                ),
            ),
            "destroyTargetArtifact",
            json!(true),
        ),
    )
    .expect_err("composed location destroy stays exclusive of destroyTargetArtifact");
    assert!(error.to_string().contains("exactly one"), "{error}");
}

#[test]
fn destroy_own_artifact_at_location_for_area_damage_should_parse() {
    let CardFacts::Magic(facts) = parse_card_definition(
        "destroy-own-artifact-at-location-for-area-damage",
        &spell(
            "magic",
            ("destroyOwnArtifactAtLocationForAreaDamage", json!(3)),
        ),
    )
    .expect("valid destroy-own-artifact-at-location-for-area-damage Magic") else {
        panic!("expected Magic facts");
    };
    assert_eq!(
        facts.effect,
        MagicEffect::DestroyOwnArtifactAtLocationForAreaDamage(3)
    );
}

#[test]
fn destroy_own_artifact_at_location_for_area_damage_must_be_three() {
    let error = parse_card_definition(
        "destroy-own-artifact-wrong-amount",
        &spell(
            "magic",
            ("destroyOwnArtifactAtLocationForAreaDamage", json!(2)),
        ),
    )
    .expect_err("Detonate area damage stays fixed at 3");
    assert!(error.to_string().contains("must be 3"), "{error}");
}

#[test]
fn destroy_own_artifact_at_location_must_not_combine_with_destroy_target_artifact() {
    let error = parse_card_definition(
        "detonate-plus-destroy-target-artifact",
        &with(
            spell(
                "magic",
                ("destroyOwnArtifactAtLocationForAreaDamage", json!(3)),
            ),
            "destroyTargetArtifact",
            json!(true),
        ),
    )
    .expect_err("Detonate stays exclusive of destroyTargetArtifact");
    assert!(error.to_string().contains("exactly one"), "{error}");
}

#[test]
fn silence_and_tap_nearby_minion_then_may_draw_spell_should_parse() {
    let CardFacts::Magic(facts) = parse_card_definition(
        "silence-and-tap-nearby-then-may-draw",
        &spell(
            "magic",
            ("silenceAndTapNearbyMinionThenMayDrawSpell", json!(true)),
        ),
    )
    .expect("valid silence-and-tap-nearby then may-draw Magic") else {
        panic!("expected Magic facts");
    };
    assert_eq!(
        facts.effect,
        MagicEffect::SilenceAndTapNearbyMinionThenMayDrawSpell
    );
}

#[test]
fn summon_token_to_allied_minion_then_draw_spell_should_parse() {
    let CardFacts::Magic(facts) = parse_card_definition(
        "summon-token-to-ally-then-draw",
        &spell(
            "magic",
            (
                "summonTokenToAlliedMinionThenDrawSpell",
                json!("frog-token"),
            ),
        ),
    )
    .expect("valid summon-token-to-ally then draw-spell Magic") else {
        panic!("expected Magic facts");
    };
    assert_eq!(
        facts.effect,
        MagicEffect::SummonTokenToAlliedMinionThenDrawSpell("frog-token".into())
    );
}

#[test]
fn grant_stealth_to_allied_minion_occupying_enemy_site_then_draw_spell_should_parse() {
    let CardFacts::Magic(facts) = parse_card_definition(
        "grant-stealth-enemy-site-then-draw",
        &spell(
            "magic",
            (
                "grantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell",
                json!(true),
            ),
        ),
    )
    .expect("valid grant-Stealth-on-enemy-site then draw-spell Magic") else {
        panic!("expected Magic facts");
    };
    assert_eq!(
        facts.effect,
        MagicEffect::GrantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell
    );
}

#[test]
fn grant_stealth_to_allied_minions_then_draw_spell_should_parse() {
    let CardFacts::Magic(facts) = parse_card_definition(
        "grant-stealth-allied-then-draw",
        &spell(
            "magic",
            ("grantStealthToAlliedMinionsThenDrawSpell", json!(true)),
        ),
    )
    .expect("valid grant-Stealth-to-allied-minions then draw-spell Magic") else {
        panic!("expected Magic facts");
    };
    assert_eq!(
        facts.effect,
        MagicEffect::GrantStealthToAlliedMinionsThenDrawSpell
    );
}

#[test]
fn nearby_avatar_discard_control_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "nearby-avatar-discard-control",
        &with(
            minion(),
            "nearbyAvatarsMayDiscardCardToGainControlOfThis",
            json!(true),
        ),
    )
    .expect("valid nearby-Avatar discard control minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.nearby_avatars_may_discard_card_to_gain_control_of_this);
}

#[test]
fn targeted_genesis_with_random_card_discard_payment_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "targeted-genesis-alt-payment",
        &with(
            with(minion(), "genesisMayDamageTargetAdjacentUnit", json!(2)),
            "discardRandomCardInsteadOfMana",
            json!(true),
        ),
    )
    .expect("valid targeted Genesis with alternative payment minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.genesis_may_damage_target_adjacent_unit);
    assert_eq!(
        facts.alternative_summon_payment,
        Some(facts::AlternativeSummonPayment::DiscardRandomCardInsteadOfMana)
    );
}

#[test]
fn targeted_genesis_with_sacrifice_discount_payment_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "targeted-genesis-sacrifice-payment",
        &with(
            with(minion(), "genesisMayDamageTargetAdjacentUnit", json!(2)),
            "sacrificeMinionAtSummoningLocationForManaDiscount",
            json!(2),
        ),
    )
    .expect("valid targeted Genesis with sacrifice payment minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.genesis_may_damage_target_adjacent_unit);
    assert_eq!(
        facts.alternative_summon_payment,
        Some(facts::AlternativeSummonPayment::SacrificeMinionAtSummoningLocationForManaDiscountTwo)
    );
}

#[test]
fn oversized_water_site_cast_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-water-cast",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "mustBeCastToWaterSite",
            json!(true),
        ),
    )
    .expect("valid oversized water-site cast minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.must_be_cast_to_water_site);

    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-water-cast-any-site",
        &with(
            with(
                with(minion(), "occupiesSquareArea", json!(2)),
                "mustBeCastToWaterSite",
                json!(true),
            ),
            "summonToAnySite",
            json!(true),
        ),
    )
    .expect("valid oversized water-site any-site minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.must_be_cast_to_water_site);
    assert!(facts.summon_to_any_site);
}

#[test]
fn oversized_activated_and_drag_projectiles_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-activated-projectile",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "tapToShootProjectileDamage",
            json!(1),
        ),
    )
    .expect("valid oversized activated-projectile minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert_eq!(facts.tap_to_shoot_projectile_damage, Some(1));

    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-drag-projectile",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "shootsDragProjectile",
            json!(true),
        ),
    )
    .expect("valid oversized drag-projectile minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.shoots_drag_projectile);
}

#[test]
fn oversized_burrowing_and_submerge_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-burrowing",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "burrowing",
            json!(true),
        ),
    )
    .expect("valid oversized Burrowing minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.burrowing);

    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-submerge",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "submerge",
            json!(true),
        ),
    )
    .expect("valid oversized Submerge minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.submerge);
}

#[test]
fn oversized_required_cast_regions_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-burrowed-only",
        &with(
            with(
                with(minion(), "occupiesSquareArea", json!(2)),
                "burrowing",
                json!(true),
            ),
            "mustBeCastBurrowed",
            json!(true),
        ),
    )
    .expect("valid oversized burrowed-only minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.burrowing);
    assert_eq!(
        facts.required_cast_region,
        Some(RequiredCastRegion::Underground)
    );

    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-submerged-only",
        &with(
            with(
                with(minion(), "occupiesSquareArea", json!(2)),
                "submerge",
                json!(true),
            ),
            "mustBeCastSubmerged",
            json!(true),
        ),
    )
    .expect("valid oversized submerged-only minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.submerge);
    assert_eq!(
        facts.required_cast_region,
        Some(RequiredCastRegion::Underwater)
    );
}

#[test]
fn oversized_area_damage_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-area-damage",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "tapToDamageEachUnitAtAdjacentLocation",
            json!(2),
        ),
    )
    .expect("valid oversized area-damage minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.tap_to_damage_each_unit_at_adjacent_location);
}

#[test]
fn oversized_nearby_aura_and_stealth_loss_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-nearby-aura",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "otherNearbyAlliesPowerBonus",
            json!(1),
        ),
    )
    .expect("valid oversized nearby-aura minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.other_nearby_allies_power_bonus);

    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-scent-hounds",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "nearbyEnemiesPermanentlyLoseStealth",
            json!(true),
        ),
    )
    .expect("valid oversized Scent Hounds minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.nearby_enemies_permanently_lose_stealth);
}

#[test]
fn oversized_conditional_end_turn_stealth_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-conditional-stealth",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "gainsStealthAtEndOfTurnIfNoEnemiesNearby",
            json!(true),
        ),
    )
    .expect("valid oversized conditional end-turn Stealth minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert_eq!(
        facts.end_turn_stealth,
        Some(EndTurnStealth::IfNoEnemiesNearby)
    );
}

#[test]
fn oversized_during_movement_and_post_ranged_step_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-during-movement-ranged",
        &with(
            with(
                with(minion(), "occupiesSquareArea", json!(2)),
                "ranged",
                json!(true),
            ),
            "mayRangedStrikeOnceDuringBasicMovement",
            json!(true),
        ),
    )
    .expect("valid oversized during-movement Ranged minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.ranged);
    assert!(facts.may_ranged_strike_once_during_basic_movement);

    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-post-ranged-step",
        &with(
            with(
                with(minion(), "occupiesSquareArea", json!(2)),
                "ranged",
                json!(true),
            ),
            "mayStepAfterRangedStrike",
            json!(true),
        ),
    )
    .expect("valid oversized post-Ranged step minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.ranged);
    assert!(facts.may_step_after_ranged_strike);

    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-during-movement-ranged-and-post-step",
        &with(
            with(
                with(
                    with(minion(), "occupiesSquareArea", json!(2)),
                    "ranged",
                    json!(true),
                ),
                "mayRangedStrikeOnceDuringBasicMovement",
                json!(true),
            ),
            "mayStepAfterRangedStrike",
            json!(true),
        ),
    )
    .expect("valid oversized combined Ranged movement minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.ranged);
    assert!(facts.may_ranged_strike_once_during_basic_movement);
    assert!(facts.may_step_after_ranged_strike);
}

#[test]
fn oversized_token_should_parse() {
    let definition = with(
        with(minion(), "occupiesSquareArea", json!(2)),
        "token",
        json!(true),
    );
    let CardFacts::Minion(facts) = parse_card_definition("oversized-token", &definition)
        .expect("valid oversized token minion")
    else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.token);
}

#[test]
fn oversized_start_turn_random_teleport_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-start-turn-teleport",
        &with(
            with(
                with(minion(), "occupiesSquareArea", json!(2)),
                "voidwalk",
                json!(true),
            ),
            "atStartOfControllerTurnTeleportToRandomSiteOrVoid",
            json!(true),
        ),
    )
    .expect("valid oversized start-turn random teleport minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.voidwalk);
    assert!(facts.at_start_of_controller_turn_teleport_to_random_site_or_void);
}

#[test]
fn oversized_wrap_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-wrap",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "connectsTopBottom",
            json!(true),
        ),
    )
    .expect("valid oversized wrap minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.connects_top_bottom);
}

#[test]
fn token_genesis_draw_site_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "token-genesis-draw",
        &with(
            with(minion(), "token", json!(true)),
            "genesisDrawSite",
            json!(true),
        ),
    )
    .expect("valid token genesis minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.token);
    assert!(facts.genesis_draw_site);
}

#[test]
fn oversized_outer_column_should_parse() {
    let CardFacts::Minion(facts) = parse_card_definition(
        "oversized-outer-column",
        &with(
            with(minion(), "occupiesSquareArea", json!(2)),
            "mustBeCastToOuterColumn",
            json!(true),
        ),
    )
    .expect("valid oversized outer-column minion") else {
        panic!("expected minion facts");
    };
    assert!(facts.occupies_square_area_two);
    assert!(facts.must_be_cast_to_outer_column);
}

#[test]
fn magic_programs_reject_source_relative_queries_in_every_position() {
    let query = |exclude: bool| {
        json!({
            "area": {"realm": {"region": null}},
            "kind": "minion",
            "controller": "enemy",
            "excludeSource": exclude,
        })
    };
    let programs = |exclude: bool| {
        [
            json!({"effects": [{
                "op": "damage",
                "amount": {"count": query(exclude)},
                "recipients": {"query": query(false)},
            }]}),
            json!({"effects": [
                {"op": "if", "condition": {"exists": {"query": query(exclude), "atLeast": 1}}, "then": 1},
                {"op": "draw-card"},
            ]}),
            json!({"effects": [
                {"op": "bind-unit-set", "id": 1, "query": query(exclude)},
                {"op": "untap", "recipients": {"bound": 1}},
            ]}),
        ]
    };
    for program in programs(false) {
        parse_card_definition("magic", &spell("magic", ("effectProgram", program.clone())))
            .unwrap_or_else(|error| panic!("{program}: {error:?}"));
    }
    for program in programs(true) {
        let error =
            parse_card_definition("magic", &spell("magic", ("effectProgram", program.clone())))
                .expect_err("Magic has no realm source to exclude");
        assert!(
            format!("{error:?}").contains("excludeSource"),
            "{program}: {error:?}"
        );
    }
    let bearer = json!({"effects": [{"op": "untap", "recipients": "bearer"}]});
    let error = parse_card_definition("magic", &spell("magic", ("effectProgram", bearer)))
        .expect_err("Magic is not carried");
    assert!(format!("{error:?}").contains("bearer"), "{error:?}");
}

#[test]
fn near_source_site_counts_need_a_realm_source() {
    let program = json!({"effects": [{
        "op": "lose-life",
        "who": "each",
        "amount": {"sites": {"area": "near-source", "controller": "allied"}},
    }]});
    let error = parse_card_definition("magic", &spell("magic", ("effectProgram", program.clone())))
        .expect_err("Magic has no footprint");
    assert!(format!("{error:?}").contains("near-source"), "{error:?}");
    let mut genesis = minion();
    genesis["genesisProgram"] = program;
    parse_card_definition("minion", &genesis).expect("a minion has a footprint");
}

#[test]
fn adjacent_token_summons_need_a_realm_source() {
    let program = json!({"effects": [{
        "op": "summon-token", "token": "syn:token", "count": 1,
        "destination": "each-adjacent-to-source", "controller": "opponent",
    }]});
    let error = parse_card_definition("magic", &spell("magic", ("effectProgram", program.clone())))
        .expect_err("Magic has no footprint");
    assert!(
        format!("{error:?}").contains("each-adjacent-to-source"),
        "{error:?}"
    );
    let mut genesis = minion();
    genesis["genesisProgram"] = program;
    parse_card_definition("minion", &genesis).expect("a minion has a footprint");
}

#[test]
fn static_programs_load_on_minions_and_do_not_mix_with_the_facts_they_replace() {
    let program = json!({"effects": [{
        "op": "mod-power", "amount": 1,
        "recipients": {"area": "source", "relation": "nearby", "controller": "allied",
            "excludeSource": true},
    }]});
    let mut authored = minion();
    authored["staticProgram"] = program.clone();
    parse_card_definition("minion", &authored).expect("a minion can carry continuous effects");
    for legacy in [
        "otherNearbyAlliesPowerBonus",
        "otherControlledMortalsPowerBonus",
    ] {
        let mut mixed = authored.clone();
        mixed[legacy] = json!(1);
        let error = parse_card_definition("minion", &mixed).expect_err("one representation");
        assert!(format!("{error:?}").contains("staticProgram"), "{error:?}");
    }
    let mut unreadable = minion();
    unreadable["staticProgram"] = json!({"effects": [{
        "op": "mod-power", "amount": 1, "recipients": {"area": "location"},
    }]});
    parse_card_definition("minion", &unreadable).expect_err("no declared location");
    parse_card_definition("magic", &spell("magic", ("staticProgram", program)))
        .expect_err("Magic is never in the realm");
}

#[test]
fn genesis_programs_reject_bearer_recipients() {
    let mut carried = minion();
    carried["genesisProgram"] = json!({"effects": [{"op": "untap", "recipients": "bearer"}]});
    let error = parse_card_definition("minion", &carried).expect_err("a minion is not carried");
    assert!(format!("{error:?}").contains("bearer"), "{error:?}");
    let mut plain = minion();
    plain["genesisProgram"] = json!({"effects": [{"op": "draw-card"}]});
    parse_card_definition("minion", &plain).expect("an ordinary Genesis program loads");
}
