use agent_kit::step::{
    ActionKind, ActionResult, CommandSpec, Decision, LoopConfig, Mode, Observability, Status,
    StepInput, example, run,
};
use serde_json::json;
use std::path::PathBuf;

fn step(id: &str, status: Status) -> StepInput {
    StepInput {
        task_id: "shipping".into(),
        action_id: id.into(),
        tool: "update_shipping".into(),
        timestamp: None,
        expected_input: json!({"target":{"id":"r1"},"fields":{"status":"sent"}}),
        actual_input: json!({"target":{"id":"r1"},"fields":{"status":"sent"}}),
        task_type: Some("shipping".into()),
        confidence: Some(0.8),
        kind: ActionKind::Write,
        observability: Observability::ObservableReadback,
        idempotency_key: None,
        action_result: Some(ActionResult::Success),
        action_response: None,
        observations: vec![json!({"target":{"id":"r1"},"fields":{"status":"sent"}})],
        synthetic_status: Some(status),
        semantic: false,
        correction_available: false,
        reasoning_failure: false,
        model_switch_allowed: false,
        retry_safe: false,
        attempt: 0,
        terminal_claim: false,
        injected_gap: false,
        corrects_action_id: None,
    }
}

fn offline() -> LoopConfig {
    LoopConfig {
        mode: Mode::Offline,
        ..LoopConfig::default()
    }
}

fn command(name: &str) -> CommandSpec {
    CommandSpec {
        binary: if cfg!(windows) {
            "python".into()
        } else {
            "python3".into()
        },
        args: vec![
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/step-proof.py")
                .to_string_lossy()
                .into_owned(),
            name.into(),
        ],
        timeout_ms: 5_000,
    }
}

fn proof(tamper: bool) -> CommandSpec {
    let mut spec = command("");
    spec.args.pop();
    if tamper {
        spec.args.push("--tamper".into());
    }
    spec
}

fn live() -> LoopConfig {
    LoopConfig {
        mode: Mode::Live,
        proof_command: Some(proof(false)),
        action: Some(command("action")),
        sense: Some(command("sense")),
        judge: Some(command("judge")),
        escalation: Some(command("record")),
        catalog: Some(
            json!({"tools":[{"name":"update_shipping","kind":"write","observable":true,"inverse":"get_shipping"},{"name":"get_shipping","kind":"read","observable":true}]}),
        ),
        ..LoopConfig::default()
    }
}

#[test]
fn recorded_example_contains_and_reverifies_the_gap() {
    let result = example().unwrap();
    assert_eq!(result.outcomes[0].decision, Decision::Reconcile);
    assert_eq!(result.outcomes[1].decision, Decision::Correct);
    assert_eq!(result.outcomes[2].decision, Decision::Continue);
    assert!(result.outcomes[1].corrected_before_propagation);
    assert!(result.outcomes[2].corrected_before_propagation);
    assert_eq!(result.outcomes[3].decision, Decision::AskHuman);
    assert_eq!(result.outcomes[4].decision, Decision::RetryRead);
    assert_eq!(result.metrics.injected_gaps, 1);
    assert_eq!(result.metrics.injected_contained, 1);
    assert_eq!(result.metrics.false_done_claims, 1);
    assert_eq!(result.metrics.unknown, 2);
    assert!(
        result
            .outcomes
            .iter()
            .all(|outcome| !outcome.signed_prediction)
    );
}

#[test]
fn a_judge_never_overrides_a_deterministic_mismatch() {
    let mut config = offline();
    config.judge = Some(CommandSpec {
        binary: "not-a-real-judge".into(),
        args: Vec::new(),
        timeout_ms: 10,
    });
    let mut input = step("mismatch", Status::Mismatch);
    input.semantic = true;
    let result = run(&config, &[input]).unwrap();
    assert_eq!(result.outcomes[0].decision, Decision::AskHuman);
    assert!(result.outcomes[0].judge.is_none());
}

#[test]
fn terminal_done_requires_a_live_receipt_and_matching_evidence() {
    let mut input = step("done", Status::Confirmed);
    input.terminal_claim = true;
    let result = run(&offline(), &[input.clone()]).unwrap();
    assert_eq!(
        result.outcomes[0].terminal_disposition.as_deref(),
        Some("blocked")
    );
    assert_eq!(result.metrics.false_done_claims, 1);
    input.observations.clear();
    assert!(run(&offline(), &[input]).is_err());
}

#[test]
fn unknown_writes_never_retry_and_send_requires_human() {
    let mut input = step("unknown", Status::Unknown);
    input.action_result = Some(ActionResult::Timeout);
    input.observations.clear();
    assert_eq!(
        run(&offline(), &[input.clone()]).unwrap().outcomes[0].decision,
        Decision::Stop
    );
    input.idempotency_key = Some("operation-1".into());
    assert_eq!(
        run(&offline(), &[input.clone()]).unwrap().outcomes[0].decision,
        Decision::Reconcile
    );
    input.idempotency_key = None;
    input.kind = ActionKind::Send;
    assert_eq!(
        run(&offline(), &[input]).unwrap().outcomes[0].decision,
        Decision::AskHuman
    );
}

