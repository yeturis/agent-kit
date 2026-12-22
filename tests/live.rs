use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

use agent_kit::{
    learn::Environment,
    live::{Config, Event, Outcome, ProposalStatus, Signal, State},
};
use serde_json::{Value, json};

fn config() -> Config {
    serde_json::from_str(include_str!("../examples/live-eval.json")).unwrap()
}

fn event(id: &str, at: u64, cohort: &str, outcome: Outcome) -> Event {
    Event {
        id: id.into(),
        feature: "new-feature".into(),
        release: "v2".into(),
        at,
        cohort: BTreeMap::from([("tier".into(), cohort.into())]),
        outcome,
        signals: Vec::new(),
        judge_input: Some(json!({"request":"sanitized"})),
        case: None,
    }
}

fn ingest(state: &mut State, event: &Event) -> agent_kit::live::Decision {
    state
        .ingest::<fn(&Event) -> Result<Outcome, String>>(event, None)
        .unwrap()
}

fn dir() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "agent-kit-live-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn example(name: &str) -> String {
    format!("{}/examples/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn command(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agent-kit"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn success(dir: &Path, args: &[&str]) -> Value {
    let output = command(dir, args);
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn config_and_scope_fail_closed() {
    let mut config = config();
    config.validate().unwrap();
    config.sampling.representative = 1.1;
    assert!(State::new(config).is_err());
    let mut state = State::new(self::config()).unwrap();
    let mut event = event("e1", 1, "pro", Outcome::Pass);
    event.release = "v3".into();
    assert!(
        state
            .ingest::<fn(&Event) -> Result<Outcome, String>>(&event, None)
            .is_err()
    );
    assert_eq!(state.rolling.global.eligible, 0);
    let mut config = self::config();
    config.owner = "different".into();
    assert!(state.configure(config).is_err());
}

#[test]
fn stable_hash_sampling_and_idempotency_preserve_denominators() {
    let mut config = config();
    config.sampling.representative = 0.5;
    config.sampling.targeted = 0.0;
    let mut state = State::new(config).unwrap();
    let event = event("same", 1, "pro", Outcome::Pass);
    let first = ingest(&mut state, &event);
    let duplicate = ingest(&mut state, &event);
    assert!(duplicate.duplicate);
    assert_eq!(state.rolling.global.eligible, 1);
    let mut copy = State::new(self::config()).unwrap();
    copy.config.sampling.representative = 0.5;
    copy.config.sampling.targeted = 0.0;
    assert_eq!(
        first.representative,
        ingest(&mut copy, &event).representative
    );
    let mut changed = event.clone();
    changed.outcome = Outcome::Fail;
    assert!(
        state
            .ingest::<fn(&Event) -> Result<Outcome, String>>(&changed, None)
            .is_err()
    );
}

#[test]
fn rolling_counters_expire_as_signed_deltas_and_reject_late_events() {
    let mut config = config();
    config.retention_windows = 2;
    let mut state = State::new(config).unwrap();
    ingest(&mut state, &event("a", 1, "pro", Outcome::Pass));
    ingest(&mut state, &event("b", 2, "pro", Outcome::Fail));
    ingest(&mut state, &event("c", 120, "free", Outcome::Unknown));
    assert_eq!(state.rolling.global.eligible, 1);
    assert_eq!(state.rolling.global.passed, 0);
    assert_eq!(state.rolling.global.failed, 0);
    assert_eq!(state.rolling.global.unknown, 1);
    assert_eq!(state.rolling.cohorts.len(), 1);
    assert!(
        state
            .ingest::<fn(&Event) -> Result<Outcome, String>>(
                &event("late", 1, "pro", Outcome::Pass),
                None
            )
            .is_err()
    );
    assert!(!state.seen.contains_key("a"));
    ingest(
        &mut state,
        &event("old-but-retained", 60, "pro", Outcome::Pass),
    );
    assert_eq!(state.rolling.global.eligible, 2);
    assert_eq!(state.rolling.global.passed, 1);
}

#[test]
fn representative_reserve_and_targeted_budget_do_not_starve_each_other() {
    let mut config = config();
    config.sampling.representative = 1.0;
    config.sampling.targeted = 1.0;
    config.sampling.judge_budget = 3;
    config.sampling.representative_reserve = Some(1);
    config.coverage_floor_per_cohort = 0;
    config.sampling.coverage_reserve = None;
    let mut state = State::new(config).unwrap();
    assert_eq!(
        ingest(&mut state, &event("a", 1, "pro", Outcome::Pass)).judge,
        "selected"
    );
    assert_eq!(
        ingest(&mut state, &event("b", 2, "pro", Outcome::Pass)).judge,
        "budget_exhausted"
    );
    assert_eq!(
        ingest(&mut state, &event("c", 3, "pro", Outcome::Fail)).judge,
        "selected"
    );
    assert_eq!(
        ingest(&mut state, &event("d", 4, "pro", Outcome::Fail)).judge,
        "selected"
    );
    assert_eq!(
        ingest(&mut state, &event("e", 5, "pro", Outcome::Fail)).judge,
        "budget_exhausted"
    );
    assert_eq!(state.rolling.global.judge_selected, 3);
    assert_eq!(state.rolling.global.representative_judge, 1);
    assert_eq!(state.rolling.global.targeted_judge, 2);
    assert_eq!(state.rolling.global.judge_budget_skipped, 2);
}

#[test]
fn alerts_require_known_minimum_and_consecutive_windows_then_boost() {
    let mut state = State::new(config()).unwrap();
    ingest(&mut state, &event("a", 1, "pro", Outcome::Fail));
    assert!(
        ingest(&mut state, &event("b", 2, "pro", Outcome::Unknown))
            .alerts
            .is_empty()
    );
    ingest(&mut state, &event("c", 3, "pro", Outcome::Fail));
    ingest(&mut state, &event("d", 61, "pro", Outcome::Fail));
    let decision = ingest(&mut state, &event("e", 62, "pro", Outcome::Fail));
    assert!(!decision.alerts.is_empty());
    assert_eq!(decision.alerts[0].baseline, 0.1);
    assert_eq!(decision.alerts[0].boost_until, 2);
    let mut boosted = event("f", 63, "pro", Outcome::Fail);
    boosted.signals.push(Signal::UnseenToolPath);
    assert!(ingest(&mut state, &boosted).boosted);
    assert!(
        ingest(&mut state, &event("g", 64, "free", Outcome::Pass))
            .alerts
            .is_empty()
    );
}

#[test]
fn alert_streak_survives_repeated_events_and_late_window_repairs() {
    let mut config = config();
    config.alert_after_windows = 3;
    config.min_observations = 2;
    let mut state = State::new(config).unwrap();
    for (index, at) in [1, 2, 61, 62, 121, 122].iter().enumerate() {
        ingest(
            &mut state,
            &event(&format!("e{index}"), *at, "pro", Outcome::Fail),
        );
    }
    assert!(state.alerts.iter().any(|alert| alert.window == 2));
    let mut config = self::config();
    config.alert_after_windows = 3;
    config.min_observations = 2;
    let mut state = State::new(config).unwrap();
    ingest(&mut state, &event("old-one", 1, "pro", Outcome::Fail));
    for (index, at) in [61, 62, 121, 122].iter().enumerate() {
        ingest(
            &mut state,
            &event(&format!("n{index}"), *at, "pro", Outcome::Fail),
        );
    }
    assert!(state.alerts.is_empty());
    ingest(&mut state, &event("old-two", 2, "pro", Outcome::Fail));
    assert!(state.alerts.iter().any(|alert| alert.window == 2));
}

#[test]
fn approval_recovers_an_existing_exact_case_but_rejects_conflicts() {
    let mut state = State::new(config()).unwrap();
    let mut event = event("a", 1, "pro", Outcome::Fail);
    event.case = Some(serde_json::from_value(json!({"id":"live-failure","input":{"request":"sanitized"},"reference":{"end_state":"checkable"}})).unwrap());
    ingest(&mut state, &event);
    let mut env: Environment =
        serde_json::from_str(include_str!("../examples/learning-environment.json")).unwrap();
    let case = agent_kit::learn::Case {
        id: "live-failure".into(),
        kind: agent_kit::learn::CaseKind::Hard,
        input: json!({"request":"sanitized"}),
        reference: json!({"end_state":"checkable"}),
        source: Some("live-event:a".into()),
        golden_run_id: None,
    };
    env.cases.push(case.clone());
    state
        .approve("live-failure", &env.owner.clone(), &mut env)
        .unwrap();
    assert_eq!(
        state.proposals["live-failure"].status,
        ProposalStatus::Approved
    );
    state
        .approve("live-failure", &env.owner.clone(), &mut env)
        .unwrap();
    env.cases.last_mut().unwrap().reference = json!({"end_state":"different"});
    assert!(
        state
            .approve("live-failure", &env.owner.clone(), &mut env)
            .is_err()
    );
}

#[test]
fn proposals_require_owner_approval_and_do_not_touch_rubrics() {
    let mut state = State::new(config()).unwrap();
    let mut event = event("a", 1, "pro", Outcome::Fail);
    event.case = Some(serde_json::from_value(json!({"id":"live-failure","input":{"request":"sanitized"},"reference":{"end_state":"checkable"}})).unwrap());
    assert_eq!(
        ingest(&mut state, &event).proposal.as_deref(),
        Some("live-failure")
    );
    assert_eq!(
        state.proposals["live-failure"].status,
        ProposalStatus::Proposed
    );
    let mut env: Environment =
        serde_json::from_str(include_str!("../examples/learning-environment.json")).unwrap();
    assert!(state.approve("live-failure", "wrong", &mut env).is_err());
    assert_eq!(env.cases.len(), 3);
    state
        .approve("live-failure", &env.owner.clone(), &mut env)
        .unwrap();
    assert_eq!(env.cases.len(), 4);
    assert_eq!(env.rubric.len(), 3);
    assert_eq!(
        state.proposals["live-failure"].status,
        ProposalStatus::Approved
    );
    assert!(
        state
            .approve("live-failure", &env.owner.clone(), &mut env)
            .is_ok()
    );
}

#[test]
fn external_judge_is_optional_and_failure_is_explicit() {
    let mut config = config();
    config.sampling.representative = 1.0;
    let mut state = State::new(config).unwrap();
    let mut judge = |_: &Event| -> Result<Outcome, String> { Err("judge unavailable".into()) };
    let decision = state
        .ingest(&event("a", 1, "pro", Outcome::Pass), Some(&mut judge))
        .unwrap();
    assert_eq!(decision.judge, "failed");
    assert_eq!(decision.judge_error.as_deref(), Some("judge unavailable"));
    assert_eq!(state.rolling.global.judge_errors, 1);
    assert_eq!(state.rolling.global.judge_selected, 1);
}

#[test]
fn judge_failure_can_propose_a_case_and_prior_cohort_baseline_wins() {
    let mut config = config();
    config.sampling.representative = 1.0;
    let mut state = State::new(config).unwrap();
    ingest(&mut state, &event("base-a", 1, "pro", Outcome::Pass));
    ingest(&mut state, &event("base-b", 2, "pro", Outcome::Pass));
    let mut event = event("judge-failure", 61, "pro", Outcome::Pass);
    event.case = Some(serde_json::from_value(json!({"id":"judge-case","input":{"request":"sanitized"},"reference":{"end_state":"checkable"}})).unwrap());
    let mut judge = |_: &Event| -> Result<Outcome, String> { Ok(Outcome::Fail) };
    let decision = state.ingest(&event, Some(&mut judge)).unwrap();
    assert_eq!(decision.proposal.as_deref(), Some("judge-case"));
    assert_eq!(state.rolling.global.failed, 0);
    assert_eq!(state.rolling.global.judge_failed, 1);
    let mut state = State::new(self::config()).unwrap();
    ingest(&mut state, &self::event("base-a", 1, "pro", Outcome::Pass));
    ingest(&mut state, &self::event("base-b", 2, "pro", Outcome::Pass));
    ingest(&mut state, &self::event("now-a", 61, "pro", Outcome::Fail));
    let decision = ingest(&mut state, &self::event("now-b", 62, "pro", Outcome::Fail));
    assert!(decision.alerts.is_empty());
    ingest(
        &mut state,
        &self::event("next-a", 121, "pro", Outcome::Fail),
    );
    ingest(
        &mut state,
        &self::event("next-b", 122, "pro", Outcome::Fail),
    );
    assert_eq!(
        state
            .streaks
            .iter()
            .find(|(key, _)| key.contains("pro"))
            .unwrap()
            .1
            .consecutive,
        0
    );
}

#[test]
fn usage_floor_selects_quiet_cohorts_without_growing_with_traffic() {
    let mut config = config();
    config.sampling.representative = 0.0;
    config.sampling.targeted = 0.0;
    config.sampling.representative_reserve = Some(0);
    config.sampling.judge_budget = 20;
    config.sampling.coverage_reserve = Some(10);
    config.coverage_floor_per_cohort = 2;
    let mut state = State::new(config).unwrap();
    for (index, cohort) in ["pro", "pro", "pro", "free"].iter().enumerate() {
        let decision = ingest(
            &mut state,
            &event(&format!("e{index}"), index as u64, cohort, Outcome::Pass),
        );
        if index < 2 {
            assert!(decision.coverage_candidate);
            assert_eq!(decision.judge_reason.as_deref(), Some("coverage"));
        } else if index == 2 {
            assert!(!decision.coverage_candidate);
            assert_eq!(decision.judge, "not_sampled");
        } else {
            assert!(decision.coverage_candidate);
            assert_eq!(decision.judge_reason.as_deref(), Some("coverage"));
        }
    }
    assert_eq!(state.rolling.global.coverage_judge, 3);
    assert_eq!(state.rolling.global.coverage_candidates, 3);
    let status = state.status().unwrap();
    let coverage = status["coverage"].as_array().unwrap();
    assert!(
        coverage
            .iter()
            .any(|item| item["cohort"]["tier"] == "pro" && item["met"] == true)
    );
    assert!(
        coverage
            .iter()
            .any(|item| item["cohort"]["tier"] == "free" && item["met"] == false)
    );
}

#[test]
fn usage_coverage_is_bounded_and_does_not_consume_targeted_capacity() {
    let mut config = config();
    config.sampling.representative = 0.0;
    config.sampling.targeted = 1.0;
    config.sampling.representative_reserve = Some(0);
    config.sampling.judge_budget = 3;
    config.sampling.coverage_reserve = Some(1);
    config.coverage_floor_per_cohort = 2;
    let mut state = State::new(config).unwrap();
    assert_eq!(
        ingest(&mut state, &event("a", 1, "pro", Outcome::Pass))
            .judge_reason
            .as_deref(),
        Some("coverage")
    );
    assert_eq!(
        ingest(&mut state, &event("b", 2, "free", Outcome::Pass)).judge,
        "budget_exhausted"
    );
    assert_eq!(
        ingest(&mut state, &event("c", 3, "pro", Outcome::Fail))
            .judge_reason
            .as_deref(),
        Some("targeted")
    );
    assert_eq!(
        ingest(&mut state, &event("d", 4, "pro", Outcome::Fail))
            .judge_reason
            .as_deref(),
        Some("targeted")
    );
    assert_eq!(state.rolling.global.judge_selected, 3);
    assert_eq!(state.rolling.global.coverage_judge, 1);
    assert_eq!(state.rolling.global.targeted_judge, 2);
}

#[test]
fn expired_cohorts_free_capacity_before_new_events() {
    let mut config = config();
    config.max_cohorts = 1;
    config.retention_windows = 2;
    let mut state = State::new(config).unwrap();
    ingest(&mut state, &event("old", 1, "pro", Outcome::Pass));
    let new = event("new", 120, "free", Outcome::Pass);
    state.preflight(std::slice::from_ref(&new)).unwrap();
    ingest(&mut state, &new);
    assert_eq!(state.rolling.cohorts.len(), 1);
    assert!(state.cohort_keys.iter().any(|key| key.contains("free")));
}

#[test]
fn late_evidence_invalidates_obsolete_boosts_but_keeps_alert_history() {
    let mut config = config();
    config.alert_after_windows = 2;
    config.min_observations = 2;
    config.boost_windows = 2;
    config.cohort_baselines = vec![agent_kit::live::Baseline {
        cohort: BTreeMap::from([("tier".into(), "pro".into())]),
        failure_rate: 0.1,
    }];
    let mut state = State::new(config).unwrap();
    for (index, at) in [1, 2, 61, 62].iter().enumerate() {
        ingest(
            &mut state,
            &event(&format!("fail{index}"), *at, "pro", Outcome::Fail),
        );
    }
    assert!(
        state.boosts.contains_key("{\"tier\":\"pro\"}"),
        "boosts={:?} streaks={:?} alerts={:?}",
        state.boosts,
        state.streaks,
        state.alerts
    );
    assert!(!state.alerts.is_empty());
    for index in 0..8 {
        ingest(
            &mut state,
            &event(&format!("late{index}"), 3, "pro", Outcome::Pass),
        );
    }
    assert!(!state.boosts.contains_key("{\"tier\":\"pro\"}"));
    assert!(!state.alerts.is_empty());
}

#[test]
fn offline_cli_can_ingest_ndjson_persist_and_approve() {
    let dir = dir();
    let offline = success(&dir, &["live", "--example"]);
    assert_eq!(offline["status"]["rolling"]["global"]["eligible"], 6);
    let state = dir.join("state.json");
    let env = dir.join("environment.json");
    fs::copy(example("learning-environment.json"), &env).unwrap();
    let config = example("live-eval.json");
    let events = example("live-events.ndjson");
    success(
        &dir,
        &[
            "live",
            "init",
            "--config",
            &config,
            "--state",
            state.to_str().unwrap(),
        ],
    );
    let report = success(
        &dir,
        &[
            "live",
            "ingest",
            "--state",
            state.to_str().unwrap(),
            "--input",
            &events,
        ],
    );
    assert_eq!(report["processed"], 6);
    assert_eq!(report["decisions"][3]["proposal"], "live-pro-timeout");
    let status = success(
        &dir,
        &["live", "status", "--state", state.to_str().unwrap()],
    );
    assert_eq!(status["rolling"]["global"]["eligible"], 6);
    assert!(!status["alerts"].as_array().unwrap().is_empty());
    assert_eq!(status["proposals"][0]["status"], "proposed");
    let approval = success(
        &dir,
        &[
            "live",
            "approve",
            "live-pro-timeout",
            "--state",
            state.to_str().unwrap(),
            "--env",
            env.to_str().unwrap(),
            "--owner",
            "workflow-owner@example.invalid",
        ],
    );
    assert_eq!(approval["status"], "approved");
    let env: Environment = serde_json::from_slice(&fs::read(env).unwrap()).unwrap();
    assert_eq!(env.cases.len(), 4);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn cli_invokes_an_explicit_local_judge() {
    let dir = dir();
    let python = if Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
    {
        "python3"
    } else {
        "python"
    };
    let state = dir.join("state.json");
    let config = example("live-eval.json");
    let script = format!(
        "{}/tests/fixtures/live-judge.py",
        env!("CARGO_MANIFEST_DIR")
    );
    let input = dir.join("event.json");
    fs::write(
        &input,
        serde_json::to_vec(&event("judge-test", 1, "pro", Outcome::Fail)).unwrap(),
    )
    .unwrap();
    success(
        &dir,
        &[
            "live",
            "init",
            "--config",
            &config,
            "--state",
            state.to_str().unwrap(),
        ],
    );
    let mut value: Config = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    value.sampling.targeted = 1.0;
    let config = dir.join("config.json");
    fs::write(&config, serde_json::to_vec(&value).unwrap()).unwrap();
    success(
        &dir,
        &[
            "live",
            "configure",
            "--config",
            config.to_str().unwrap(),
            "--state",
            state.to_str().unwrap(),
        ],
    );
    let report = success(
        &dir,
        &[
            "live",
            "ingest",
            "--state",
            state.to_str().unwrap(),
            "--input",
            input.to_str().unwrap(),
            "--judge",
            python,
            "--judge-arg",
            &script,
        ],
    );
    assert_eq!(report["decisions"][0]["judge"], "judged");
    assert_eq!(report["decisions"][0]["judge_verdict"], "pass");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_batch_is_preflighted_before_any_judge_call() {
    let dir = dir();
    let python = if Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
    {
        "python3"
    } else {
        "python"
    };
    let state = dir.join("state.json");
    let config = example("live-eval.json");
    let script = format!(
        "{}/tests/fixtures/live-judge.py",
        env!("CARGO_MANIFEST_DIR")
    );
    let marker = dir.join("marker.txt");
    let input = dir.join("events.json");
    let mut invalid = event("invalid", 2, "pro", Outcome::Fail);
    invalid.release = "wrong".into();
    fs::write(
        &input,
        serde_json::to_vec(&vec![event("valid", 1, "pro", Outcome::Fail), invalid]).unwrap(),
    )
    .unwrap();
    success(
        &dir,
        &[
            "live",
            "init",
            "--config",
            &config,
            "--state",
            state.to_str().unwrap(),
        ],
    );
    let output = command(
        &dir,
        &[
            "live",
            "ingest",
            "--state",
            state.to_str().unwrap(),
            "--input",
            input.to_str().unwrap(),
            "--judge",
            python,
            "--judge-arg",
            &script,
            "--judge-arg",
            marker.to_str().unwrap(),
        ],
    );
    assert!(!output.status.success());
    assert!(!marker.exists());
    let state: State = serde_json::from_slice(&fs::read(state).unwrap()).unwrap();
    assert_eq!(state.rolling.global.judge_selected, 0);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn judge_timeout_covers_blocked_stdin() {
    let python = if Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
    {
        "python3"
    } else {
        "python"
    };
    let script = format!(
        "{}/tests/fixtures/live-judge.py",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut event = event("large", 1, "pro", Outcome::Fail);
    event.judge_input = Some(json!({"request":"x".repeat(1_000_000)}));
    let start = std::time::Instant::now();
    let error =
        agent_kit::live::judge_command(Path::new(python), &[script, "sleep".into()], 100, &event)
            .unwrap_err();
    assert!(error.contains("timed out"), "{error}");
    assert!(start.elapsed() < std::time::Duration::from_secs(3));
}

#[test]
fn judge_reservation_is_recorded_before_result_and_is_idempotent() {
    let mut config = config();
    config.sampling.targeted = 1.0;
    let mut state = State::new(config).unwrap();
    let event = event("pending", 1, "pro", Outcome::Fail);
    assert_eq!(ingest(&mut state, &event).judge, "selected");
    assert_eq!(
        state.status().unwrap()["pending_judges"],
        json!(["pending"])
    );
    state.record_judge(&event, Ok(Outcome::Pass)).unwrap();
    state.record_judge(&event, Ok(Outcome::Pass)).unwrap();
    assert_eq!(state.rolling.global.judge_selected, 1);
    assert_eq!(state.rolling.global.judge_passed, 1);
    assert_eq!(state.status().unwrap()["pending_judges"], json!([]));
}
