use std::collections::BTreeMap;
use std::error::Error;
use std::io::{self, Read, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sorcery_engine::batch::{
    BatchJob, DeterministicGameReport, GameBatchResult, MAX_BATCH_BYTES, MAX_BATCH_JOBS,
    MAX_BATCH_WORKERS, default_batch_workers, run_game_batch, run_game_batch_to_dir,
};
use sorcery_engine::canonical::{
    IdentityHash, canonical_json, identity_hash, parse_json_without_duplicate_keys,
};
use sorcery_engine::deck::{
    CandidateDeck, CardCatalogEntry, CardCount, CardType, DeckValidation, FormatContext,
    OfficialCardMapping, Rarity, validate_deck,
};
use sorcery_engine::game::recompose_manifest_json;
use sorcery_engine::game_record::{
    record_synthetic_demo, replay_artifact_steps, replay_game_artifacts, write_game_artifacts,
};
use sorcery_engine::gauntlet::{
    GauntletOrientation, GauntletPair, GauntletReport, run_gauntlet, run_gauntlet_to_dir,
};
use sorcery_engine::policy::{
    DRAW_SITE_POLICY_BEHAVIOR_VERSION, LEGACY_POLICY_BEHAVIOR_VERSION,
    MOVEMENT_PROGRESS_POLICY_BEHAVIOR_VERSION, PolicySnapshot, parse_policy_snapshot,
};
use sorcery_engine::schedule::{FailurePolicy, SeedBlock, run_synthetic_schedule};
use sorcery_engine::synthetic::synthetic_demo_manifest_json;

const SYNTHETIC_DECK_ID: &str =
    "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const MAX_BATCH_JSON_BYTES: usize = MAX_BATCH_BYTES * 2 + 1024 * 1024;
const MAX_EXPERIMENT_JSON_BYTES: usize = 16 * 1024 * 1024;

type CliResult<T> = Result<T, Box<dyn Error>>;

enum Command {
    Demo {
        seed: u32,
        artifacts_dir: Option<String>,
    },
    Record {
        seed: u32,
        artifacts_dir: Option<String>,
    },
    Batch {
        workers: usize,
        seeds: Vec<u32>,
        artifacts_dir: Option<String>,
    },
    BatchJson,
    ExperimentJson,
    ExperimentExample,
    Schedule {
        workers: usize,
        seeds: Vec<u32>,
        artifacts_dir: Option<String>,
    },
    Replay {
        artifacts_dir: String,
    },
    ReplaySteps {
        artifacts_dir: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BatchJsonRequest {
    schema_version: u8,
    workers: usize,
    artifacts_dir: Option<String>,
    jobs: Vec<BatchJsonJob>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExperimentJsonRequest {
    schema_version: u8,
    base_manifest: Value,
    candidate: ExperimentDeck,
    opponent: ExperimentDeck,
    seeds: Vec<u32>,
    workers: usize,
    artifacts_dir: Option<String>,
    #[serde(default = "default_experiment_policy_behavior_version")]
    policy_behavior_version: u8,
}

struct ExperimentResultContext {
    base_manifest: Value,
    seeds: Vec<u32>,
    artifacts_dir: Option<String>,
    policy_behavior_version: u8,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExperimentDeck {
    avatar: String,
    atlas: ExperimentZone,
    spellbook: ExperimentZone,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ExperimentZone {
    Expanded(Vec<String>),
    Counted(Vec<ExperimentCount>),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExperimentCount {
    card_id: String,
    copies: u32,
}

impl ExperimentZone {
    fn into_counts(self) -> CliResult<Vec<CardCount>> {
        match self {
            Self::Expanded(cards) => counted_cards(cards),
            Self::Counted(cards) => Ok(cards
                .into_iter()
                .map(|card| CardCount {
                    card_id: card.card_id,
                    copies: card.copies,
                })
                .collect()),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BatchJsonJob {
    manifest_json: String,
    north_deck_id: IdentityHash,
    north_policy: Value,
    south_deck_id: IdentityHash,
    south_policy: Value,
}

struct ValidatedBatchJsonJob {
    manifest_json: String,
    north_deck_id: IdentityHash,
    north_policy: PolicySnapshot,
    south_deck_id: IdentityHash,
    south_policy: PolicySnapshot,
}

#[derive(Deserialize)]
struct ManifestDeckEnvelope {
    cards: BTreeMap<String, ManifestCard>,
    decks: ManifestDecks,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManifestCard {
    card_type: CardType,
    rarity: Option<Rarity>,
    token: Option<bool>,
}

#[derive(Deserialize)]
struct ManifestDecks {
    north: ManifestDeck,
    south: ManifestDeck,
}

#[derive(Deserialize)]
struct ManifestDeck {
    atlas: Vec<String>,
    avatar: String,
    #[serde(default)]
    collection: Option<Vec<String>>,
    spellbook: Vec<String>,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(2);
    }
}

fn run() -> CliResult<()> {
    match parse_args(std::env::args().skip(1))? {
        Command::Demo {
            seed,
            artifacts_dir,
        } => {
            if let Some(dir) = artifacts_dir {
                let record = record_synthetic_demo(seed)?;
                write_game_artifacts(Path::new(&dir), &record)?;
                write_canonical_json(&compact_report(&record))
            } else {
                let mut results = run_synthetic_batch(&[seed], 1, None)?;
                let report = results
                    .pop()
                    .ok_or_else(|| io::Error::other("demo produced no result"))?
                    .report;
                write_canonical_json(&report)
            }
        }
        Command::Record {
            seed,
            artifacts_dir,
        } => {
            let record = record_synthetic_demo(seed)?;
            if let Some(dir) = artifacts_dir {
                write_game_artifacts(Path::new(&dir), &record)?;
            }
            write_canonical_json(&record)
        }
        Command::Batch {
            workers,
            seeds,
            artifacts_dir,
        } => write_canonical_json(&run_synthetic_batch(
            &seeds,
            workers,
            artifacts_dir.as_deref(),
        )?),
        Command::BatchJson => {
            let input = read_batch_json_stdin()?;
            write_canonical_json(&run_batch_json(&input)?)
        }
        Command::ExperimentJson => {
            let input = read_json_stdin(MAX_EXPERIMENT_JSON_BYTES)?;
            write_canonical_json(&run_experiment_json(&input)?)
        }
        Command::ExperimentExample => write_canonical_json(&experiment_example()?),
        Command::Schedule {
            workers,
            seeds,
            artifacts_dir,
        } => write_canonical_json(&run_synthetic_schedule(
            &[SeedBlock {
                id: "cli",
                seeds: &seeds,
                weight: 1,
                max_pairs: seeds.len(),
            }],
            seeds.len(),
            workers,
            FailurePolicy::Abort,
            artifacts_dir.as_deref().map(Path::new),
        )?),
        Command::Replay { artifacts_dir } => {
            write_canonical_json(&replay_game_artifacts(Path::new(&artifacts_dir))?)
        }
        Command::ReplaySteps { artifacts_dir } => {
            write_canonical_json(&replay_artifact_steps(Path::new(&artifacts_dir))?)
        }
    }
}

fn parse_args(args: impl Iterator<Item = String>) -> CliResult<Command> {
    let mut args = args;
    match args.next().as_deref() {
        Some("demo") => {
            let seed = args.next().map_or(Ok(1), |value| parse_seed(&value))?;
            let artifacts_dir = args.next();
            if args.next().is_some() {
                return Err(io::Error::other("usage: sorcery-engine demo [seed] [dir]").into());
            }
            Ok(Command::Demo {
                seed,
                artifacts_dir,
            })
        }
        Some("record") => {
            let seed = args.next().map_or(Ok(1), |value| parse_seed(&value))?;
            let artifacts_dir = args.next();
            if args.next().is_some() {
                return Err(io::Error::other("usage: sorcery-engine record [seed] [dir]").into());
            }
            Ok(Command::Record {
                seed,
                artifacts_dir,
            })
        }
        Some("batch") => parse_batch_args(args),
        Some("schedule") => parse_schedule_args(args),
        Some("replay") => {
            let artifacts_dir = args
                .next()
                .ok_or_else(|| io::Error::other("usage: sorcery-engine replay dir"))?;
            if args.next().is_some() {
                return Err(io::Error::other("usage: sorcery-engine replay dir").into());
            }
            Ok(Command::Replay { artifacts_dir })
        }
        Some("replay-steps") => {
            let artifacts_dir = args
                .next()
                .ok_or_else(|| io::Error::other("usage: sorcery-engine replay-steps dir"))?;
            if args.next().is_some() {
                return Err(io::Error::other("usage: sorcery-engine replay-steps dir").into());
            }
            Ok(Command::ReplaySteps { artifacts_dir })
        }
        Some("batch-json") => {
            if args.next().is_some() {
                return Err(io::Error::other("usage: sorcery-engine batch-json").into());
            }
            Ok(Command::BatchJson)
        }
        Some("experiment-json") => {
            if args.next().is_some() {
                return Err(io::Error::other("usage: sorcery-engine experiment-json < request.json").into());
            }
            Ok(Command::ExperimentJson)
        }
        Some("experiment-example") => {
            if args.next().is_some() {
                return Err(io::Error::other("usage: sorcery-engine experiment-example").into());
            }
            Ok(Command::ExperimentExample)
        }
        _ => Err(io::Error::other(
            "usage: sorcery-engine demo [seed] [dir] | record [seed] [dir] | batch [--out dir] [workers] [seeds...] | schedule [--out dir] [workers] [seeds...] | replay dir | replay-steps dir | batch-json | experiment-example | experiment-json",
        )
        .into()),
    }
}

fn read_batch_json_stdin() -> CliResult<Vec<u8>> {
    read_json_stdin(MAX_BATCH_JSON_BYTES)
}

fn read_json_stdin(max_bytes: usize) -> CliResult<Vec<u8>> {
    let mut input = Vec::new();
    io::stdin()
        .lock()
        .take(u64::try_from(max_bytes)? + 1)
        .read_to_end(&mut input)?;
    if input.len() > max_bytes {
        return Err(io::Error::other(format!("JSON input exceeds {max_bytes} bytes")).into());
    }
    Ok(input)
}

fn validate_batch_json_size(bytes: usize) -> CliResult<()> {
    if bytes > MAX_BATCH_JSON_BYTES {
        return Err(io::Error::other("batch-json input exceeds 129 MiB").into());
    }
    Ok(())
}

fn run_batch_json(input: &[u8]) -> CliResult<Vec<GameBatchResult>> {
    validate_batch_json_size(input.len())?;
    let text = std::str::from_utf8(input)?;
    let value = parse_json_without_duplicate_keys(text)?;
    let request: BatchJsonRequest = serde_json::from_value(value)?;
    if request.schema_version != 1 {
        return Err(io::Error::other("batch-json schemaVersion must be 1").into());
    }
    if !(1..=MAX_BATCH_WORKERS).contains(&request.workers) {
        return Err(io::Error::other("batch-json workers must be 1-64").into());
    }
    if request.jobs.is_empty() || request.jobs.len() > MAX_BATCH_JOBS {
        return Err(io::Error::other("batch-json must contain 1-256 jobs").into());
    }
    let artifacts_dir = request.artifacts_dir;
    let workers = request.workers;
    let validated = request
        .jobs
        .into_iter()
        .map(|job| {
            let (north_manifest_deck_id, south_manifest_deck_id) =
                manifest_deck_ids(&job.manifest_json)?;
            if job.north_deck_id != north_manifest_deck_id
                || job.south_deck_id != south_manifest_deck_id
            {
                return Err(io::Error::other(
                    "batch-json deck IDs do not match manifest deck composition",
                )
                .into());
            }
            Ok(ValidatedBatchJsonJob {
                manifest_json: job.manifest_json,
                north_deck_id: job.north_deck_id,
                north_policy: parse_policy_snapshot(&canonical_json(&job.north_policy)?)?,
                south_deck_id: job.south_deck_id,
                south_policy: parse_policy_snapshot(&canonical_json(&job.south_policy)?)?,
            })
        })
        .collect::<CliResult<Vec<_>>>()?;
    let jobs = validated
        .iter()
        .map(|job| BatchJob {
            manifest_json: &job.manifest_json,
            north_deck_id: &job.north_deck_id,
            north_policy: &job.north_policy,
            south_deck_id: &job.south_deck_id,
            south_policy: &job.south_policy,
        })
        .collect::<Vec<_>>();
    if let Some(dir) = artifacts_dir {
        Ok(run_game_batch_to_dir(&jobs, workers, Path::new(&dir))?)
    } else {
        Ok(run_game_batch(&jobs, workers)?)
    }
}

fn experiment_example() -> CliResult<Value> {
    let base_manifest: Value = serde_json::from_str(&synthetic_demo_manifest_json(1)?)?;
    let manifest: ManifestDeckEnvelope = serde_json::from_value(base_manifest.clone())?;
    let deck_value = |deck: ManifestDeck| -> CliResult<Value> {
        Ok(json!({
            "avatar": deck.avatar,
            "atlas": counted_cards(deck.atlas)?,
            "spellbook": counted_cards(deck.spellbook)?,
        }))
    };
    Ok(json!({
        "schemaVersion": 1,
        "baseManifest": base_manifest,
        "candidate": deck_value(manifest.decks.north)?,
        "opponent": deck_value(manifest.decks.south)?,
        "seeds": [1, 2],
        "workers": 1,
    }))
}

fn experiment_deck(
    deck: ExperimentDeck,
    catalog: &[CardCatalogEntry],
) -> CliResult<DeckValidation> {
    let validation = validate_deck(
        CandidateDeck {
            avatar: deck.avatar,
            atlas: deck.atlas.into_counts()?,
            spellbook: deck.spellbook.into_counts()?,
        },
        catalog,
        FormatContext::constructed(),
    )?;
    if !validation.engine_supported() {
        return Err(io::Error::other(format!(
            "experiment deck cannot be instantiated: {:?}",
            validation.diagnostics()
        ))
        .into());
    }
    Ok(validation)
}

fn expanded_deck(validation: &DeckValidation) -> Value {
    let deck = validation.deck();
    let expand = |cards: &[CardCount]| {
        cards
            .iter()
            .flat_map(|card| std::iter::repeat_n(card.card_id.clone(), card.copies as usize))
            .collect::<Vec<_>>()
    };
    json!({
        "avatar": deck.avatar,
        "atlas": expand(&deck.atlas),
        "spellbook": expand(&deck.spellbook),
    })
}

fn experiment_deck_report(validation: &DeckValidation, policy: &PolicySnapshot) -> Value {
    json!({
        "deck": validation.deck(),
        "deckId": validation.deck_id(),
        "formatLegal": validation.format_legal(),
        "engineSupported": validation.engine_supported(),
        "rankedEligible": false,
        "policyId": policy.policy_id(),
        "diagnostics": validation.diagnostics().iter().map(|diagnostic| {
            format!("{diagnostic:?}")
        }).collect::<Vec<_>>(),
    })
}

fn parse_experiment_json(input: &[u8]) -> CliResult<ExperimentJsonRequest> {
    if input.len() > MAX_EXPERIMENT_JSON_BYTES {
        return Err(io::Error::other("experiment-json input exceeds 16 MiB").into());
    }
    let request: ExperimentJsonRequest = serde_json::from_value(
        parse_json_without_duplicate_keys(std::str::from_utf8(input)?)?,
    )?;
    if request.schema_version != 1 {
        return Err(io::Error::other("experiment-json schemaVersion must be 1").into());
    }
    if !(1..=MAX_BATCH_WORKERS).contains(&request.workers) {
        return Err(io::Error::other("experiment-json workers must be 1-64").into());
    }
    if request.seeds.is_empty() || request.seeds.len() > MAX_BATCH_JOBS / 2 {
        return Err(io::Error::other("experiment-json requires 1-128 seeds").into());
    }
    if !(LEGACY_POLICY_BEHAVIOR_VERSION..=MOVEMENT_PROGRESS_POLICY_BEHAVIOR_VERSION)
        .contains(&request.policy_behavior_version)
    {
        return Err(io::Error::other(
            "experiment-json policyBehaviorVersion must be an integer from 1 through 3",
        )
        .into());
    }
    // Private manifests contain source-derived facts; this convenience command never
    // persists them. The private authority workflow owns publication-safe artifact paths.
    if request.artifacts_dir.is_some() && request.base_manifest["authority"]["mode"] != "synthetic"
    {
        return Err(io::Error::other(
            "experiment-json artifactsDir is supported only for synthetic manifests",
        )
        .into());
    }
    Ok(request)
}

fn experiment_manifests(
    base_manifest_json: &str,
    candidate: &DeckValidation,
    opponent: &DeckValidation,
    seeds: &[u32],
) -> CliResult<Vec<[String; 2]>> {
    let candidate_deck = expanded_deck(candidate);
    let opponent_deck = expanded_deck(opponent);
    let mut manifests = Vec::with_capacity(seeds.len());
    let mut total_bytes = 0;
    for &seed in seeds {
        let pair = [
            recompose_manifest_json(
                base_manifest_json,
                &json!({
                    "north": candidate_deck, "south": opponent_deck,
                }),
                seed,
            )?,
            recompose_manifest_json(
                base_manifest_json,
                &json!({
                    "north": opponent_deck, "south": candidate_deck,
                }),
                seed,
            )?,
        ];
        total_bytes += pair.iter().map(String::len).sum::<usize>();
        if total_bytes > MAX_BATCH_BYTES {
            return Err(io::Error::other("experiment manifests exceed 64 MiB").into());
        }
        manifests.push(pair);
    }
    Ok(manifests)
}

fn run_experiment_json(input: &[u8]) -> CliResult<Value> {
    let request = parse_experiment_json(input)?;
    let result_context = ExperimentResultContext {
        base_manifest: request.base_manifest.clone(),
        seeds: request.seeds.clone(),
        artifacts_dir: request.artifacts_dir.clone(),
        policy_behavior_version: request.policy_behavior_version,
    };
    let base_manifest_json = canonical_json(&request.base_manifest)?;
    let manifest: ManifestDeckEnvelope = serde_json::from_value(request.base_manifest.clone())?;
    let catalog = manifest_catalog(manifest.cards);
    let candidate = experiment_deck(request.candidate, &catalog)?;
    let opponent = experiment_deck(request.opponent, &catalog)?;
    if candidate.deck_id() == opponent.deck_id() {
        return Err(
            io::Error::other("experiment-json requires two distinct deck compositions").into(),
        );
    }
    let manifests =
        experiment_manifests(&base_manifest_json, &candidate, &opponent, &request.seeds)?;
    let candidate_policy = policy_for_deck_with_behavior(
        &manifests[0][0],
        candidate.deck_id().as_str(),
        request.policy_behavior_version,
    )?;
    let opponent_policy = policy_for_deck_with_behavior(
        &manifests[0][0],
        opponent.deck_id().as_str(),
        request.policy_behavior_version,
    )?;
    let pairs = manifests
        .iter()
        .zip(&request.seeds)
        .map(|(pair, &seed)| GauntletPair {
            seed,
            orientations: [
                (
                    &pair[0],
                    &candidate,
                    &candidate_policy,
                    &opponent,
                    &opponent_policy,
                ),
                (
                    &pair[1],
                    &opponent,
                    &opponent_policy,
                    &candidate,
                    &candidate_policy,
                ),
            ]
            .map(
                |(manifest_json, north, north_policy, south, south_policy)| GauntletOrientation {
                    job: BatchJob {
                        manifest_json,
                        north_deck_id: north.deck_id(),
                        north_policy,
                        south_deck_id: south.deck_id(),
                        south_policy,
                    },
                    north_deck_id: north.deck_id().as_str(),
                    south_deck_id: south.deck_id().as_str(),
                },
            ),
        })
        .collect::<Vec<_>>();
    let report = if let Some(dir) = &request.artifacts_dir {
        run_gauntlet_to_dir(&pairs, request.workers, Path::new(dir), 0)?
    } else {
        run_gauntlet(&pairs, request.workers)?
    };
    finalize_experiment_result(
        result_context,
        &candidate,
        &opponent,
        &candidate_policy,
        &opponent_policy,
        report,
    )
}

fn finalize_experiment_result(
    context: ExperimentResultContext,
    candidate: &DeckValidation,
    opponent: &DeckValidation,
    candidate_policy: &PolicySnapshot,
    opponent_policy: &PolicySnapshot,
    report: GauntletReport,
) -> CliResult<Value> {
    let total_turns: u64 = report
        .games
        .iter()
        .map(|game| game.result.report.turn_count)
        .sum();
    let all_replay_verified = report
        .games
        .iter()
        .all(|game| game.result.report.replay_verified);
    let mut result = serde_json::to_value(report)?;
    result
        .as_object_mut()
        .ok_or_else(|| io::Error::other("invalid gauntlet report"))?
        .remove("averageTurns");
    result["schemaVersion"] = json!(1);
    let mut experiment_identity = json!({
        "schemaVersion": 1,
        "baseManifestId": context.base_manifest["manifestId"],
        "candidateDeckId": candidate.deck_id(),
        "opponentDeckId": opponent.deck_id(),
        "candidatePolicyId": candidate_policy.policy_id(),
        "opponentPolicyId": opponent_policy.policy_id(),
        "seeds": context.seeds,
    });
    if context.policy_behavior_version != DRAW_SITE_POLICY_BEHAVIOR_VERSION {
        experiment_identity["policyBehaviorVersion"] = json!(context.policy_behavior_version);
        result["policyBehaviorVersion"] = json!(context.policy_behavior_version);
    }
    result["experimentId"] = json!(identity_hash(&experiment_identity)?);
    result["candidate"] = experiment_deck_report(candidate, candidate_policy);
    result["opponent"] = experiment_deck_report(opponent, opponent_policy);
    result["totalTurns"] = json!(total_turns);
    result["allReplayVerified"] = json!(all_replay_verified);
    result["ranked"] = json!(false);
    result["limitations"] = json!([
        "Experimental comparison under the deterministic baseline policy; results are unranked.",
        "Manifest facts are not independently authority-verified. Rarity and copy limits are unavailable.",
        "Engine support is checked independently from Constructed deck legality."
    ]);
    if let Some(dir) = context.artifacts_dir {
        result["artifactsDir"] = json!(dir);
    }
    Ok(result)
}

fn parse_batch_args(args: impl Iterator<Item = String>) -> CliResult<Command> {
    let mut artifacts_dir = None;
    let mut rest = Vec::new();
    let mut args = args;
    while let Some(arg) = args.next() {
        if arg == "--out" {
            let dir = args
                .next()
                .ok_or_else(|| io::Error::other("usage: sorcery-engine batch --out dir"))?;
            artifacts_dir = Some(dir);
            continue;
        }
        rest.push(arg);
    }
    let mut rest = rest.into_iter();
    let workers = rest.next().map_or_else(
        || Ok(default_batch_workers()),
        |value| parse_workers(&value),
    )?;
    let mut seeds = rest
        .map(|value| parse_seed(&value))
        .collect::<Result<Vec<_>, _>>()?;
    if seeds.is_empty() {
        seeds.push(1);
    }
    if seeds.len() > MAX_BATCH_JOBS {
        return Err(io::Error::other("batch must contain 1-256 seeds").into());
    }
    Ok(Command::Batch {
        workers,
        seeds,
        artifacts_dir,
    })
}

fn parse_schedule_args(args: impl Iterator<Item = String>) -> CliResult<Command> {
    let mut artifacts_dir = None;
    let mut rest = Vec::new();
    let mut args = args;
    while let Some(arg) = args.next() {
        if arg == "--out" {
            let dir = args
                .next()
                .ok_or_else(|| io::Error::other("usage: sorcery-engine schedule --out dir"))?;
            artifacts_dir = Some(dir);
            continue;
        }
        rest.push(arg);
    }
    let mut rest = rest.into_iter();
    let workers = rest.next().map_or_else(
        || Ok(default_batch_workers()),
        |value| parse_workers(&value),
    )?;
    let mut seeds = rest
        .map(|value| parse_seed(&value))
        .collect::<Result<Vec<_>, _>>()?;
    if seeds.is_empty() {
        seeds.push(1);
    }
    if seeds.len() > MAX_BATCH_JOBS / 2 {
        return Err(io::Error::other("schedule must contain 1-128 seeds").into());
    }
    Ok(Command::Schedule {
        workers,
        seeds,
        artifacts_dir,
    })
}

fn compact_report(record: &sorcery_engine::game_record::GameRecord) -> DeterministicGameReport {
    DeterministicGameReport {
        accepted_action_count: record.accepted_action_count,
        classification: record.classification,
        final_state_hash: record.final_state_hash.clone(),
        fight_count: record.fight_count,
        replay_verified: record.replay_verified,
        terminal: record.terminal,
        transcript_hash: record.transcript_hash.clone(),
        turn_count: record.turn_count,
    }
}

fn manifest_deck_ids(manifest_json: &str) -> CliResult<(IdentityHash, IdentityHash)> {
    let manifest: ManifestDeckEnvelope = serde_json::from_str(manifest_json)?;
    let catalog = manifest_catalog(manifest.cards);
    let north = manifest_deck_id(manifest.decks.north, &catalog)?;
    let south = manifest_deck_id(manifest.decks.south, &catalog)?;
    Ok((north, south))
}

fn manifest_catalog(cards: BTreeMap<String, ManifestCard>) -> Vec<CardCatalogEntry> {
    cards
        .into_iter()
        .map(|(stable_id, card)| CardCatalogEntry {
            stable_id,
            card_type: card.card_type,
            rarity: card.rarity,
            engine_supported: true,
            official_mapping: OfficialCardMapping::Unavailable,
            token: card.token.unwrap_or(false),
        })
        .collect()
}

fn manifest_deck_id(deck: ManifestDeck, catalog: &[CardCatalogEntry]) -> CliResult<IdentityHash> {
    let collection = deck.collection.map(counted_cards).transpose()?;
    let validation = validate_deck(
        CandidateDeck {
            avatar: deck.avatar,
            atlas: counted_cards(deck.atlas)?,
            spellbook: counted_cards(deck.spellbook)?,
        },
        catalog,
        FormatContext::constructed(),
    )?;
    let Some(collection) = collection else {
        return Ok(validation.deck_id().clone());
    };
    // A collection is part of what the deck is, though it is in neither library.
    let mut deck = serde_json::to_value(validation.deck())?;
    deck["collection"] = serde_json::to_value(collection)?;
    Ok(identity_hash(&json!({
        "deck": deck,
        "formatId": FormatContext::constructed().stable_id(),
    }))?)
}

fn counted_cards(card_ids: Vec<String>) -> CliResult<Vec<CardCount>> {
    let mut counts = BTreeMap::<String, u32>::new();
    for card_id in card_ids {
        let copies = counts.entry(card_id).or_default();
        *copies = copies
            .checked_add(1)
            .ok_or_else(|| io::Error::other("manifest deck copy count overflowed"))?;
    }
    Ok(counts
        .into_iter()
        .map(|(card_id, copies)| CardCount { card_id, copies })
        .collect())
}

fn parse_seed(value: &str) -> CliResult<u32> {
    value
        .parse()
        .map_err(|_| io::Error::other("seed must be an unsigned 32-bit integer").into())
}

fn parse_workers(value: &str) -> CliResult<usize> {
    let workers = value
        .parse::<usize>()
        .map_err(|_| io::Error::other("workers must be an integer from 1 through 64"))?;
    if !(1..=MAX_BATCH_WORKERS).contains(&workers) {
        return Err(io::Error::other("workers must be an integer from 1 through 64").into());
    }
    Ok(workers)
}

fn run_synthetic_batch(
    seeds: &[u32],
    workers: usize,
    artifacts_dir: Option<&str>,
) -> CliResult<Vec<GameBatchResult>> {
    let manifests = seeds
        .iter()
        .map(|&seed| synthetic_demo_manifest_json(seed))
        .collect::<Result<Vec<_>, _>>()?;
    let policy = baseline_policy(&manifests[0])?;
    let jobs = manifests
        .iter()
        .map(|manifest_json| BatchJob {
            manifest_json,
            north_deck_id: policy.deck_id(),
            north_policy: &policy,
            south_deck_id: policy.deck_id(),
            south_policy: &policy,
        })
        .collect::<Vec<_>>();
    if let Some(dir) = artifacts_dir {
        Ok(run_game_batch_to_dir(&jobs, workers, Path::new(dir))?)
    } else {
        Ok(run_game_batch(&jobs, workers)?)
    }
}

fn baseline_policy(manifest_json: &str) -> CliResult<PolicySnapshot> {
    policy_for_deck_with_behavior(
        manifest_json,
        SYNTHETIC_DECK_ID,
        LEGACY_POLICY_BEHAVIOR_VERSION,
    )
}

#[cfg(test)]
fn policy_for_deck(manifest_json: &str, deck_id: &str) -> CliResult<PolicySnapshot> {
    policy_for_deck_with_behavior(manifest_json, deck_id, DRAW_SITE_POLICY_BEHAVIOR_VERSION)
}

fn default_experiment_policy_behavior_version() -> u8 {
    DRAW_SITE_POLICY_BEHAVIOR_VERSION
}

fn policy_for_deck_with_behavior(
    manifest_json: &str,
    deck_id: &str,
    policy_behavior_version: u8,
) -> CliResult<PolicySnapshot> {
    let manifest: Value = serde_json::from_str(manifest_json)?;
    let mut body = json!({
        "authorityHash": manifest["authority"]["contentHash"],
        "deckId": deck_id,
        "engineVersion": manifest["engineVersion"],
        "generation": 0,
        "observationVersion": "seat-observation-v1",
        "schemaVersion": 1,
        "selector": {
            "atlasReserve": 3,
            "featurePriority": [
                "keep-mulligan", "play-site", "summon-minion", "preferred-draw",
                "powered-movement", "beneficial-tactic", "move-toward-enemy",
                "end-turn", "canonical-fallback"
            ]
        },
        "tieBreak": "canonical-action-order-v1"
    });
    if policy_behavior_version != LEGACY_POLICY_BEHAVIOR_VERSION {
        body["policyBehaviorVersion"] = json!(policy_behavior_version);
    }
    body["policyId"] = json!(identity_hash(&body)?);
    Ok(parse_policy_snapshot(&canonical_json(&body)?)?)
}

fn write_canonical_json(value: &impl Serialize) -> CliResult<()> {
    let output = canonical_json(&serde_json::to_value(value)?)?;
    let stdout = io::stdout();
    let mut stdout = stdout.lock();
    writeln!(stdout, "{output}")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;
    use sorcery_engine::canonical::canonical_json;
    use sorcery_engine::synthetic::synthetic_demo_manifest_json;

    use super::{
        Command, MAX_BATCH_JSON_BYTES, ManifestCard, manifest_catalog, manifest_deck_ids,
        parse_args, policy_for_deck, run_batch_json, validate_batch_json_size,
    };

    #[test]
    fn manifest_catalog_preserves_optional_rarity_without_official_mapping() {
        let mut cards = BTreeMap::new();
        cards.insert(
            "lance".to_owned(),
            ManifestCard {
                card_type: sorcery_engine::deck::CardType::Artifact,
                rarity: Some(sorcery_engine::deck::Rarity::Ordinary),
                token: Some(true),
            },
        );
        cards.insert(
            "legacy".to_owned(),
            ManifestCard {
                card_type: sorcery_engine::deck::CardType::Artifact,
                rarity: None,
                token: None,
            },
        );

        let catalog = manifest_catalog(cards);
        let legacy = catalog
            .iter()
            .find(|card| card.stable_id == "legacy")
            .expect("legacy card");
        let lance = catalog
            .iter()
            .find(|card| card.stable_id == "lance")
            .expect("lance card");
        assert_eq!(legacy.rarity, None);
        assert_eq!(
            legacy.official_mapping,
            sorcery_engine::deck::OfficialCardMapping::Unavailable
        );
        assert_eq!(lance.rarity, Some(sorcery_engine::deck::Rarity::Ordinary));
        assert_eq!(
            lance.official_mapping,
            sorcery_engine::deck::OfficialCardMapping::Unavailable
        );
    }

    #[test]
    fn parse_args_should_require_replay_dir() {
        let command = parse_args(["replay".to_owned(), "games/31".to_owned()].into_iter())
            .expect("valid replay");
        let Command::Replay { artifacts_dir } = command else {
            panic!("expected replay command");
        };
        assert_eq!(artifacts_dir, "games/31");
        assert!(parse_args(["replay".to_owned()].into_iter()).is_err());
    }

    #[test]
    fn parse_args_should_require_replay_steps_dir() {
        let command = parse_args(["replay-steps".to_owned(), "games/31".to_owned()].into_iter())
            .expect("valid replay-steps");
        let Command::ReplaySteps { artifacts_dir } = command else {
            panic!("expected replay-steps command");
        };
        assert_eq!(artifacts_dir, "games/31");
        assert!(parse_args(["replay-steps".to_owned()].into_iter()).is_err());
    }

    #[test]
    fn parse_args_should_default_record_seed() {
        let command = parse_args(["record".to_owned()].into_iter()).expect("valid record");
        let Command::Record {
            seed,
            artifacts_dir,
        } = command
        else {
            panic!("expected record command");
        };

        assert_eq!((seed, artifacts_dir), (1, None));
    }

    #[test]
    fn parse_args_should_default_schedule_seed() {
        let command = parse_args(["schedule".to_owned()].into_iter()).expect("valid schedule");
        let Command::Schedule {
            seeds,
            workers,
            artifacts_dir,
        } = command
        else {
            panic!("expected schedule command");
        };

        assert_eq!(
            (seeds, (1..=64).contains(&workers), artifacts_dir),
            (vec![1], true, None)
        );
    }

    #[test]
    fn parse_args_should_take_demo_and_batch_artifact_dirs() {
        let demo =
            parse_args(["demo".to_owned(), "31".to_owned(), "games/31".to_owned()].into_iter())
                .expect("valid demo");
        let Command::Demo {
            seed,
            artifacts_dir,
        } = demo
        else {
            panic!("expected demo command");
        };
        assert_eq!((seed, artifacts_dir.as_deref()), (31, Some("games/31")));

        let batch = parse_args(
            [
                "batch".to_owned(),
                "--out".to_owned(),
                "games".to_owned(),
                "2".to_owned(),
                "31".to_owned(),
            ]
            .into_iter(),
        )
        .expect("valid batch");
        let Command::Batch {
            seeds,
            workers,
            artifacts_dir,
        } = batch
        else {
            panic!("expected batch command");
        };
        assert_eq!(
            (workers, seeds, artifacts_dir.as_deref()),
            (2, vec![31], Some("games"))
        );

        let schedule = parse_args(
            [
                "schedule".to_owned(),
                "--out".to_owned(),
                "games".to_owned(),
                "2".to_owned(),
                "31".to_owned(),
            ]
            .into_iter(),
        )
        .expect("valid schedule");
        let Command::Schedule {
            seeds,
            workers,
            artifacts_dir,
        } = schedule
        else {
            panic!("expected schedule command");
        };
        assert_eq!(
            (workers, seeds, artifacts_dir.as_deref()),
            (2, vec![31], Some("games"))
        );
    }

    #[test]
    fn parse_args_should_apply_batch_defaults() {
        let command = parse_args(["batch".to_owned()].into_iter()).expect("valid defaults");
        let Command::Batch {
            seeds,
            workers,
            artifacts_dir,
        } = command
        else {
            panic!("expected batch command");
        };

        assert_eq!(
            (seeds, (1..=64).contains(&workers), artifacts_dir),
            (vec![1], true, None)
        );
    }

    #[test]
    fn parse_args_should_reject_out_of_range_workers() {
        let error = parse_args(["batch".to_owned(), "65".to_owned()].into_iter())
            .err()
            .expect("invalid workers");

        assert_eq!(
            error.to_string(),
            "workers must be an integer from 1 through 64"
        );
    }

    fn batch_json_request(schema_version: u8) -> Vec<u8> {
        let manifests = [
            synthetic_demo_manifest_json(31).expect("seed-31 manifest"),
            synthetic_demo_manifest_json(23).expect("seed-23 manifest"),
        ];
        serde_json::to_vec(&json!({
            "jobs": manifests.map(|manifest_json| {
                let (north_deck_id, south_deck_id) =
                    manifest_deck_ids(&manifest_json).expect("manifest deck identities");
                let north_policy =
                    policy_for_deck(&manifest_json, north_deck_id.as_str()).expect("north policy");
                let south_policy =
                    policy_for_deck(&manifest_json, south_deck_id.as_str()).expect("south policy");
                json!({
                    "manifestJson": manifest_json,
                    "northDeckId": north_deck_id,
                    "northPolicy": north_policy,
                    "southDeckId": south_deck_id,
                    "southPolicy": south_policy,
                })
            }),
            "schemaVersion": schema_version,
            "workers": 2,
        }))
        .expect("batch-json request")
    }

    #[test]
    fn batch_json_should_repeat_deterministically_and_preserve_order() {
        let request = batch_json_request(1);
        let first = run_batch_json(&request).expect("first batch");
        let second = run_batch_json(&request).expect("second batch");

        assert_eq!(first, second);
        assert_eq!(
            first
                .iter()
                .map(|result| result.job_index)
                .collect::<Vec<_>>(),
            [0, 1]
        );
        assert_eq!(
            canonical_json(&serde_json::to_value(first).expect("result JSON"))
                .expect("canonical result"),
            canonical_json(&serde_json::to_value(second).expect("result JSON"))
                .expect("canonical result")
        );
    }

    #[test]
    fn batch_json_should_reject_malformed_and_unknown_input() {
        assert!(run_batch_json(b"{").is_err());
        assert!(run_batch_json(br#"{"jobs":[],"jobs":[],"schemaVersion":1,"workers":1}"#).is_err());
        assert!(
            run_batch_json(br#"{"jobs":[],"schemaVersion":1,"unknown":true,"workers":1}"#).is_err()
        );
    }

    #[test]
    fn batch_json_should_reject_oversized_input_before_parsing() {
        assert!(validate_batch_json_size(MAX_BATCH_JSON_BYTES + 1).is_err());
    }

    #[test]
    fn batch_json_should_reject_unsupported_schema() {
        assert_eq!(
            run_batch_json(&batch_json_request(2))
                .expect_err("unsupported schema")
                .to_string(),
            "batch-json schemaVersion must be 1"
        );
    }

    #[test]
    fn batch_json_should_reject_wrong_deck_binding() {
        let request = batch_json_request(1);
        let mut value: serde_json::Value = serde_json::from_slice(&request).expect("request value");
        let south_deck_id = value["jobs"][0]["southDeckId"].clone();
        let south_policy = value["jobs"][0]["southPolicy"].clone();
        value["jobs"][0]["northDeckId"] = south_deck_id;
        value["jobs"][0]["northPolicy"] = south_policy;

        assert!(
            run_batch_json(&serde_json::to_vec(&value).expect("wrong binding request")).is_err()
        );
    }
}
