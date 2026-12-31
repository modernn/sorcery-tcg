//! Line-delimited JSON-RPC boundary for authoritative [`Session`] control.

use std::io::{self, BufRead, Read, Write};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::canonical::{CanonicalError, canonical_json, parse_json_without_duplicate_keys};
use crate::checkpoint::{
    GameCheckpoint, create_game_checkpoint, parse_game_checkpoint, resume_game_checkpoint,
};
use crate::contract::{ActionRequest, Seat};
use crate::game::GameError;
use crate::novelty::NoveltyStep;
use crate::novelty_dispatch::ForcedNoveltyInput;
use crate::policy::{LEGACY_POLICY_BEHAVIOR_VERSION, MOVEMENT_PROGRESS_POLICY_BEHAVIOR_VERSION};
use crate::session::{Session, SessionError, StepResult};

const SCHEMA_VERSION: u8 = 1;
const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

/// One inbound RPC request.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RpcRequest {
    id: u64,
    method: String,
    params: Value,
    schema_version: u8,
}

/// One outbound RPC response.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcResponse {
    id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    schema_version: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<RpcError>,
}

/// One outbound RPC failure.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct RpcError {
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_effect: Option<SessionEffect>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum SessionEffect {
    Unchanged,
    Capacity,
    Unsupported,
    Unknown,
}

/// Stateful handler for one persistent session-json process.
#[derive(Default)]
pub struct SessionJsonService {
    session: Option<Session>,
}

impl SessionJsonService {
    /// Creates an empty service.
    #[must_use]
    pub const fn new() -> Self {
        Self { session: None }
    }

    /// Handles one RPC request against the current session state.
    pub fn handle(&mut self, request: &RpcRequest) -> RpcResponse {
        if request.schema_version != SCHEMA_VERSION {
            return error_response(request.id, "session-json schemaVersion must be 1");
        }
        match request.method.as_str() {
            "new" => self.new_session(request.id, &request.params),
            "legalActions" => self.legal_actions(request.id, &request.params),
            "step" => self.step(request.id, &request.params, false),
            "stepExplained" => self.step(request.id, &request.params, true),
            "selectPolicyAction" => self.select_policy_action(request.id, &request.params),
            "probeNovelty" => self.probe_novelty(request.id, &request.params),
            "runNoveltyRollout" => self.run_novelty_rollout(request.id, &request.params),
            "runNoveltyFromForcedAction" => {
                self.run_novelty_from_forced_action(request.id, &request.params)
            }
            "runNoveltyFrontierSearch" => {
                self.run_novelty_frontier_search(request.id, &request.params)
            }
            "runCounterfactual" => self.run_counterfactual(request.id, &request.params),
            "observe" => self.observe(request.id, &request.params),
            "publicView" => self.public_view(request.id, &request.params),
            "explain" => self.explain(request.id),
            "verifyReplay" => self.verify_replay(request.id),
            "replaySteps" => self.replay_steps(request.id),
            "exportSession" => self.export_session(request.id),
            "exportGameRecord" => self.export_game_record(request.id),
            "checkpoint" => self.checkpoint(request.id),
            "resume" => self.resume(request.id, &request.params),
            _ => error_response(request.id, "session-json method is unsupported"),
        }
    }

    /// Reads newline-delimited requests from `input` and writes responses to `output`.
    ///
    /// # Errors
    ///
    /// Returns I/O or JSON errors. Operational failures are encoded as RPC errors.
    pub fn serve(
        &mut self,
        mut input: impl BufRead,
        mut output: impl Write,
    ) -> Result<(), SessionJsonError> {
        let mut bytes = Vec::new();
        loop {
            bytes.clear();
            // Include room for CRLF and one excess byte, without buffering an unbounded line.
            if input
                .by_ref()
                .take((MAX_LINE_BYTES + 3) as u64)
                .read_until(b'\n', &mut bytes)?
                == 0
            {
                break;
            }
            if bytes.last() == Some(&b'\n') {
                bytes.pop();
                if bytes.last() == Some(&b'\r') {
                    bytes.pop();
                }
            }
            if bytes.len() > MAX_LINE_BYTES {
                return Err(SessionJsonError::LineTooLarge);
            }
            let line = match std::str::from_utf8(&bytes) {
                Ok(line) => line,
                Err(error) => {
                    write_response(
                        &mut output,
                        error_response(0, &format!("invalid session-json request: {error}")),
                    )?;
                    continue;
                }
            };
            if line.is_empty() {
                continue;
            }
            let request: RpcRequest =
                match parse_json_without_duplicate_keys(line).and_then(serde_json::from_value) {
                    Ok(request) => request,
                    Err(error) => {
                        write_response(
                            &mut output,
                            error_response(0, &format!("invalid session-json request: {error}")),
                        )?;
                        continue;
                    }
                };
            let response = self.handle(&request);
            write_response(&mut output, response)?;
        }
        Ok(())
    }

