use agent_affective_telemetry::*;

fn replay() -> Replay {
    parse_replay(EXAMPLE).unwrap()
}

#[test]
fn synthetic_example_distinguishes_affect_from_generic_and_ordinary() {
    let result = shadow(&replay(), &Config::default()).unwrap();
    assert_eq!(result.synthetic, Some(true));
    assert_eq!(result.gate, "not_evaluated_shadow_only");
    assert_eq!(result.report.eligible_steps, 6);
    assert_eq!(result.report.labeled_failures, 1);
    assert_eq!(result.report.severe_failures, 1);
    assert_eq!(result.report.arms["baseline"].suggestions, 0);
    assert_eq!(result.report.arms["ordinary"].early_failures, 0);
    assert_eq!(result.report.arms["generic"].early_failures, 0);
    assert_eq!(result.report.arms["affect"].early_failures, 1);
    assert_eq!(result.report.arms["affect"].early_recall, Some(1.0));
    assert_eq!(
        result.report.arms["affect"].false_suggestions_per_100,
        Some(0.0)
    );
    assert_eq!(
        result.decisions["affect"][1].suggestion,
        Suggestion::SuggestReview
    );
    assert_eq!(result.decisions["affect"][1].score, Some(0.8));
    assert_eq!(result.decisions["affect"][3].state, State::Unavailable);
    assert_eq!(result.decisions["affect"][4].score, None);
}

#[test]
fn shuffled_control_is_repeatable_and_does_not_reuse_the_original_alignment() {
    let replay = replay();
    let result = shadow(&replay, &Config::default()).unwrap();
    assert_eq!(result.report.arms["shuffled"].early_failures, 0);
    let repeat = shadow(&replay, &Config::default()).unwrap();
    assert_eq!(
        serde_json::to_value(result).unwrap(),
        serde_json::to_value(repeat).unwrap()
    );
}

#[test]
fn feature_names_may_reorder_but_incompatible_versions_reset_the_baseline() {
    let mut input = replay();
    input.steps[1]
        .capture
        .affect
        .as_mut()
        .unwrap()
        .names
        .reverse();
    input.steps[1]
        .capture
        .affect
        .as_mut()
        .unwrap()
        .values
        .reverse();
    let result = shadow(&input, &Config::default()).unwrap();
    assert_eq!(result.decisions["affect"][1].score, Some(0.8));
    input.steps[1].capture.extractor_version = "other".into();
    let result = shadow(&input, &Config::default()).unwrap();
    assert_eq!(result.decisions["affect"][1].score, None);
}

#[test]
fn missing_features_are_unavailable_not_neutral() {
    let mut input = replay();
    input.steps[1].capture.affect = None;
    let result = shadow(&input, &Config::default()).unwrap();
    assert_eq!(result.decisions["affect"][1].state, State::Unavailable);
    assert_eq!(result.decisions["affect"][1].score, None);
    input.steps[1].capture.generic = None;
    assert!(
        shadow(&input, &Config::default())
            .unwrap_err()
            .contains("must provide")
    );
}

#[test]
fn rejects_invalid_inputs_and_duplicate_failure_markers() {
    let mut input = replay();
    input.steps[0].capture.affect.as_mut().unwrap().values[0] = f64::NAN;
    assert!(
        shadow(&input, &Config::default())
            .unwrap_err()
            .contains("finite")
    );
    let mut input = replay();
    input.steps[0].capture.step_id = input.steps[1].capture.step_id.clone();
    assert!(
        shadow(&input, &Config::default())
            .unwrap_err()
            .contains("duplicate step")
    );
    let mut input = replay();
    input.steps[2]
        .label
        .as_mut()
        .unwrap()
        .first_confirmed_failure = false;
    assert!(
        shadow(&input, &Config::default())
            .unwrap_err()
            .contains("first_confirmed_failure")
    );
    let config = Config {
        review_threshold: 0.2,
        ..Config::default()
    };
    assert!(
        shadow(&replay(), &config)
            .unwrap_err()
            .contains("review_threshold")
    );
}

#[test]
fn suggestions_on_success_are_false_unless_within_the_labeled_failure_horizon() {
    let mut input = replay();
    input.steps[1].label.as_mut().unwrap().failure_id = None;
    let result = shadow(&input, &Config::default()).unwrap();
    assert_eq!(result.report.arms["affect"].false_suggestions, 1);
    assert_eq!(result.report.arms["affect"].early_failures, 0);
    assert_eq!(result.report.arms["affect"].detected_failures, 1);
    assert_eq!(result.report.arms["affect"].missed_failures, 0);
}

#[test]
fn interleaved_runs_do_not_count_another_runs_steps_in_the_horizon() {
    let mut input = replay();
    let other = input.steps.remove(3);
    input.steps.insert(2, other);
    let config = Config {
        lookahead_steps: 1,
        ..Config::default()
    };
    let result = shadow(&input, &config).unwrap();
    assert_eq!(result.report.arms["affect"].early_failures, 1);
}

#[test]
fn parses_ndjson_and_array_without_claiming_synthetic_origin() {
    let replay = replay();
    let lines = replay
        .steps
        .iter()
        .map(|step| serde_json::to_string(step).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    let parsed = parse_replay(&lines).unwrap();
    assert_eq!(parsed.synthetic, None);
    assert_eq!(shadow(&parsed, &Config::default()).unwrap().synthetic, None);
    let array = serde_json::to_string(&replay.steps).unwrap();
    assert_eq!(parse_replay(&array).unwrap().steps.len(), 6);
    assert!(serde_json::from_str::<serde_json::Value>(SCHEMA).is_ok());
}

#[test]
fn ordinary_suggestions_do_not_overwrite_feature_evidence() {
    let mut input = replay();
    input.steps[1].capture.tool_error = Some(true);
    let result = shadow(&input, &Config::default()).unwrap();
    assert_eq!(
        result.decisions["ordinary"][1].suggestion,
        Suggestion::SuggestCheck
    );
    assert_eq!(
        result.decisions["affect"][1].suggestion,
        Suggestion::SuggestReview
    );
    assert_eq!(
        result.decisions["affect"][1].reason,
        "affect shift reached the configured threshold"
    );
}

#[test]
fn cli_exposes_schema_and_shadow_without_network() {
    let binary = env!("CARGO_BIN_EXE_agent-affective-telemetry");
    let output = std::process::Command::new(binary)
        .args(["schema"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let schema: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(schema["properties"]["schema"]["const"], REPLAY_SCHEMA);
    let output = std::process::Command::new(binary)
        .args(["shadow", "--example"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["gate"], "not_evaluated_shadow_only");
    assert_eq!(result["report"]["arms"]["affect"]["early_failures"], 1);
}
