//! Authoritative request, receipt, and replay boundary.

use std::error::Error;
use std::fmt;

use serde_json::{Value, json};

use crate::canonical::{CanonicalError, IdentityHash, identity_hash};
use crate::contract::{
    ActionRequest, Attempt, LegalAction, Receipt, ReceiptInput, Rejection, RejectionCode, Seat,
    accepted_attempt, create_events, create_receipt, create_rejection, rejected_attempt,
};
use crate::counterfactual::{
    CounterfactualReport, run_counterfactual, run_counterfactual_with_workers,
};
use crate::game::{
    AppliedMove, Game, GameEndReason, GameError, GameOutcome, IssuedAction, MoveCauses, Position,
    SeatObservation,
};
use crate::novelty::{NoveltyStep, probe_novelty};
use crate::novelty_dispatch::{
    ForcedNoveltyInput, ForcedNoveltyOutput, run_novelty_from_forced_action,
};
use crate::novelty_frontier::{NoveltyFrontierSearchOutput, run_novelty_frontier_search};
use crate::novelty_rollout::{NoveltyRolloutOutput, run_novelty_rollout};
use crate::policy::{
    DRAW_SITE_POLICY_BEHAVIOR_VERSION, LEGACY_POLICY_BEHAVIOR_VERSION,
    MOVEMENT_PROGRESS_POLICY_BEHAVIOR_VERSION, PolicyError, baseline_policy_snapshot,
    improved_baseline_policy_snapshot, movement_progress_policy_snapshot,
};
use crate::simulator::SimulatorError;

/// Maximum total accepted and rejected requests in a V1 session journal.
/// At capacity the session remains readable, checkpointable, and replayable.
pub const SESSION_MAX_ATTEMPTS: usize = 1_000;

/// An accepted receipt or stable rejection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StepResult {
    /// The request changed authoritative state and produced a receipt.
    Accepted(Receipt),
    /// The request left authoritative state and transcript unchanged.
    Rejected(Rejection),
}

/// An authoritative game session and its journals.
#[derive(Clone, Debug)]
pub struct Session {
    attempts: Vec<Attempt>,
    event_count: u64,
    game: Game,
    manifest_json: String,
    state_hash: IdentityHash,
    transcript: Vec<Receipt>,
    unsupported_mechanic: Option<String>,
}

/// Session construction, hashing, or replay failed.
#[derive(Debug)]
pub enum SessionError {
    /// The game manifest or transition failed validation.
    Game(GameError),
    /// Canonical hashing failed.
    Canonical(CanonicalError),
    /// Boundary serialization failed.
    Json(serde_json::Error),
    /// A replayed action was rejected.
    ReplayRejected(RejectionCode),
    /// A replayed action produced a different receipt.
    ReplayDiverged,
    /// Request shape cannot be recorded in a V1 checkpoint.
    InvalidRequest(&'static str),
    /// The V1 request journal is full; no further steps can be recorded.
    AttemptLimitReached,
    /// A journal sequence exhausted its supported range.
    SequenceExhausted,
    /// The deterministic policy could not select a legal action.
    Policy(PolicyError),
    /// One-step novelty search could not score the current decision.
    Novelty { message: String },
}

impl fmt::Display for SessionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Game(error) => error.fmt(formatter),
            Self::Canonical(error) => error.fmt(formatter),
            Self::Json(error) => error.fmt(formatter),
            Self::ReplayRejected(code) => write!(formatter, "replay rejected action: {code:?}"),
            Self::ReplayDiverged => formatter.write_str("replay produced a different receipt"),
            Self::InvalidRequest(message) => write!(formatter, "invalid action request: {message}"),
            Self::AttemptLimitReached => write!(
                formatter,
                "session request limit of {SESSION_MAX_ATTEMPTS} reached"
            ),
            Self::SequenceExhausted => formatter.write_str("session journal sequence exhausted"),
            Self::Policy(error) => error.fmt(formatter),
            Self::Novelty { message } => formatter.write_str(message),
        }
    }
}