    fn new_session(&mut self, id: u64, params: &Value) -> RpcResponse {
        let Some(manifest_json) = params.get("manifestJson").and_then(Value::as_str) else {
            return unchanged_response(id, "new requires manifestJson");
        };
        if manifest_json.len() > MAX_LINE_BYTES {
            return unchanged_response(id, "manifestJson exceeds 16 MiB");
        }
        match Session::new(manifest_json) {
            Ok(session) => {
                let state_hash = match session.state_hash() {
                    Ok(state_hash) => state_hash,
                    Err(error) => return unchanged_response(id, &error.to_string()),
                };
                let state_version = session.state_version();
                let manifest_id = session.manifest_id().clone();
                self.session = Some(session);
                ok_response(
                    id,
                    json!({
                        "manifestId": manifest_id,
                        "stateHash": state_hash,
                        "stateVersion": state_version,
                    }),
                )
            }
            Err(error) => unchanged_response(id, &error.to_string()),
        }
    }

    fn legal_actions(&self, id: u64, params: &Value) -> RpcResponse {
        let Some(session) = &self.session else {
            return error_response(id, "session-json process has no active session");
        };
        let Ok(seat) = parse_seat_param(params, id) else {
            return error_response(id, "legalActions requires seat north or south");
        };
        if let Err(error) = session.ensure_active() {
            return error_response(id, &error.to_string());
        }
        if seat != session.acting_controller() {
            return ok_response(id, json!({ "actions": [] }));
        }
        match session.legal_actions() {
            Ok(actions) => ok_response(id, json!({ "actions": actions })),
            Err(error) => error_response(id, &error.to_string()),
        }
    }

    fn step(&mut self, id: u64, params: &Value, explained: bool) -> RpcResponse {
        let Some(session) = self.session.as_mut() else {
            return error_response(id, "session-json process has no active session");
        };
        let Ok(request) = serde_json::from_value::<ActionRequest>(params.clone()) else {
            return error_response(id, "step params must be a valid ActionRequest");
        };
        let stepped = if explained {
            session.step_explained(request)
        } else {
            session.step(request).map(|result| (result, None))
        };
        match stepped {
            Ok((result, causes)) => {
                let mut value = step_result_value(result);
                if let Some(causes) = causes {
                    value["causes"] = json!(causes);
                }
                ok_response(id, value)
            }
            Err(error) => {
                let effect = match &error {
                    SessionError::AttemptLimitReached => SessionEffect::Capacity,
                    SessionError::Game(GameError::UnsupportedMechanic(_)) => {
                        SessionEffect::Unsupported
                    }
                    _ => SessionEffect::Unknown,
                };
                effect_response(id, &error.to_string(), effect)
            }
        }
    }

    fn select_policy_action(&self, id: u64, params: &Value) -> RpcResponse {
        let Some(session) = &self.session else {
            return error_response(id, "session-json process has no active session");
        };
        let policy_behavior_version = match parse_policy_behavior_version(params) {
            Ok(version) => version,
            Err(message) => return error_response(id, &message),
        };
        match session.select_policy_action_with_behavior(policy_behavior_version) {
            Ok(action) => ok_response(id, json!({ "action": action })),
            Err(error) => error_response(id, &error.to_string()),
        }
    }

    fn probe_novelty(&self, id: u64, params: &Value) -> RpcResponse {
        let Some(session) = &self.session else {
            return error_response(id, "session-json process has no active session");
        };
        let committed_action_kinds =
            match string_list(params, "committedActionKinds", "probeNovelty") {
                Ok(value) => value,
                Err(message) => return error_response(id, &message),
            };
        let committed_event_types = match string_list(params, "committedEventTypes", "probeNovelty")
        {
            Ok(value) => value,
            Err(message) => return error_response(id, &message),
        };
        match session.probe_novelty(&committed_action_kinds, &committed_event_types) {
            Ok(step) => ok_response(id, novelty_step_value(&step)),
            Err(error) => error_response(id, &error.to_string()),
        }
    }

    fn run_novelty_rollout(&self, id: u64, params: &Value) -> RpcResponse {
        let Some(session) = &self.session else {
            return no_session(id);
        };
        let max_actions = match usize_param(params, "maxActions", "runNoveltyRollout") {
            Ok(value) => value,
            Err(message) => return error_response(id, &message),
        };
        match session.run_novelty_rollout(max_actions) {
            Ok(output) => emitted_ok(id, output.emitted_checkpoints(), output.result()),
            Err(error) => error_response(id, &error.to_string()),
        }
    }

