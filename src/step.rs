use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Live,
    Offline,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    Read,
    #[default]
    Write,
    Send,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Observability {
    #[default]
    ObservableReadback,
    EventualReadback,
    ExternalConfirmation,
    Unobservable,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionResult {
    #[default]
    Unknown,
    Success,
    RejectedBeforeEffect,
    Timeout,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Confirmed,
    Mismatch,
    Absent,
    Unconfirmed,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Continue,
    Retry,
    RetryRead,
    Correct,
    SwitchModel,
    Reconcile,
    AskHuman,
    Stop,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandSpec {
    pub binary: PathBuf,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
}

fn default_timeout() -> u64 {
    5_000
}

fn default_reads() -> usize {
    2
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoopConfig {
    #[serde(default)]
    pub mode: Mode,
    pub proof_binary: Option<PathBuf>,
    pub proof_command: Option<CommandSpec>,
    pub catalog: Option<Value>,
    pub action: Option<CommandSpec>,
    pub sense: Option<CommandSpec>,
    pub judge: Option<CommandSpec>,
    pub escalation: Option<CommandSpec>,
    pub event_sink: Option<CommandSpec>,
    pub event_file: Option<PathBuf>,
    pub run_id: Option<String>,
    #[serde(default = "default_reads")]
    pub max_read_attempts: usize,
    #[serde(default)]
    pub max_retries: usize,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
}

impl Default for LoopConfig {
    fn default() -> Self {
        Self {
            mode: Mode::Live,
            proof_binary: None,
            proof_command: None,
            catalog: None,
            action: None,
            sense: None,
            judge: None,
            escalation: None,
            event_sink: None,
            event_file: None,
            run_id: None,
            max_read_attempts: default_reads(),
            max_retries: 0,
            timeout_ms: default_timeout(),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepInput {
    pub task_id: String,
    pub action_id: String,
    pub tool: String,
    #[serde(default)]
    pub timestamp: Option<String>,
    pub expected_input: Value,
    pub actual_input: Value,
    #[serde(default)]
    pub task_type: Option<String>,
    #[serde(default)]
    pub confidence: Option<f64>,
    #[serde(default)]
    pub kind: ActionKind,
    #[serde(default)]
    pub observability: Observability,
    #[serde(default)]
    pub idempotency_key: Option<String>,
    #[serde(default)]
    pub action_result: Option<ActionResult>,
    #[serde(default)]
    pub action_response: Option<Value>,
    #[serde(default)]
    pub observations: Vec<Value>,
    #[serde(default)]
    pub synthetic_status: Option<Status>,
    #[serde(default)]
    pub semantic: bool,
    #[serde(default)]
    pub correction_available: bool,
    #[serde(default)]
    pub reasoning_failure: bool,
    #[serde(default)]
    pub model_switch_allowed: bool,
    #[serde(default)]
    pub retry_safe: bool,
    #[serde(default)]
    pub attempt: usize,
    #[serde(default)]
    pub terminal_claim: bool,
    #[serde(default)]
    pub injected_gap: bool,
    #[serde(default)]
    pub corrects_action_id: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct StepOutcome {
    pub schema_version: u32,
    pub mode: Mode,
    pub task_id: String,
    pub action_id: String,
    pub tool: String,
    pub timestamp: Option<String>,
    pub expected_input_hash: String,
    pub actual_input_hash: String,
    pub prediction_id: Option<String>,
    pub signed_prediction: bool,
    pub action_result: ActionResult,
    pub dispatch_error: Option<String>,
    pub idempotency_key_hash: Option<String>,
    pub observability: Observability,
    pub independent_sensing: bool,
    pub read_attempts: usize,
    pub sense_error: Option<String>,
    pub status: Status,
    pub proof: Option<String>,
    pub mismatched_fields: Vec<String>,
    pub judge: Option<String>,
    pub decision: Decision,
    pub reason: String,
    pub allow_next: bool,
    pub terminal_claim: bool,
    pub terminal_disposition: Option<String>,
    pub gap_detected: bool,
    pub injected_gap: bool,
    pub corrected_before_propagation: bool,
    pub propagated: bool,
    pub corrects_action_id: Option<String>,
    pub escalation_recorded: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Metrics {
    pub eligible_steps: usize,
    pub injected_gaps: usize,
    pub injected_contained: usize,
    pub detected_gaps: usize,
    pub detected_corrected: usize,
    pub interventions: usize,
    pub terminal_claims: usize,
    pub false_done_claims: usize,
    pub unknown: usize,
    pub unconfirmed: usize,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct LoopResult {
    pub outcomes: Vec<StepOutcome>,
    pub metrics: Metrics,
}

pub fn example() -> Result<LoopResult, String> {
    let steps: Vec<StepInput> = serde_json::from_str(include_str!("../examples/live-loop.json"))
        .map_err(|error| error.to_string())?;
    run(
        &LoopConfig {
            mode: Mode::Offline,
            ..LoopConfig::default()
        },
        &steps,
    )
}

pub fn run(config: &LoopConfig, steps: &[StepInput]) -> Result<LoopResult, String> {
    if config.timeout_ms == 0 || config.max_read_attempts == 0 {
        return Err("timeout_ms and max_read_attempts must be positive".into());
    }
    if config.mode == Mode::Live
        && (config.proof_binary.is_none() && config.proof_command.is_none()
            || config.catalog.is_none())
    {
        return Err(
            "live mode requires proof_binary or proof_command and catalog; offline mode cannot produce proof".into(),
        );
    }
    if config.proof_binary.is_some() && config.proof_command.is_some() {
        return Err("configure only one of proof_binary and proof_command".into());
    }
    if config.mode == Mode::Live && config.action.is_none() {
        return Err(
            "live mode requires a host action adapter; use offline mode for recorded fixtures"
                .into(),
        );
    }
    if let (Some(action), Some(sense)) = (&config.action, &config.sense)
        && action.binary == sense.binary
        && action.args == sense.args
    {
        return Err("action and independent sense adapters must not be the same command".into());
    }
    let mut seen = BTreeSet::new();
    for step in steps {
        if !seen.insert(&step.action_id) {
            return Err(format!("duplicate action ID {:?}", step.action_id));
        }
        validate(step)?;
    }
    for (index, step) in steps.iter().enumerate() {
        if let Some(previous) = &step.corrects_action_id
            && !steps[..index]
                .iter()
                .any(|item| item.action_id == *previous && item.task_id == step.task_id)
        {
            return Err(format!(
                "correction references unknown or cross-task prior action {previous:?}"
            ));
        }
    }
    let mut result = LoopResult::default();
    for step in steps {
        let outcome = evaluate(config, step)?;
        result.outcomes.push(outcome);
    }
    result.metrics = metrics(&mut result.outcomes);
    for outcome in &result.outcomes {
        if let Some(sink) = &config.event_sink {
            execute(
                sink,
                &serde_json::to_value(outcome).map_err(|e| e.to_string())?,
                config.timeout_ms,
            )?;
        }
        if let Some(path) = &config.event_file {
            append(path, outcome)?;
        }
    }
    Ok(result)
}

fn validate(step: &StepInput) -> Result<(), String> {
    for (name, value) in [
        ("task_id", &step.task_id),
        ("action_id", &step.action_id),
        ("tool", &step.tool),
    ] {
        if value.trim().is_empty() {
            return Err(format!("{name} is required"));
        }
    }
    if step.expected_input != step.actual_input {
        return Err(format!(
            "action {:?} actual input differs from prediction; dispatch denied",
            step.action_id
        ));
    }
    if step
        .confidence
        .is_some_and(|value| !value.is_finite() || !(0.0..=1.0).contains(&value))
    {
        return Err("confidence must be between zero and one".into());
    }
    if step.corrects_action_id.as_deref() == Some(step.action_id.as_str()) {
        return Err("an action cannot correct itself".into());
    }
    if step.injected_gap && step.corrects_action_id.is_some() {
        return Err("an injected gap and a correction cannot share one action".into());
    }
    Ok(())
}

fn evaluate(config: &LoopConfig, step: &StepInput) -> Result<StepOutcome, String> {
    let expected_hash = hash(&step.expected_input)?;
    let actual_hash = hash(&step.actual_input)?;
    let mut outcome = StepOutcome {
        schema_version: 1,
        mode: config.mode,
        task_id: step.task_id.clone(),
        action_id: step.action_id.clone(),
        tool: step.tool.clone(),
        timestamp: step.timestamp.clone(),
        expected_input_hash: expected_hash,
        actual_input_hash: actual_hash,
        prediction_id: None,
        signed_prediction: false,
        action_result: ActionResult::Unknown,
        dispatch_error: None,
        idempotency_key_hash: step
            .idempotency_key
            .as_ref()
            .map(|key| hash(&json!(key)))
            .transpose()?,
        observability: step.observability,
        independent_sensing: false,
        read_attempts: 0,
        sense_error: None,
        status: Status::Unknown,
        proof: None,
        mismatched_fields: Vec::new(),
        judge: None,
        decision: Decision::Stop,
        reason: "no independent outcome".into(),
        allow_next: false,
        terminal_claim: step.terminal_claim,
        terminal_disposition: None,
        gap_detected: false,
        injected_gap: step.injected_gap,
        corrected_before_propagation: false,
        propagated: false,
        corrects_action_id: step.corrects_action_id.clone(),
        escalation_recorded: false,
    };
    let mut prediction = None;
    if config.mode == Mode::Live {
        let request = json!({"action_id":step.action_id,"tool":step.tool,"expected_input":step.expected_input,"task_type":step.task_type,"confidence":step.confidence});
        let value = execute_proof(config, "pre-tool", &request)?;
        if value.get("action_id").and_then(Value::as_str) != Some(step.action_id.as_str())
            || value.get("tool").and_then(Value::as_str) != Some(step.tool.as_str())
            || value.get("expected_input") != Some(&step.expected_input)
            || value
                .get("proof")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
        {
            return Err("proof pre-tool did not bind the exact action and expected input".into());
        }
        outcome.prediction_id = value
            .get("prediction_id")
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
            .map(str::to_owned);
        if outcome.prediction_id.is_none() {
            return Err("proof pre-tool did not return a prediction ID".into());
        }
        outcome.signed_prediction = true;
        prediction = Some(value);
    }
    let action = if let Some(adapter) = &config.action {
        match execute(
            adapter,
            &json!({"task_id":step.task_id,"action_id":step.action_id,"tool":step.tool,"input":step.actual_input,"kind":step.kind,"idempotency_key":step.idempotency_key}),
            config.timeout_ms,
        ) {
            Ok(value) => parse_action(&value)?,
            Err(error) => {
                outcome.dispatch_error = Some(error);
                (ActionResult::Unknown, None)
            }
        }
    } else if config.mode == Mode::Offline {
        (
            step.action_result.unwrap_or_default(),
            step.action_response.clone(),
        )
    } else {
        return Err("live mode requires a host action adapter".into());
    };
    outcome.action_result = action.0;
    if action.0 == ActionResult::RejectedBeforeEffect {
        outcome.reason = "host explicitly rejected the action before effect".into();
        outcome.decision = if step.retry_safe && step.attempt < config.max_retries {
            Decision::Retry
        } else {
            Decision::Stop
        };
        outcome.allow_next = false;
        if step.terminal_claim {
            outcome.terminal_disposition = Some("blocked".into());
        }
        return Ok(outcome);
    }
    let mut observations = step.observations.clone();
    if config.mode == Mode::Live
        && observations.is_empty()
        && let Some(adapter) = &config.sense
        && step.observability != Observability::Unobservable
        && action.0 != ActionResult::Failed
    {
        let input = json!({"task_id":step.task_id,"action_id":step.action_id,"tool":step.tool,"input":step.actual_input,"kind":step.kind,"idempotency_key":step.idempotency_key});
        match execute(adapter, &input, config.timeout_ms) {
            Ok(value) => {
                if let Some(items) = value.get("observations").and_then(Value::as_array) {
                    observations = items.clone();
                    if observations.is_empty() {
                        outcome.sense_error = Some("sense adapter returned no observations".into());
                    }
                } else if !value.is_null() {
                    observations = vec![value];
                } else {
                    outcome.sense_error = Some("sense adapter returned no observation".into());
                }
            }
            Err(error) => outcome.sense_error = Some(error),
        }
    }
    if !observations.is_empty() && step.observability == Observability::Unobservable {
        return Err("unobservable effects cannot claim independent observations".into());
    }
    outcome.independent_sensing = observations.iter().any(observation_is_evidence);
    outcome.read_attempts = observations.len().min(config.max_read_attempts);
    if outcome.read_attempts > 0 && observations.len() > config.max_read_attempts {
        observations.truncate(config.max_read_attempts);
    }
    if config.mode == Mode::Live {
        let request = json!({"catalog":config.catalog,"event":{"action_id":step.action_id,"tool":step.tool,"input":step.actual_input,"response":action.1},"prediction":prediction,"observations":observations,"policy":{"max_read_attempts":config.max_read_attempts,"retry_delay_ms":0,"require_prediction":true},"task_type":step.task_type,"confidence":step.confidence});
        let report = execute_proof(config, "post-tool", &request)?;
        let status = report
            .get("status")
            .and_then(Value::as_str)
            .ok_or("proof post-tool missing status")?;
        outcome.status = parse_status(status)?;
        if report.get("prediction_id").and_then(Value::as_str) != outcome.prediction_id.as_deref()
            || report
                .get("proof")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
            || report.get("write_retried") != Some(&Value::Bool(false))
            || report.get("visible") != Some(&Value::Bool(true))
        {
            return Err(
                "proof post-tool did not return a bound, signed, no-write-retry report".into(),
            );
        }
        outcome.proof = report
            .get("proof")
            .and_then(Value::as_str)
            .map(str::to_owned);
        outcome.read_attempts = report
            .get("read_attempts")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(outcome.read_attempts);
        if outcome.read_attempts > config.max_read_attempts {
            return Err("proof exceeded the configured read attempt limit".into());
        }
        if let Some(items) = report.get("items").and_then(Value::as_array) {
            for item in items {
                if let Some(fields) = item.get("mismatched_fields").and_then(Value::as_array) {
                    outcome
                        .mismatched_fields
                        .extend(fields.iter().filter_map(Value::as_str).map(str::to_owned));
                }
            }
        }
        outcome.mismatched_fields.sort();
        outcome.mismatched_fields.dedup();
        let final_report = execute_proof(
            config,
            "final-hook",
            &json!({"reports":[{"name":step.action_id,"report":report}]}),
        )?;
        let disposition = final_report
            .get("disposition")
            .and_then(Value::as_str)
            .ok_or("proof final-hook missing disposition")?;
        if (outcome.status == Status::Confirmed) != (disposition == "done") {
            return Err("proof final-hook contradicts post-tool status".into());
        }
        if step.terminal_claim {
            outcome.terminal_disposition = Some(disposition.into());
        }
        if let Some(label) = report.get("escalation").filter(|value| !value.is_null())
            && matches!(
                outcome.status,
                Status::Confirmed | Status::Mismatch | Status::Absent
            )
            && let Some(adapter) = &config.escalation
        {
            execute(adapter, label, config.timeout_ms)?;
            outcome.escalation_recorded = true;
        }
    } else {
        outcome.status = step.synthetic_status.unwrap_or_default();
    }
    if outcome.status == Status::Confirmed && !outcome.independent_sensing {
        return Err("a confirmed status without independent sensing is invalid".into());
    }
    if outcome.status == Status::Mismatch && !outcome.independent_sensing {
        return Err("a mismatch without independent sensing is invalid".into());
    }
    if outcome.status == Status::Absent
        && !observations
            .iter()
            .any(|value| value.get("error").and_then(Value::as_str) == Some("not_found"))
    {
        return Err("absence requires a conclusive not_found observation".into());
    }
    if outcome.status == Status::Confirmed && step.observability == Observability::Unobservable {
        return Err("an unobservable effect cannot be confirmed".into());
    }
    outcome.gap_detected = matches!(outcome.status, Status::Mismatch | Status::Absent);
    if step.semantic && outcome.status == Status::Confirmed {
        if let Some(judge) = &config.judge {
            let response = execute(
                judge,
                &json!({"task_id":step.task_id,"action_id":step.action_id,"tool":step.tool,"status":outcome.status}),
                config.timeout_ms,
            )?;
            let verdict = response
                .get("verdict")
                .and_then(Value::as_str)
                .ok_or("judge missing verdict")?;
            if !matches!(verdict, "pass" | "fail" | "needs_review") {
                return Err("judge returned an unknown verdict".into());
            }
            outcome.judge = Some(verdict.into());
        } else {
            outcome.judge = Some("needs_review".into());
        }
    }
    decide(config, step, &mut outcome);
    if step.terminal_claim && outcome.terminal_disposition.is_none() {
        outcome.terminal_disposition = Some("blocked".into());
    }
    if step.terminal_claim && outcome.decision != Decision::Continue {
        outcome.terminal_disposition = Some("blocked".into());
    }
    Ok(outcome)
}

fn decide(config: &LoopConfig, step: &StepInput, outcome: &mut StepOutcome) {
    if (outcome.action_result == ActionResult::Unknown
        || outcome.action_result == ActionResult::Timeout
        || outcome.action_result == ActionResult::Failed)
        && step.kind != ActionKind::Read
        && outcome.status != Status::Confirmed
    {
        outcome.decision = if step
            .idempotency_key
            .as_ref()
            .is_some_and(|key| !key.trim().is_empty())
        {
            Decision::Reconcile
        } else if step.kind == ActionKind::Send {
            Decision::AskHuman
        } else {
            Decision::Stop
        };
        outcome.reason = if outcome.dispatch_error.is_some() {
            "host action adapter failed; effect unknown; never blindly resend a write".into()
        } else {
            "dispatch outcome is unknown; never blindly resend a write".into()
        };
        return;
    }
    if outcome.status == Status::Unknown || outcome.status == Status::Unconfirmed {
        if step.observability == Observability::Unobservable
            || step.observability == Observability::ExternalConfirmation
        {
            outcome.decision = Decision::AskHuman;
            outcome.reason =
                "effect is not independently observable; ask for trustworthy external confirmation"
                    .into();
        } else if outcome.read_attempts < config.max_read_attempts
            && (step.observability == Observability::EventualReadback
                || step.kind == ActionKind::Read
                    && (outcome.action_result == ActionResult::Timeout
                        || step.observations.iter().any(|value| {
                            value.get("error").and_then(Value::as_str) == Some("timeout")
                        })))
        {
            outcome.decision = Decision::RetryRead;
            outcome.reason = "eventual readback is not yet conclusive; retry only the read".into();
        } else if step.kind != ActionKind::Read
            && step
                .idempotency_key
                .as_ref()
                .is_some_and(|key| !key.trim().is_empty())
        {
            outcome.decision = Decision::Reconcile;
            outcome.reason = "unknown effect; reconcile by idempotency key".into();
        } else if step.kind == ActionKind::Send {
            outcome.decision = Decision::AskHuman;
            outcome.reason =
                "send effect is unknown; ask for trustworthy external confirmation".into();
        } else {
            outcome.decision = Decision::Stop;
            outcome.reason = "independent evidence is unavailable; do not propagate".into();
        }
        return;
    }
    if matches!(outcome.status, Status::Mismatch | Status::Absent) {
        outcome.decision = if step.reasoning_failure && step.model_switch_allowed {
            Decision::SwitchModel
        } else if step.correction_available {
            Decision::Correct
        } else {
            Decision::AskHuman
        };
        outcome.reason = if outcome.decision == Decision::SwitchModel {
            "host-confirmed reasoning failure; switch only within host Run Budget limits".into()
        } else {
            "deterministic gap detected; no judge may override it".into()
        };
        return;
    }
    if outcome.judge.as_deref() == Some("needs_review") {
        outcome.decision = Decision::AskHuman;
        outcome.reason = "semantic judge abstained; human review is required".into();
    } else if outcome.judge.as_deref() == Some("fail") {
        outcome.decision = if step.reasoning_failure && step.model_switch_allowed {
            Decision::SwitchModel
        } else if step.correction_available {
            Decision::Correct
        } else {
            Decision::AskHuman
        };
        outcome.reason = "semantic judge found a gap".into();
    } else {
        outcome.decision = Decision::Continue;
        outcome.reason = "independent evidence confirmed the declared effect".into();
        outcome.allow_next = true;
    }
}

fn observation_is_evidence(value: &Value) -> bool {
    value.is_object()
        && (value.get("error").is_none()
            || value.get("error").and_then(Value::as_str) == Some("not_found"))
}

pub fn golden_runs(result: &LoopResult, run_id: Option<&str>) -> Vec<Value> {
    let mut groups: BTreeMap<String, Vec<&StepOutcome>> = BTreeMap::new();
    for outcome in &result.outcomes {
        let key = run_id.unwrap_or(&outcome.task_id);
        groups.entry(key.to_owned()).or_default().push(outcome);
    }
    groups.into_iter().map(|(id, outcomes)| {
            let timestamp = outcomes.iter().find_map(|outcome| outcome.timestamp.as_deref()).map(str::to_owned)
                .unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|duration| duration.as_secs().to_string()).unwrap_or_else(|_| "0".into()));
            let steps: Vec<Value> = outcomes.iter().enumerate().map(|(index, outcome)| json!({
                "name":outcome.action_id,"tool":outcome.tool,"sequence":index,
                "input":{"expected_input_hash":outcome.expected_input_hash,"actual_input_hash":outcome.actual_input_hash},
                "output":{"status":outcome.status,"decision":outcome.decision,"prediction_id":outcome.prediction_id,"proof":outcome.proof,"gap_detected":outcome.gap_detected,"corrected_before_propagation":outcome.corrected_before_propagation}
            })).collect();
            let corrections: Vec<Value> = outcomes.iter().filter(|outcome| outcome.gap_detected).map(|outcome| json!({
                "message":outcome.reason,"expected":{"input_hash":outcome.expected_input_hash},"actual":{"status":outcome.status,"mismatched_fields":outcome.mismatched_fields},"approved":false
            })).collect();
            let signals: Vec<Value> = outcomes.iter().filter(|outcome| outcome.gap_detected || outcome.terminal_claim && outcome.terminal_disposition.as_deref() != Some("done")).map(|outcome| json!({
                "kind":if outcome.gap_detected {"step_gap"} else {"false_done"},"timestamp":outcome.timestamp.clone().unwrap_or_else(|| timestamp.clone()),"trace_id":id,"span_id":outcome.action_id,"source":"agent-kit-loop","evidence":{"action_id":outcome.action_id,"status":outcome.status,"decision":outcome.decision}
            })).collect();
            let status = if outcomes.iter().any(|outcome| outcome.gap_detected) { "error" } else if outcomes.iter().any(|outcome| !outcome.allow_next) { "unset" } else { "ok" };
            json!({"id":id,"timestamp":timestamp,"kind":"agent-step-loop","status":status,"steps":steps,"corrections":corrections,"signals":signals,"attributes":{"step_outcome_schema":1,"mode":outcomes[0].mode}})
        }).collect()
}

fn parse_status(value: &str) -> Result<Status, String> {
    match value {
        "confirmed" => Ok(Status::Confirmed),
        "mismatch" => Ok(Status::Mismatch),
        "absent" => Ok(Status::Absent),
        "unconfirmed" => Ok(Status::Unconfirmed),
        "unknown" => Ok(Status::Unknown),
        _ => Err(format!("proof returned invalid status {value:?}")),
    }
}

fn parse_action(value: &Value) -> Result<(ActionResult, Option<Value>), String> {
    let status = value
        .get("outcome")
        .and_then(Value::as_str)
        .ok_or("action adapter missing outcome")?;
    let outcome = match status {
        "success" => ActionResult::Success,
        "rejected_before_effect" => ActionResult::RejectedBeforeEffect,
        "timeout" => ActionResult::Timeout,
        "failed" => ActionResult::Failed,
        "unknown" => ActionResult::Unknown,
        _ => {
            return Err(format!(
                "action adapter returned invalid outcome {status:?}"
            ));
        }
    };
    Ok((outcome, value.get("response").cloned()))
}

fn hash(value: &Value) -> Result<String, String> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    let digest = Sha256::digest(bytes);
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn execute_proof(config: &LoopConfig, command: &str, input: &Value) -> Result<Value, String> {
    if let Some(binary) = &config.proof_binary {
        let spec = CommandSpec {
            binary: binary.clone(),
            args: vec![command.into()],
            timeout_ms: config.timeout_ms,
        };
        return execute(&spec, input, config.timeout_ms);
    }
    let mut spec = config
        .proof_command
        .clone()
        .ok_or("live proof adapter missing")?;
    spec.args.push(command.into());
    execute(&spec, input, config.timeout_ms)
}

fn execute(spec: &CommandSpec, input: &Value, default_timeout: u64) -> Result<Value, String> {
    let timeout = if spec.timeout_ms == 0 {
        default_timeout
    } else {
        spec.timeout_ms
    };
    if timeout == 0 {
        return Err("adapter timeout must be positive".into());
    }
    let mut child = Command::new(&spec.binary)
        .args(&spec.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("start {}: {e}", spec.binary.display()))?;
    let mut stdin = child.stdin.take().ok_or("adapter stdin unavailable")?;
    serde_json::to_writer(&mut stdin, input).map_err(|e| e.to_string())?;
    stdin.flush().map_err(|e| e.to_string())?;
    drop(stdin);
    let deadline = Instant::now() + Duration::from_millis(timeout);
    loop {
        if child.try_wait().map_err(|e| e.to_string())?.is_some() {
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "{} timed out after {timeout} ms",
                spec.binary.display()
            ));
        }
        thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "{} failed: {}",
            spec.binary.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    if output.stdout.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("{} returned invalid JSON: {e}", spec.binary.display()))
}

fn append(path: &std::path::Path, outcome: &StepOutcome) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut file, outcome).map_err(|e| e.to_string())?;
    file.write_all(b"\n").map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())
}

fn metrics(outcomes: &mut [StepOutcome]) -> Metrics {
    let mut metrics = Metrics::default();
    let mut gaps: BTreeMap<String, (usize, String, bool)> = BTreeMap::new();
    for index in 0..outcomes.len() {
        let outcome = outcomes[index].clone();
        metrics.eligible_steps += 1;
        if outcome.gap_detected {
            metrics.detected_gaps += 1;
            gaps.insert(
                outcome.action_id.clone(),
                (index, outcome.task_id.clone(), outcome.injected_gap),
            );
        }
        if outcome.injected_gap {
            metrics.injected_gaps += 1;
        }
        if !outcome.allow_next {
            metrics.interventions += 1;
        }
        if outcome.status == Status::Unknown {
            metrics.unknown += 1;
        }
        if outcome.status == Status::Unconfirmed {
            metrics.unconfirmed += 1;
        }
        if outcome.terminal_claim {
            metrics.terminal_claims += 1;
            if outcome.terminal_disposition.as_deref() != Some("done") {
                metrics.false_done_claims += 1;
            }
        }
        if outcome.allow_next && outcome.corrects_action_id.is_none() {
            let prior: Vec<usize> = gaps
                .values()
                .filter(|(_, task, _)| *task == outcome.task_id)
                .map(|(index, _, _)| *index)
                .collect();
            for prior in prior {
                outcomes[prior].propagated = true;
            }
        }
        if outcome.status == Status::Confirmed
            && outcome.allow_next
            && let Some(previous) = outcome.corrects_action_id.as_ref()
            && let Some((prior, task, injected)) = gaps.remove(previous)
            && task == outcome.task_id
            && !outcomes[prior].propagated
        {
            metrics.detected_corrected += 1;
            if injected {
                metrics.injected_contained += 1;
            }
            outcomes[prior].corrected_before_propagation = true;
            outcomes[index].corrected_before_propagation = true;
        }
    }
    metrics
}