impl Error for SessionError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Game(error) => Some(error),
            Self::Canonical(error) => Some(error),
            Self::Json(error) => Some(error),
            Self::ReplayRejected(_)
            | Self::ReplayDiverged
            | Self::InvalidRequest(_)
            | Self::AttemptLimitReached
            | Self::SequenceExhausted
            | Self::Novelty { .. } => None,
            Self::Policy(error) => Some(error),
        }
    }
}

impl From<GameError> for SessionError {
    fn from(error: GameError) -> Self {
        Self::Game(error)
    }
}

impl From<CanonicalError> for SessionError {
    fn from(error: CanonicalError) -> Self {
        Self::Canonical(error)
    }
}

impl From<serde_json::Error> for SessionError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

impl From<PolicyError> for SessionError {
    fn from(error: PolicyError) -> Self {
        Self::Policy(error)
    }
}

impl Session {
    /// Creates a session from canonical manifest JSON.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the manifest or deterministic setup is invalid.
    pub fn new(manifest_json: &str) -> Result<Self, SessionError> {
        let game = Game::from_manifest_json(manifest_json)?;
        let state_hash = game.state_hash()?;
        Ok(Self {
            attempts: Vec::new(),
            event_count: 0,
            game,
            manifest_json: manifest_json.to_owned(),
            state_hash,
            transcript: Vec::new(),
            unsupported_mechanic: None,
        })
    }

    /// Returns the compact public policy view without hidden card identities.
    #[must_use]
    pub fn observe(&self, seat: Seat) -> SeatObservation {
        self.game.observe(seat)
    }

    /// Returns a seat-scoped UI observation with opponent hands redacted.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when derived presentation stats cannot be built.
    pub fn public_view(&self, seat: Seat) -> Result<Value, SessionError> {
        Ok(self.game.public_view(seat)?)
    }

    /// Selects one engine-issued action with the shared baseline deterministic policy.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when observation, legal actions, or policy selection fails.
    pub fn select_baseline_policy_action(&self) -> Result<LegalAction, SessionError> {
        self.select_policy_action_with_behavior(LEGACY_POLICY_BEHAVIOR_VERSION)
    }

    /// Selects one engine-issued action with an explicitly versioned policy behavior.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the behavior version, observation, legal actions, or policy
    /// selection is unsupported or invalid.
    pub fn select_policy_action_with_behavior(
        &self,
        policy_behavior_version: u8,
    ) -> Result<LegalAction, SessionError> {
        self.ensure_active()?;
        let seat = self.acting_controller();
        let observation = self.game.observe(seat);
        let actions = self.game.legal_actions()?;
        let policy = match policy_behavior_version {
            LEGACY_POLICY_BEHAVIOR_VERSION => baseline_policy_snapshot(
                self.game.rules().authority_hash(),
                self.game.rules().engine_version(),
            )?,
            DRAW_SITE_POLICY_BEHAVIOR_VERSION => improved_baseline_policy_snapshot(
                self.game.rules().authority_hash(),
                self.game.rules().engine_version(),
            )?,
            MOVEMENT_PROGRESS_POLICY_BEHAVIOR_VERSION => movement_progress_policy_snapshot(
                self.game.rules().authority_hash(),
                self.game.rules().engine_version(),
            )?,
            _ => {
                return Err(SessionError::Policy(PolicyError::Invalid(
                    "policyBehaviorVersion is unsupported",
                )));
            }
        };
        policy
            .select_action(&observation, &actions)?
            .to_legal_action()
            .map_err(SessionError::Game)
    }

    /// Scores one-step novelty over engine-issued legal actions.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the position has no legal actions or a probe fails.
    pub fn probe_novelty(
        &self,
        committed_action_kinds: &[String],
        committed_event_types: &[String],
    ) -> Result<NoveltyStep, SessionError> {
        self.ensure_active()?;
        let policy = baseline_policy_snapshot(
            self.game.rules().authority_hash(),
            self.game.rules().engine_version(),
        )?;
        probe_novelty(
            &self.game,
            &policy,
            committed_action_kinds,
            committed_event_types,
        )
        .map_err(map_novelty_error)
    }