    fn run_novelty_from_forced_action(&mut self, id: u64, params: &Value) -> RpcResponse {
        let Some(session) = self.session.as_mut() else {
            return no_session(id);
        };
        let Some(action_id) = params.get("actionId").and_then(Value::as_str) else {
            return error_response(id, "runNoveltyFromForcedAction requires actionId");
        };
        let Some(action_kind) = params.get("actionKind").and_then(Value::as_str) else {
            return error_response(id, "runNoveltyFromForcedAction requires actionKind");
        };
        let Some(predicted_state_hash) = params.get("predictedStateHash").and_then(Value::as_str)
        else {
            return error_response(id, "runNoveltyFromForcedAction requires predictedStateHash");
        };
        let predicted_event_types =
            match string_list(params, "predictedEventTypes", "runNoveltyFromForcedAction") {
                Ok(value) => value,
                Err(message) => return error_response(id, &message),
            };
        let max_actions = match usize_param(params, "maxActions", "runNoveltyFromForcedAction") {
            Ok(value) => value,
            Err(message) => return error_response(id, &message),
        };
        match session.run_novelty_from_forced_action(ForcedNoveltyInput {
            action_id,
            action_kind,
            max_actions,
            predicted_event_types: &predicted_event_types,
            predicted_state_hash,
        }) {
            Ok(output) => match serde_json::to_value(output.emitted_checkpoints()) {
                Ok(emitted_checkpoints) => ok_response(
                    id,
                    json!({
                        "emittedCheckpoints": emitted_checkpoints,
                        "entry": output.entry().to_value(),
                        "result": output.result(),
                    }),
                ),
                Err(error) => error_response(id, &error.to_string()),
            },
            Err(error) => error_response(id, &error.to_string()),
        }
    }

    fn run_novelty_frontier_search(&self, id: u64, params: &Value) -> RpcResponse {
        let Some(session) = &self.session else {
            return no_session(id);
        };
        let max_actions = match usize_param(params, "maxActions", "runNoveltyFrontierSearch") {
            Ok(value) => value,
            Err(message) => return error_response(id, &message),
        };
        let max_branches = match usize_param(params, "maxBranches", "runNoveltyFrontierSearch") {
            Ok(value) => value,
            Err(message) => return error_response(id, &message),
        };
        match session.run_novelty_frontier_search(max_actions, max_branches) {
            Ok(output) => emitted_ok(id, output.emitted_checkpoints(), output.result()),
            Err(error) => error_response(id, &error.to_string()),
        }
    }

    fn run_counterfactual(&self, id: u64, params: &Value) -> RpcResponse {
        let Some(session) = &self.session else {
            return no_session(id);
        };
        let max_continuation =
            match usize_param(params, "maxContinuationDecisions", "runCounterfactual") {
                Ok(value) => value,
                Err(message) => return error_response(id, &message),
            };
        let workers = match optional_usize_param(params, "workers", "runCounterfactual", 1) {
            Ok(value) => value,
            Err(message) => return error_response(id, &message),
        };
        match session.run_counterfactual_with_workers(max_continuation, workers) {
            Ok(report) => ok_response(id, json!({ "result": report.result() })),
            Err(error) => error_response(id, &error.to_string()),
        }
    }

    fn observe(&self, id: u64, params: &Value) -> RpcResponse {
        let Some(session) = &self.session else {
            return error_response(id, "session-json process has no active session");
        };
        let Ok(seat) = parse_seat_param(params, id) else {
            return error_response(id, "observe requires seat north or south");
        };
        ok_response(
            id,
            json!({ "observation": observation_value(&session.observe(seat)) }),
        )
    }

    fn public_view(&self, id: u64, params: &Value) -> RpcResponse {
        let Some(session) = &self.session else {
            return error_response(id, "session-json process has no active session");
        };
        let Ok(seat) = parse_seat_param(params, id) else {
            return error_response(id, "publicView requires seat north or south");
        };
        match session.public_view(seat) {
            Ok(view) => {
                let state_hash = match session.state_hash() {
                    Ok(state_hash) => state_hash,
                    Err(error) => return error_response(id, &error.to_string()),
                };
                ok_response(
                    id,
                    json!({
                        "stateHash": state_hash,
                        "view": view,
                    }),
                )
            }
            Err(error) => error_response(id, &error.to_string()),
        }
    }

    fn explain(&self, id: u64) -> RpcResponse {
        let Some(session) = &self.session else {
            return no_session(id);
        };
        match session.explain() {
            Ok(moves) => ok_response(id, json!({ "moves": moves })),
            Err(error) => error_response(id, &error.to_string()),
        }
    }

    fn verify_replay(&self, id: u64) -> RpcResponse {
        let Some(session) = &self.session else {
            return error_response(id, "session-json process has no active session");
        };
        match session.verify_replay() {
            Ok(verified) => ok_response(id, json!({ "verified": verified })),
            Err(error) => error_response(id, &error.to_string()),
        }
    }

    fn replay_steps(&self, id: u64) -> RpcResponse {
        let Some(session) = &self.session else {
            return no_session(id);
        };
        if let Err(error) = session.ensure_active() {
            return error_response(id, &error.to_string());
        }
        match serde_json::to_value(crate::game_record::replay_steps_from_transcript(
            session.transcript(),
        )) {
            Ok(value) => ok_response(id, value),
            Err(error) => error_response(id, &error.to_string()),
        }
    }

    fn export_game_record(&self, id: u64) -> RpcResponse {
        let Some(session) = &self.session else {
            return no_session(id);
        };
        match crate::game_record::game_record_from_session(session) {
            Ok(record) => match serde_json::to_value(&record) {
                Ok(value) => ok_response(id, value),
                Err(error) => error_response(id, &error.to_string()),
            },
            Err(error) => error_response(id, &error.to_string()),
        }
    }