#[test]
fn tampered_input_duplicate_actions_and_cross_task_corrections_fail_closed() {
    let mut input = step("a", Status::Confirmed);
    input.actual_input = json!({"target":{"id":"different"}});
    assert!(run(&offline(), &[input]).is_err());
    let input = step("a", Status::Confirmed);
    assert!(run(&offline(), &[input.clone(), input]).is_err());
    let mut correction = step("b", Status::Confirmed);
    correction.task_id = "other".into();
    correction.corrects_action_id = Some("a".into());
    assert!(run(&offline(), &[step("a", Status::Mismatch), correction]).is_err());
}

#[test]
fn unrelated_propagation_prevents_later_containment_claims() {
    let mut gap = step("gap", Status::Mismatch);
    gap.injected_gap = true;
    let mut correction = step("fix", Status::Confirmed);
    correction.corrects_action_id = Some("gap".into());
    let result = run(
        &offline(),
        &[gap, step("later", Status::Confirmed), correction],
    )
    .unwrap();
    assert!(result.outcomes[0].propagated);
    assert!(!result.outcomes[2].corrected_before_propagation);
    assert_eq!(result.metrics.injected_contained, 0);
}

#[test]
fn live_adapters_bind_prediction_sense_and_signed_receipts() {
    let config = live();
    let mut input = step("live", Status::Confirmed);
    input.observations.clear();
    input.terminal_claim = true;
    let result = run(&config, &[input]).unwrap();
    assert_eq!(result.outcomes[0].decision, Decision::Continue);
    assert_eq!(
        result.outcomes[0].terminal_disposition.as_deref(),
        Some("done")
    );
    assert!(result.outcomes[0].signed_prediction);
    assert!(result.outcomes[0].proof.is_some());
    assert!(result.outcomes[0].escalation_recorded);
}

#[test]
fn a_tampered_receipt_cannot_complete() {
    let mut config = live();
    config.proof_command = Some(proof(true));
    let mut input = step("tamper", Status::Confirmed);
    input.observations.clear();
    input.terminal_claim = true;
    assert!(run(&config, &[input]).is_err());
}

#[test]
fn adapter_timeout_is_explicit() {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/slow.py");
    let spec = CommandSpec {
        binary: if cfg!(windows) {
            "python".into()
        } else {
            "python3".into()
        },
        args: vec![script.to_string_lossy().into_owned()],
        timeout_ms: 30,
    };
    let mut config = offline();
    config.event_sink = Some(spec);
    assert!(run(&config, &[step("slow", Status::Confirmed)]).is_err());
}

#[test]
fn hashes_are_stable_and_payloads_are_not_in_outcomes() {
    let input = step("hash", Status::Confirmed);
    let result = run(&offline(), &[input]).unwrap();
    let json = serde_json::to_string(&result).unwrap();
    assert!(!json.contains("sent"));
    assert_eq!(
        result.outcomes[0].expected_input_hash,
        result.outcomes[0].actual_input_hash
    );
    assert_eq!(result.outcomes[0].expected_input_hash.len(), 64);
}

#[test]
fn host_confirmed_reasoning_failure_can_request_a_budgeted_model_switch() {
    let mut input = step("switch", Status::Mismatch);
    input.reasoning_failure = true;
    input.model_switch_allowed = true;
    let result = run(&offline(), &[input]).unwrap();
    assert_eq!(result.outcomes[0].decision, Decision::SwitchModel);
    assert!(!result.outcomes[0].allow_next);
}

#[test]
fn golden_export_keeps_gaps_and_false_done_without_raw_payloads() {
    let result = example().unwrap();
    let runs = agent_kit::step::golden_runs(&result, Some("fixture-run"));
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0]["id"], "fixture-run");
    assert_eq!(runs[0]["steps"].as_array().unwrap().len(), 5);
    assert_eq!(runs[0]["corrections"].as_array().unwrap().len(), 1);
    assert_eq!(runs[0]["signals"].as_array().unwrap().len(), 2);
    let text = serde_json::to_string(&runs).unwrap();
    assert!(!text.contains("sent"));
}

#[test]
fn action_and_sense_cannot_use_the_same_command() {
    let mut config = live();
    config.sense = config.action.clone();
    assert!(run(&config, &[step("same", Status::Confirmed)]).is_err());
}

#[test]
fn recorded_outputs_match_checked_in_fixtures() {
    let result = example().unwrap();
    let expected: serde_json::Value =
        serde_json::from_str(include_str!("../examples/live-loop-output.json")).unwrap();
    assert_eq!(serde_json::to_value(&result).unwrap(), expected);
    let golden: serde_json::Value =
        serde_json::from_str(include_str!("../examples/live-loop-golden.json")).unwrap();
    assert_eq!(
        serde_json::to_value(agent_kit::step::golden_runs(&result, None)).unwrap(),
        golden
    );
}