    /// Runs the coverage-guided one-step novelty rollout from this snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the horizon is invalid or report materialization fails.
    pub fn run_novelty_rollout(
        &self,
        max_actions: usize,
    ) -> Result<NoveltyRolloutOutput, SessionError> {
        self.ensure_active()?;
        run_novelty_rollout(self, max_actions)
    }

    /// Forces one engine-issued action, checks its probe prediction, then rolls out novelty.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the action is stale, the prediction does not replay,
    /// or novelty materialization fails.
    pub fn run_novelty_from_forced_action(
        &mut self,
        input: ForcedNoveltyInput<'_>,
    ) -> Result<ForcedNoveltyOutput, SessionError> {
        self.ensure_active()?;
        run_novelty_from_forced_action(self, input)
    }

    /// Runs one-step novelty, then expands unchosen signals as forced branches.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when a bound is invalid or a frontier dispatch fails.
    pub fn run_novelty_frontier_search(
        &self,
        max_actions: usize,
        max_branches: usize,
    ) -> Result<NoveltyFrontierSearchOutput, SessionError> {
        self.ensure_active()?;
        run_novelty_frontier_search(self, max_actions, max_branches)
    }

    /// Expands every engine-issued root action, then follows the baseline policy.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the continuation bound is invalid or a branch fails.
    pub fn run_counterfactual(
        &self,
        max_continuation_decisions: usize,
    ) -> Result<CounterfactualReport, SessionError> {
        self.ensure_active()?;
        run_counterfactual(self, max_continuation_decisions)
    }

    /// Expands counterfactual root actions with a bounded search-owned worker budget.
    ///
    /// The caller owns any outer batch budget; pass `workers: 1` from an outer
    /// worker so this search does not multiply thread pools.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the continuation or worker bound is invalid,
    /// nested ownership is disallowed, or a branch fails. An over-budget memory
    /// estimate falls back to serial execution.
    pub fn run_counterfactual_with_workers(
        &self,
        max_continuation_decisions: usize,
        workers: usize,
    ) -> Result<CounterfactualReport, SessionError> {
        self.ensure_active()?;
        run_counterfactual_with_workers(self, max_continuation_decisions, workers)
    }

    /// Returns legal actions materialized at the external boundary.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when action identity or descriptor serialization fails.
    pub fn legal_actions(&self) -> Result<Vec<LegalAction>, SessionError> {
        self.ensure_active()?;
        self.game
            .legal_actions()?
            .iter()
            .map(IssuedAction::to_legal_action)
            .collect::<Result<Vec<_>, _>>()
            .map_err(SessionError::Game)
    }

    /// Checks and applies one engine-issued action request.
    ///
    /// Rejections append only to the attempts journal. They do not mutate game
    /// state, PRNG state, or the accepted transcript.
    /// An unsupported transition aborts this session while preserving its last valid
    /// state and journals for inspection. It cannot be continued or certified afterward.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] without mutation for malformed requests or a full V1
    /// request journal, or when authoritative hashing or receipt creation fails.
    /// Receipt-construction errors after a successful engine transition retain their
    /// existing non-transactional behavior; only unsupported resolution aborts the session.
    pub fn step(&mut self, request: ActionRequest) -> Result<StepResult, SessionError> {
        self.step_with(request, |game, action| {
            let (outcomes, random_draws) = game.apply_action_recorded(action)?;
            Ok((outcomes, random_draws, ()))
        })
        .map(|(result, _)| result)
    }