    fn export_session(&self, id: u64) -> RpcResponse {
        let Some(session) = &self.session else {
            return error_response(id, "session-json process has no active session");
        };
        match session.replay_value() {
            Ok(replay) => match serde_json::from_str::<Value>(session.manifest_json()) {
                Ok(manifest) => ok_response(
                    id,
                    json!({
                        "attempts": session.attempts(),
                        "initialRandomDraws": replay["initialRandomDraws"].clone(),
                        "manifest": manifest,
                        "state": replay["state"].clone(),
                        "transcript": session.transcript(),
                    }),
                ),
                Err(error) => error_response(id, &error.to_string()),
            },
            Err(error) => error_response(id, &error.to_string()),
        }
    }

    fn checkpoint(&self, id: u64) -> RpcResponse {
        let Some(session) = &self.session else {
            return error_response(id, "session-json process has no active session");
        };
        match create_game_checkpoint(session) {
            Ok(checkpoint) => match serde_json::to_value(checkpoint) {
                Ok(value) => ok_response(id, json!({ "checkpoint": value })),
                Err(error) => error_response(id, &error.to_string()),
            },
            Err(error) => error_response(id, &error.to_string()),
        }
    }

    fn resume(&mut self, id: u64, params: &Value) -> RpcResponse {
        let Some(checkpoint_value) = params.get("checkpoint") else {
            return unchanged_response(id, "resume requires checkpoint");
        };
        let checkpoint_text = match canonical_json(checkpoint_value) {
            Ok(text) => text,
            Err(error) => return unchanged_response(id, &error.to_string()),
        };
        let checkpoint = match parse_game_checkpoint(&checkpoint_text) {
            Ok(checkpoint) => checkpoint,
            Err(error) => return unchanged_response(id, &error.to_string()),
        };
        match resume_game_checkpoint(&checkpoint) {
            Ok(session) => {
                let state_hash = match session.state_hash() {
                    Ok(state_hash) => state_hash,
                    Err(error) => return unchanged_response(id, &error.to_string()),
                };
                let state_version = session.state_version();
                let expected_session_hash = checkpoint.expected_session_hash.clone();
                self.session = Some(session);
                ok_response(
                    id,
                    json!({
                        "expectedSessionHash": expected_session_hash,
                        "stateHash": state_hash,
                        "stateVersion": state_version,
                    }),
                )
            }
            Err(error) => unchanged_response(id, &error.to_string()),
        }
    }
}

/// Session-json transport or parsing failed.
#[derive(Debug)]
pub enum SessionJsonError {
    /// One request or response line exceeded the size bound.
    LineTooLarge,
    /// Canonical JSON encoding failed.
    Canonical(CanonicalError),
    /// Underlying I/O failed.
    Io(io::Error),
    /// JSON decoding failed.
    Json(serde_json::Error),
}

impl From<CanonicalError> for SessionJsonError {
    fn from(error: CanonicalError) -> Self {
        Self::Canonical(error)
    }
}

impl From<io::Error> for SessionJsonError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for SessionJsonError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

impl std::fmt::Display for SessionJsonError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LineTooLarge => formatter.write_str("session-json line exceeds 16 MiB"),
            Self::Canonical(error) => error.fmt(formatter),
            Self::Io(error) => error.fmt(formatter),
            Self::Json(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for SessionJsonError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::LineTooLarge => None,
            Self::Canonical(error) => Some(error),
            Self::Io(error) => Some(error),
            Self::Json(error) => Some(error),
        }
    }
}

fn observation_value(observation: &crate::game::SeatObservation) -> Value {
    let enemy_avatar = observation.enemy_avatar();
    json!({
        "atlasRemaining": observation.atlas_remaining(),
        "enemyAvatar": {
            "cell": enemy_avatar.cell.to_string(),
            "region": enemy_avatar.region,
        },
        "poweredUnitInstanceIds": observation.powered_unit_instance_ids(),
        "seat": match observation.seat() {
            Seat::North => "north",
            Seat::South => "south",
        },
        "spellbookRemaining": observation.spellbook_remaining(),
    })
}

fn no_session(id: u64) -> RpcResponse {
    error_response(id, "session-json process has no active session")
}

fn usize_param(params: &Value, key: &str, method: &str) -> Result<usize, String> {
    let Some(value) = params.get(key).and_then(Value::as_u64) else {
        return Err(format!("{method} requires {key}"));
    };
    usize::try_from(value).map_err(|_| format!("{method} {key} is out of range"))
}

fn optional_usize_param(
    params: &Value,
    key: &str,
    method: &str,
    default: usize,
) -> Result<usize, String> {
    let Some(value) = params.get(key) else {
        return Ok(default);
    };
    let Some(value) = value.as_u64() else {
        return Err(format!("{method} {key} must be an unsigned integer"));
    };
    usize::try_from(value).map_err(|_| format!("{method} {key} is out of range"))
}