    /// Steps exactly as [`Self::step`] does and explains what an accepted action changed.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] for the same reasons as [`Self::step`].
    pub fn step_explained(
        &mut self,
        request: ActionRequest,
    ) -> Result<(StepResult, Option<MoveCauses>), SessionError> {
        self.step_with(request, Game::apply_action_traced)
    }

    /// Replays this session's accepted actions and explains each one, in receipt order.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the replay fails or differs from this transcript.
    pub fn explain(&self) -> Result<Vec<MoveCauses>, SessionError> {
        let mut replayed = Self::new(&self.manifest_json)?;
        let mut explained = Vec::with_capacity(self.transcript.len());
        for receipt in &self.transcript {
            let request = ActionRequest {
                action_id: receipt.action_id.to_string(),
                seat: replayed.acting_controller(),
                state_version: replayed.game.position().state_version(),
            };
            match replayed.step_explained(request)? {
                (StepResult::Accepted(again), Some(causes)) if again == *receipt => {
                    explained.push(causes);
                }
                (StepResult::Rejected(rejection), _) => {
                    return Err(SessionError::ReplayRejected(rejection.code));
                }
                _ => return Err(SessionError::ReplayDiverged),
            }
        }
        Ok(explained)
    }

    fn step_with<T>(
        &mut self,
        request: ActionRequest,
        apply: impl FnOnce(&mut Game, &IssuedAction) -> Result<AppliedMove<T>, GameError>,
    ) -> Result<(StepResult, Option<T>), SessionError> {
        self.ensure_active()?;
        request.validate().map_err(SessionError::InvalidRequest)?;
        if self.attempts.len() >= SESSION_MAX_ATTEMPTS {
            return Err(SessionError::AttemptLimitReached);
        }
        let state_version = self.game.position().state_version();
        let state_hash = self.state_hash.clone();
        if request.state_version != state_version {
            return self
                .reject(
                    request,
                    state_version,
                    state_hash,
                    RejectionCode::StaleVersion,
                )
                .map(|result| (result, None));
        }
        if request.seat != self.game.acting_controller() {
            return self
                .reject(request, state_version, state_hash, RejectionCode::WrongSeat)
                .map(|result| (result, None));
        }
        let mut selected = None;
        for action in self.game.legal_actions()? {
            let action_id = action.to_legal_action()?.action_id;
            if action_id.as_str() == request.action_id {
                selected = Some((action, action_id));
                break;
            }
        }
        let Some((action, action_id)) = selected else {
            return self
                .reject(
                    request,
                    state_version,
                    state_hash,
                    RejectionCode::UnknownAction,
                )
                .map(|result| (result, None));
        };

        let receipt_sequence = next_sequence(self.transcript.len())?;
        let attempt_sequence = next_sequence(self.attempts.len())?;
        let first_event_sequence = self
            .event_count
            .checked_add(1)
            .ok_or(SessionError::SequenceExhausted)?;
        let (outcomes, random_draws, explanation) =
            apply(&mut self.game, &action).map_err(|error| {
                if let GameError::UnsupportedMechanic(reason) = &error {
                    self.unsupported_mechanic = Some(reason.clone());
                }
                SessionError::Game(error)
            })?;
        let post_state_hash = self.game.state_hash()?;
        let next_event_count = self
            .event_count
            .checked_add(
                u64::try_from(outcomes.len()).map_err(|_| SessionError::SequenceExhausted)?,
            )
            .ok_or(SessionError::SequenceExhausted)?;
        let events = create_events(
            &action_id,
            receipt_sequence,
            first_event_sequence,
            &outcomes,
        )?;
        let receipt = create_receipt(ReceiptInput {
            action_id,
            events,
            next_state_version: self.game.position().state_version(),
            post_state_hash: post_state_hash.clone(),
            pre_state_hash: state_hash.clone(),
            random_draws: random_draws
                .into_iter()
                .map(serde_json::to_value)
                .collect::<Result<_, _>>()?,
            receipt_sequence,
            seat: request.seat,
            state_version,
        })?;
        self.attempts.push(accepted_attempt(
            attempt_sequence,
            request,
            state_version,
            state_hash,
            receipt.receipt_id.clone(),
        ));
        self.transcript.push(receipt.clone());
        self.event_count = next_event_count;
        self.state_hash = post_state_hash;
        Ok((StepResult::Accepted(receipt), Some(explanation)))
    }

    /// Replays action IDs from the same canonical manifest.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when setup fails or a supplied action is rejected.
    pub fn replay(manifest_json: &str, action_ids: &[IdentityHash]) -> Result<Self, SessionError> {
        let mut session = Self::new(manifest_json)?;
        for action_id in action_ids {
            let request = ActionRequest {
                action_id: action_id.to_string(),
                seat: session.acting_controller(),
                state_version: session.game.position().state_version(),
            };
            if let StepResult::Rejected(rejection) = session.step(request)? {
                return Err(SessionError::ReplayRejected(rejection.code));
            }
        }
        Ok(session)
    }

    /// Replays this transcript and compares initial draws, state, and receipts.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] if the replay cannot be completed.
    pub fn verify_replay(&self) -> Result<bool, SessionError> {
        self.ensure_active()?;
        let action_ids: Vec<_> = self
            .transcript
            .iter()
            .map(|receipt| receipt.action_id.clone())
            .collect();
        let replayed = Self::replay(&self.manifest_json, &action_ids)?;
        Ok(
            self.game.initial_random_draws() == replayed.game.initial_random_draws()
                && self.game.authoritative_state() == replayed.game.authoritative_state()
                && self.transcript == replayed.transcript,
        )
    }

    /// Returns the immutable accepted-action transcript.
    #[must_use]
    pub fn transcript(&self) -> &[Receipt] {
        &self.transcript
    }

    /// Returns the request-attempt audit journal.
    #[must_use]
    pub fn attempts(&self) -> &[Attempt] {
        &self.attempts
    }

    /// Returns the current authoritative state version.
    #[must_use]
    pub const fn state_version(&self) -> u64 {
        self.game.position().state_version()
    }

    /// Returns the current authoritative turn number.
    #[must_use]
    pub const fn turn_number(&self) -> u64 {
        self.game.turn_number()
    }

    /// Returns the current deciding seat.
    #[must_use]
    pub const fn decision_seat(&self) -> Seat {
        self.game.position().decision_seat()
    }

    /// Returns the seat that may submit the current decision.
    #[must_use]
    pub fn acting_controller(&self) -> Seat {
        self.game.acting_controller()
    }

    /// Returns the public result after the game finishes.
    #[must_use]
    pub const fn outcome(&self) -> Option<GameOutcome> {
        self.game.outcome()
    }

    /// Returns why the game finished.
    #[must_use]
    pub const fn terminal_reason(&self) -> Option<GameEndReason> {
        self.game.terminal_reason()
    }

    /// Returns the canonical manifest identity bound to this session.
    #[must_use]
    pub fn manifest_id(&self) -> &IdentityHash {
        self.game.rules().manifest_id()
    }

    pub(crate) const fn position(&self) -> &Position {
        self.game.position()
    }

    /// Hashes the current authoritative state.
    ///
    /// # Errors
    ///
    /// Returns [`CanonicalError`] when state materialization cannot be canonicalized.
    pub fn state_hash(&self) -> Result<IdentityHash, CanonicalError> {
        Ok(self.state_hash.clone())
    }

    /// Hashes authoritative setup draw records.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when draw serialization or hashing fails.
    pub fn initial_random_draws_hash(&self) -> Result<IdentityHash, SessionError> {
        self.game
            .initial_random_draws_hash()
            .map_err(SessionError::Game)
    }

    /// Hashes the accepted-action transcript.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when transcript serialization or hashing fails.
    pub fn transcript_hash(&self) -> Result<IdentityHash, SessionError> {
        self.ensure_active()?;
        Ok(identity_hash(&serde_json::to_value(&self.transcript)?)?)
    }