fn emitted_ok(id: u64, checkpoints: &[GameCheckpoint], result: &Value) -> RpcResponse {
    match serde_json::to_value(checkpoints) {
        Ok(emitted_checkpoints) => ok_response(
            id,
            json!({
                "emittedCheckpoints": emitted_checkpoints,
                "result": result,
            }),
        ),
        Err(error) => error_response(id, &error.to_string()),
    }
}

fn string_list(params: &Value, key: &str, method: &str) -> Result<Vec<String>, String> {
    let Some(value) = params.get(key) else {
        return Err(format!("{method} requires {key}"));
    };
    let Some(items) = value.as_array() else {
        return Err(format!("{method} {key} must be an array of strings"));
    };
    items
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("{method} {key} must be an array of strings"))
        })
        .collect()
}

fn novelty_step_value(step: &NoveltyStep) -> Value {
    json!({
        "probes": step
            .probes()
            .iter()
            .map(|probe| {
                json!({
                    "actionId": probe.action_id(),
                    "actionKind": probe.action_kind(),
                    "eventTypes": probe.event_types(),
                    "newActionKind": probe.new_action_kind(),
                    "newEventCount": probe.new_event_count(),
                    "postStateHash": probe.post_state_hash(),
                    "selectedByFallback": probe.selected_by_fallback(),
                })
            })
            .collect::<Vec<_>>(),
        "selectedIndex": step.selected_index(),
        "tooWide": step.too_wide(),
    })
}

fn parse_seat_param(params: &Value, id: u64) -> Result<Seat, ()> {
    let _ = id;
    match params.get("seat").and_then(Value::as_str) {
        Some("north") => Ok(Seat::North),
        Some("south") => Ok(Seat::South),
        _ => Err(()),
    }
}

fn step_result_value(result: StepResult) -> Value {
    match result {
        StepResult::Accepted(receipt) => json!({
            "accepted": true,
            "receipt": receipt,
        }),
        StepResult::Rejected(rejection) => json!({
            "accepted": false,
            "rejection": rejection,
        }),
    }
}

fn ok_response(id: u64, result: Value) -> RpcResponse {
    RpcResponse {
        id,
        result: Some(result),
        schema_version: SCHEMA_VERSION,
        error: None,
    }
}

fn error_response(id: u64, message: &str) -> RpcResponse {
    RpcResponse {
        id,
        result: None,
        schema_version: SCHEMA_VERSION,
        error: Some(RpcError {
            message: message.to_owned(),
            session_effect: None,
        }),
    }
}

fn effect_response(id: u64, message: &str, effect: SessionEffect) -> RpcResponse {
    let mut response = error_response(id, message);
    if let Some(error) = response.error.as_mut() {
        error.session_effect = Some(effect);
    }
    response
}

fn unchanged_response(id: u64, message: &str) -> RpcResponse {
    effect_response(id, message, SessionEffect::Unchanged)
}

fn parse_policy_behavior_version(params: &Value) -> Result<u8, String> {
    let Some(raw) = params.get("policyBehaviorVersion") else {
        return Ok(LEGACY_POLICY_BEHAVIOR_VERSION);
    };
    let raw = raw.as_u64().ok_or_else(|| {
        "selectPolicyAction policyBehaviorVersion must be an integer from 1 through 3".to_owned()
    })?;
    let version = u8::try_from(raw).map_err(|_| {
        "selectPolicyAction policyBehaviorVersion must be an integer from 1 through 3".to_owned()
    })?;
    if !(LEGACY_POLICY_BEHAVIOR_VERSION..=MOVEMENT_PROGRESS_POLICY_BEHAVIOR_VERSION)
        .contains(&version)
    {
        return Err(
            "selectPolicyAction policyBehaviorVersion must be an integer from 1 through 3"
                .to_owned(),
        );
    }
    Ok(version)
}

fn write_response(output: &mut impl Write, response: RpcResponse) -> Result<(), SessionJsonError> {
    let line = canonical_json(&serde_json::to_value(response)?)?;
    writeln!(output, "{line}")?;
    output.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::{BufReader, Cursor};

    use super::*;
    use crate::synthetic::synthetic_demo_manifest_json;

    fn rpc(id: u64, method: &str, params: Value) -> RpcRequest {
        RpcRequest {
            id,
            method: method.to_owned(),
            params,
            schema_version: SCHEMA_VERSION,
        }
    }

    #[test]
    fn service_should_create_step_and_export_a_session() {
        let manifest = synthetic_demo_manifest_json(31).expect("manifest");
        let mut service = SessionJsonService::new();
        let created = service.handle(&rpc(1, "new", json!({ "manifestJson": manifest })));
        assert!(created.error.is_none());
        let actions = service.handle(&rpc(2, "legalActions", json!({ "seat": "north" })));
        let actions_result = actions.result.expect("actions result");
        let actions = actions_result["actions"].as_array().expect("actions array");
        assert!(!actions.is_empty());
        let first = &actions[0];
        let stepped = service.handle(&rpc(
            3,
            "step",
            json!({
                "actionId": first["actionId"],
                "seat": first["seat"],
                "stateVersion": first["stateVersion"],
            }),
        ));
        assert_eq!(stepped.result.expect("step result")["accepted"], true);
        let exported = service.handle(&rpc(4, "exportSession", json!({})));
        let exported = exported.result.expect("export result");
        assert!(exported.get("manifest").is_some());
        assert!(exported.get("state").is_some());
        assert!(exported.get("transcript").is_some());
        let view = service.handle(&rpc(5, "publicView", json!({ "seat": "north" })));
        let view = view.result.expect("public view");
        assert_eq!(view["view"]["viewer"], "north");
        assert!(view["view"]["players"]["north"]["hand"]["atlas"].is_array());
        assert!(view["view"]["players"]["south"]["hand"]["atlas"].is_number());
        assert!(view["stateHash"].as_str().is_some());
        let steps = service
            .handle(&rpc(6, "replaySteps", json!({})))
            .result
            .expect("replay steps");
        assert_eq!(steps["stepCount"], 1);
        assert_eq!(steps["chained"], true);
        assert_eq!(steps["steps"][0]["index"], 0);
        assert_eq!(steps["schemaVersion"], 1);
    }

    #[test]
    fn service_should_explain_steps_without_changing_receipts() {
        let mut plain = SessionJsonService::new();
        let mut explained = SessionJsonService::new();
        let manifest = synthetic_demo_manifest_json(31).expect("manifest");
        let params = json!({ "manifestJson": manifest });
        assert!(plain.handle(&rpc(1, "new", params.clone())).error.is_none());
        assert!(explained.handle(&rpc(1, "new", params)).error.is_none());
        let actions = plain.handle(&rpc(2, "legalActions", json!({ "seat": "north" })));
        let action = &actions.result.unwrap()["actions"][0];
        let request = json!({
            "actionId": action["actionId"],
            "seat": action["seat"],
            "stateVersion": action["stateVersion"],
        });
        let plain = plain
            .handle(&rpc(3, "step", request.clone()))
            .result
            .unwrap();
        let step = explained
            .handle(&rpc(3, "stepExplained", request))
            .result
            .unwrap();
        assert_eq!(plain["receipt"], step["receipt"]);
        assert!(plain.get("causes").is_none());
        let all = explained
            .handle(&rpc(4, "explain", json!({})))
            .result
            .unwrap();
        assert_eq!(all["moves"], json!([step["causes"]]));
    }

    #[test]
    fn service_should_select_the_baseline_policy_action() {
        let manifest = synthetic_demo_manifest_json(31).expect("manifest");
        let mut service = SessionJsonService::new();
        assert!(
            service
                .handle(&rpc(1, "new", json!({ "manifestJson": manifest })))
                .error
                .is_none()
        );
        let selected = service.handle(&rpc(2, "selectPolicyAction", json!({})));
        let result = selected.result.expect("selected action");
        let action = result["action"].as_object().expect("action object");
        let unfinished = service.handle(&rpc(3, "exportGameRecord", json!({})));
        let message = unfinished.error.expect("unfinished record").message;
        assert_eq!(message, "game record requires a finished session");
        assert_eq!(action["descriptor"]["kind"], "mulligan");
        assert_eq!(action["descriptor"]["atlasOrder"], json!([]));
        assert_eq!(action["descriptor"]["spellbookOrder"], json!([]));
        assert_eq!(action["seat"], "north");
    }

    #[test]
    fn service_should_opt_into_versioned_draw_site_policy() {
        let manifest = synthetic_demo_manifest_json(31).expect("manifest");
        let mut legacy = SessionJsonService::new();
        let mut improved = SessionJsonService::new();
        for service in [&mut legacy, &mut improved] {
            assert!(
                service
                    .handle(&rpc(1, "new", json!({ "manifestJson": manifest.clone() })))
                    .error
                    .is_none()
            );
        }

        let invalid = legacy.handle(&rpc(
            2,
            "selectPolicyAction",
            json!({ "policyBehaviorVersion": 4 }),
        ));
        assert_eq!(
            invalid.error.expect("invalid behavior version").message,
            "selectPolicyAction policyBehaviorVersion must be an integer from 1 through 3"
        );

        for id in 3..700 {
            let legacy_result = legacy.handle(&rpc(
                id,
                "selectPolicyAction",
                json!({ "policyBehaviorVersion": LEGACY_POLICY_BEHAVIOR_VERSION }),
            ));
            let improved_result = improved.handle(&rpc(
                id,
                "selectPolicyAction",
                json!({
                    "policyBehaviorVersion": crate::policy::DRAW_SITE_POLICY_BEHAVIOR_VERSION
                }),
            ));
            let legacy_action = legacy_result
                .result
                .expect("legacy selection")
                .get("action")
                .cloned()
                .expect("legacy action");
            let improved_action = improved_result
                .result
                .expect("improved selection")
                .get("action")
                .cloned()
                .expect("improved action");
            if legacy_action != improved_action {
                assert_ne!(legacy_action["descriptor"]["kind"], "draw-site");
                assert_eq!(improved_action["descriptor"]["kind"], "draw-site");
                return;
            }
            let legacy_step_params = json!({
                "actionId": legacy_action["actionId"],
                "seat": legacy_action["seat"],
                "stateVersion": legacy_action["stateVersion"],
            });
            let improved_step_params = json!({
                "actionId": improved_action["actionId"],
                "seat": improved_action["seat"],
                "stateVersion": improved_action["stateVersion"],
            });
            assert_eq!(
                legacy
                    .handle(&rpc(id + 700, "step", legacy_step_params))
                    .result
                    .expect("legacy step")["accepted"],
                true
            );
            assert_eq!(
                improved
                    .handle(&rpc(id + 700, "step", improved_step_params))
                    .result
                    .expect("improved step")["accepted"],
                true
            );
        }
        panic!("seed-31 did not reach a DrawSite policy divergence");
    }

    #[test]
    fn service_should_accept_movement_progress_policy_v3() {
        let manifest = synthetic_demo_manifest_json(31).expect("manifest");
        let mut service = SessionJsonService::new();
        assert!(
            service
                .handle(&rpc(1, "new", json!({ "manifestJson": manifest })))
                .error
                .is_none()
        );
        let selected = service.handle(&rpc(
            2,
            "selectPolicyAction",
            json!({
                "policyBehaviorVersion": MOVEMENT_PROGRESS_POLICY_BEHAVIOR_VERSION
            }),
        ));
        assert!(selected.error.is_none());
        assert_eq!(
            selected.result.expect("v3 action")["action"]["seat"],
            "north"
        );
    }

    #[test]
    fn service_should_probe_one_step_novelty() {
        let manifest = synthetic_demo_manifest_json(31).expect("manifest");
        let mut service = SessionJsonService::new();
        assert!(
            service
                .handle(&rpc(1, "new", json!({ "manifestJson": manifest })))
                .error
                .is_none()
        );
        let selected = service.handle(&rpc(2, "selectPolicyAction", json!({})));
        let action = selected.result.expect("selected action")["action"].clone();
        let novelty = service.handle(&rpc(
            3,
            "probeNovelty",
            json!({
                "committedActionKinds": [],
                "committedEventTypes": [],
            }),
        ));
        let result = novelty.result.expect("novelty result");
        let probes = result["probes"].as_array().expect("probes");
        assert!(!probes.is_empty());
        assert_eq!(result["tooWide"], false);
        let selected_index =
            usize::try_from(result["selectedIndex"].as_u64().expect("selectedIndex"))
                .expect("selectedIndex fits usize");
        assert!(selected_index < probes.len());
        assert_eq!(
            probes
                .iter()
                .filter(|probe| probe["selectedByFallback"] == true)
                .count(),
            1
        );
        assert!(
            probes
                .iter()
                .any(|probe| probe["actionId"] == action["actionId"]
                    && probe["selectedByFallback"] == true)
        );
    }

    #[test]
    fn service_should_run_a_zero_horizon_novelty_rollout() {
        let manifest = synthetic_demo_manifest_json(31).expect("manifest");
        let mut service = SessionJsonService::new();
        assert!(
            service
                .handle(&rpc(1, "new", json!({ "manifestJson": manifest })))
                .error
                .is_none()
        );
        let rollout = service.handle(&rpc(2, "runNoveltyRollout", json!({ "maxActions": 0 })));
        let result = rollout.result.expect("rollout result");
        assert_eq!(result["result"]["status"], "horizon");
        assert_eq!(result["result"]["acceptedActionCount"], 0);
        assert_eq!(
            result["emittedCheckpoints"]
                .as_array()
                .expect("checkpoints")
                .len(),
            1
        );
    }

    #[test]
    fn service_should_force_an_action_then_roll_out_novelty() {
        let manifest = synthetic_demo_manifest_json(31).expect("manifest");
        let mut service = SessionJsonService::new();
        assert!(
            service
                .handle(&rpc(1, "new", json!({ "manifestJson": manifest })))
                .error
                .is_none()
        );
        let novelty = service.handle(&rpc(
            2,
            "probeNovelty",
            json!({
                "committedActionKinds": [],
                "committedEventTypes": [],
            }),
        ));
        let scored = novelty.result.expect("probe");
        let probes = scored["probes"].as_array().expect("probes");
        let selected_index =
            usize::try_from(scored["selectedIndex"].as_u64().expect("selectedIndex"))
                .expect("selectedIndex fits");
        let probe = probes[selected_index].clone();
        let forced = service.handle(&rpc(
            3,
            "runNoveltyFromForcedAction",
            json!({
                "actionId": probe["actionId"],
                "actionKind": probe["actionKind"],
                "maxActions": 0,
                "predictedEventTypes": probe["eventTypes"],
                "predictedStateHash": probe["postStateHash"],
            }),
        ));
        let result = forced.result.expect("forced novelty");
        assert_eq!(result["entry"]["actionId"], probe["actionId"]);
        assert_eq!(result["entry"]["stateHash"], probe["postStateHash"]);
        assert_eq!(result["result"]["status"], "horizon");
        assert_eq!(result["result"]["initialStateHash"], probe["postStateHash"]);
        assert_eq!(
            result["emittedCheckpoints"]
                .as_array()
                .expect("checkpoints")
                .len(),
            1
        );
    }

    #[test]
    fn service_should_run_a_zero_horizon_frontier_search() {
        let manifest = synthetic_demo_manifest_json(31).expect("manifest");
        let mut service = SessionJsonService::new();
        assert!(
            service
                .handle(&rpc(1, "new", json!({ "manifestJson": manifest })))
                .error
                .is_none()
        );
        let search = service.handle(&rpc(
            2,
            "runNoveltyFrontierSearch",
            json!({ "maxActions": 0, "maxBranches": 0 }),
        ));
        let result = search.result.expect("frontier search");
        assert_eq!(result["result"]["root"]["status"], "horizon");
        assert_eq!(
            result["result"]["policyVersion"],
            "signal-guided-bounded-frontier-v2"
        );
        assert_eq!(result["result"]["totals"]["branchLimit"], 0);
        assert_eq!(
            result["emittedCheckpoints"]
                .as_array()
                .expect("checkpoints")
                .len(),
            1
        );
    }

    #[test]
    fn service_should_run_opening_counterfactual() {
        let manifest = synthetic_demo_manifest_json(31).expect("manifest");
        let mut service = SessionJsonService::new();
        assert!(
            service
                .handle(&rpc(1, "new", json!({ "manifestJson": manifest })))
                .error
                .is_none()
        );
        let report = service.handle(&rpc(
            2,
            "runCounterfactual",
            json!({ "maxContinuationDecisions": 0, "workers": 2 }),
        ));
        let result = report.result.expect("counterfactual result")["result"].clone();
        assert!(result["status"] == "complete" || result["status"] == "too-wide");
        assert_eq!(result["policyVersion"], "deterministic-demo-v1");
        assert_eq!(result["rootActionLimit"], 128);
    }

    #[test]
    fn invalid_utf8_request_preserves_live_session_and_continues() {
        let mut service = SessionJsonService::new();
        let manifest = synthetic_demo_manifest_json(31).expect("manifest");
        assert!(
            service
                .handle(&rpc(1, "new", json!({ "manifestJson": manifest })))
                .error
                .is_none()
        );
        let before = service.handle(&rpc(2, "checkpoint", json!({}))).result;
        let mut input = b"\xff\n\xe2\x82\r\n".to_vec();
        input.extend_from_slice(
            b"{\"schemaVersion\":1,\"id\":3,\"method\":\"checkpoint\",\"params\":{}}\r\n",
        );
        let mut output = Vec::new();
        service
            .serve(BufReader::with_capacity(1, Cursor::new(input)), &mut output)
            .expect("malformed lines do not terminate service");
        let responses: Vec<RpcResponse> = std::str::from_utf8(&output)
            .expect("output UTF-8")
            .lines()
            .map(|line| serde_json::from_str(line).expect("response"))
            .collect();
        assert_eq!(responses.len(), 3);
        for response in &responses[..2] {
            assert_eq!(response.id, 0);
            assert!(
                response
                    .error
                    .as_ref()
                    .unwrap()
                    .message
                    .contains("invalid session-json")
            );
        }
        assert_eq!(responses[2].id, 3);
        assert_eq!(responses[2].result, before);
        assert!(
            service
                .handle(&rpc(4, "verifyReplay", json!({})))
                .error
                .is_none()
        );
    }

    #[test]
    fn oversized_line_stops_at_existing_byte_limit() {
        let mut service = SessionJsonService::new();
        let mut output = Vec::new();
        let input = std::io::repeat(b' ');
        assert!(matches!(
            service.serve(BufReader::new(input), &mut output),
            Err(SessionJsonError::LineTooLarge)
        ));
        assert!(output.is_empty());
        for ending in [b"\n".as_slice(), b"\r\n".as_slice(), b"".as_slice()] {
            let mut input = vec![b' '; MAX_LINE_BYTES];
            input.extend_from_slice(ending);
            output.clear();
            service
                .serve(Cursor::new(input), &mut output)
                .expect("exactly 16 MiB reaches JSON parser");
            assert!(!output.is_empty());
        }
    }

    #[test]
    fn serve_should_round_trip_one_line_delimited_exchange() {
        let manifest = synthetic_demo_manifest_json(31).expect("manifest");
        let request = canonical_json(&json!({
            "schemaVersion": 1,
            "id": 1,
            "method": "new",
            "params": { "manifestJson": manifest },
        }))
        .expect("canonical request");
        let input = Cursor::new(format!("{request}\n"));
        let mut output = Vec::new();
        SessionJsonService::new()
            .serve(BufReader::new(input), &mut output)
            .expect("serve");
        let response_line = std::str::from_utf8(&output)
            .expect("utf8")
            .lines()
            .next()
            .expect("one response");
        let response: RpcResponse = serde_json::from_str(response_line).expect("response json");
        assert!(response.error.is_none());
        assert!(response.result.is_some());
    }
}