    /// Hashes all authoritative state and journals reconstructed by a checkpoint.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when session data cannot be serialized or hashed.
    pub fn session_hash(&self) -> Result<IdentityHash, SessionError> {
        self.ensure_active()?;
        Ok(identity_hash(&json!({
            "attempts": self.attempts,
            "initialRandomDraws": self.game.initial_random_draws(),
            "manifestId": self.game.rules().manifest_id(),
            "state": self.game.authoritative_state(),
            "transcript": self.transcript,
        }))?)
    }

    /// Returns the canonical manifest bytes retained for replay and checkpoints.
    #[must_use]
    pub fn manifest_json(&self) -> &str {
        &self.manifest_json
    }

    pub(crate) fn game_clone(&self) -> Game {
        self.game.clone()
    }

    /// Materializes replay-verification data at the authoritative boundary.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when setup draws cannot be serialized.
    pub fn replay_value(&self) -> Result<Value, SessionError> {
        self.ensure_active()?;
        Ok(json!({
            "initialRandomDraws": serde_json::to_value(self.game.initial_random_draws())?,
            "state": self.game.authoritative_state(),
            "transcript": self.transcript,
        }))
    }

    /// Estimates the serialized footprint of a cloned session at this boundary.
    ///
    /// This deliberately includes every retained journal and identity-bearing field,
    /// including rejected attempts that are not part of [`Self::replay_value`]. It
    /// is an internal admission input, not a public JSON representation.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the session is unsupported or its footprint
    /// cannot be serialized.
    pub(crate) fn serialized_clone_size(&self) -> Result<usize, SessionError> {
        self.ensure_active()?;
        Ok(serde_json::to_vec(&json!({
            "attempts": self.attempts,
            "eventCount": self.event_count,
            "game": self.game.authoritative_state(),
            "initialRandomDraws": self.game.initial_random_draws(),
            "manifestJson": self.manifest_json,
            "stateHash": self.state_hash,
            "transcript": self.transcript,
            "unsupportedMechanic": self.unsupported_mechanic,
        }))?
        .len())
    }

    /// Returns the exercised mechanic that aborted this session, if any.
    #[must_use]
    pub fn unsupported_mechanic(&self) -> Option<&str> {
        self.unsupported_mechanic.as_deref()
    }

    pub(crate) fn ensure_active(&self) -> Result<(), SessionError> {
        if let Some(reason) = &self.unsupported_mechanic {
            return Err(GameError::UnsupportedMechanic(reason.clone()).into());
        }
        Ok(())
    }

    fn reject(
        &mut self,
        request: ActionRequest,
        state_version: u64,
        state_hash: IdentityHash,
        code: RejectionCode,
    ) -> Result<StepResult, SessionError> {
        let rejection = create_rejection(code, state_version, state_hash.clone());
        self.attempts.push(rejected_attempt(
            next_sequence(self.attempts.len())?,
            request,
            state_version,
            state_hash,
            code,
        ));
        Ok(StepResult::Rejected(rejection))
    }
}

fn map_novelty_error(error: SimulatorError) -> SessionError {
    match error {
        SimulatorError::Game(error) => SessionError::Game(error),
        SimulatorError::Policy(error) => SessionError::Policy(error),
        SimulatorError::Session(error) => error,
        SimulatorError::InvalidLimit => SessionError::Novelty {
            message: "novelty search requires at least one legal action".to_owned(),
        },
        SimulatorError::InvalidRootActionOrder(reason) => SessionError::Novelty {
            message: reason.to_owned(),
        },
        SimulatorError::ReplayDiverged => SessionError::Novelty {
            message: "novelty search could not identify the baseline fallback".to_owned(),
        },
    }
}

fn next_sequence(length: usize) -> Result<u64, SessionError> {
    u64::try_from(length)
        .ok()
        .and_then(|length| length.checked_add(1))
        .ok_or(SessionError::SequenceExhausted)
}
