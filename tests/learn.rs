use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

use agent_kit::learn::*;
use serde_json::{Value, json};

fn data(name: &str) -> String {
    format!("{}/examples/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn load<T: serde::de::DeserializeOwned>(name: &str) -> T {
    serde_json::from_slice(&fs::read(data(name)).unwrap()).unwrap()
}

fn environment() -> Environment {
    load("learning-environment.json")
}

fn baseline() -> Results {
    load("learning-baseline.json")
}

fn candidate() -> Results {
    load("learning-candidate.json")
}

fn proposal() -> Proposal {
    load("learning-proposal.json")
}

fn test_dir() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "agent-kit-learn-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agent-kit"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn output(dir: &Path, args: &[&str]) -> Value {
    let output = run(dir, args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn native(pass: bool) -> Value {
    json!([{
        "run_id":"native-normal",
        "pass":pass,
        "assertions":[
            {"assertion":"A1-dag-order","pass":pass},
            {"assertion":"A2-schema-grounding","pass":pass}
        ]
    }])
}

fn legacy_genesis(ledger: &mut Ledger) {
    use sha2::Digest;
    let mut prev = "genesis".to_string();
    for event in &mut ledger.events {
        event.prev = prev.clone();
        event.hash = format!(
            "sha256:{:x}",
            sha2::Sha256::digest(
                serde_json::to_vec(&json!([
                    event.prev,
                    event.seq,
                    event.at,
                    event.change,
                    event.kind,
                    event.data
                ]))
                .unwrap()
            )
        );
        prev.clone_from(&event.hash);
    }
}

#[test]
fn environment_validation_snapshot_and_drift() {
    let mut environment = environment();
    let check = validate_environment(&environment);
    assert!(check.valid, "{:?}", check.errors);
    assert_eq!(check.warnings.len(), 1);
    assert_eq!(snapshot(&environment)["hard_cases"], 1);
    assert_eq!(snapshot(&environment)["real_write_tools"], json!([]));
    let digest = check.digest;
    environment.owner = "another owner".into();
    assert_ne!(environment_digest(&environment), digest);
    environment.cases[0].reference = Value::Null;
    assert!(!validate_environment(&environment).valid);
    let mut environment = self::environment();
    environment.tools[0].mode = ToolMode::Real;
    environment.tools[0].writes = true;
    assert!(
        validate_environment(&environment)
            .errors
            .iter()
            .any(|e| e.contains("approval"))
    );
}

#[test]
fn results_require_snapshot_case_and_expert_label_integrity() {
    let env = environment();
    let mut results = baseline();
    check_results(&env, &results).unwrap();
    results.environment_digest = "sha256:bad".into();
    assert!(
        check_results(&env, &results)
            .unwrap_err()
            .contains("snapshot")
    );
    let mut results = baseline();
    results.runs[0].cases[0].case_id = "missing".into();
    assert!(
        check_results(&env, &results)
            .unwrap_err()
            .contains("unknown")
    );
    let mut results = baseline();
    results.expert_labels.push(results.expert_labels[0].clone());
    assert!(
        check_results(&env, &results)
            .unwrap_err()
            .contains("duplicate")
    );
}

#[test]
fn real_gain_beats_noise_and_regressions_block_promotion() {
    let env = environment();
    let mut baseline = baseline();
    let mut candidate = candidate();
    let thresholds = Thresholds {
        min_gain: 0.25,
        min_judge_agreement: Some(0.8),
        ..Default::default()
    };
    let evaluation = compare(&env, &baseline, &candidate, &thresholds).unwrap();
    assert!(evaluation.eligible, "{:?}", evaluation.reasons);
    assert_eq!(evaluation.gain, 0.3333);
    assert_eq!(evaluation.fixed, ["conflict"]);
    assert_eq!(
        evaluation.baseline.judge_agreement.as_ref().unwrap().rate,
        Some(1.0)
    );
    assert_eq!(evaluation.baseline.cost_per_success, Some(0.105));
    baseline.runs[0].cases[0].cost = None;
    assert_eq!(summarize(&env, &baseline).unwrap().cost_per_success, None);
    candidate.runs[0].cases[0]
        .verdicts
        .insert("must-hold".into(), Verdict::Fail);
    let evaluation = compare(&env, &self::baseline(), &candidate, &thresholds).unwrap();
    assert!(!evaluation.eligible);
    assert_eq!(evaluation.critical_regressions, ["normal"]);
}

#[test]
fn noise_missing_cases_unknown_and_cost_objective_are_explicit() {
    let env = environment();
    let mut baseline = baseline();
    let candidate = candidate();
    baseline.runs[0].cases.pop();
    let summary = summarize(&env, &baseline).unwrap();
    assert!(summary.unknown_rate > 0.0);
    assert_eq!(summary.observed_cases, 8);
    assert_eq!(summary.confirmed_successes, 6);
    assert_eq!(summary.consistency_eligible, 6);
    assert_eq!(summary.consistency_total, 9);
    let thresholds = Thresholds {
        objective: Objective::Cost,
        ..Default::default()
    };
    let cost = compare(&env, &baseline, &candidate, &thresholds).unwrap();
    assert!(!cost.eligible);
    assert!(
        cost.reasons
            .iter()
            .any(|r| r.contains("cost reported for both"))
    );
    assert!(
        compare(&env, &self::baseline(), &candidate, &thresholds)
            .unwrap()
            .eligible
    );
    assert!(
        !compare(
            &env,
            &self::baseline(),
            &self::baseline(),
            &Thresholds::default()
        )
        .unwrap()
        .eligible
    );
}

#[test]
fn ledger_is_hash_chained_and_promotion_and_rollback_are_gated() {
    let env = environment();
    let proposal = proposal();
    let mut ledger = Ledger::new(&env.id);
    assert!(ledger.promote(&proposal.id, 2).is_err());
    ledger.propose(&proposal, 10).unwrap();
    assert!(ledger.propose(&proposal, 11).is_err());
    let evaluation = ledger
        .evaluate(&proposal.id, &env, &baseline(), &candidate(), 20)
        .unwrap();
    assert!(evaluation.eligible);
    ledger.promote(&proposal.id, 30).unwrap();
    assert_eq!(ledger.frontier(), ["retry-fix"]);
    assert_eq!(
        ledger.status().unwrap()["median_hours_gap_to_verified_fix"],
        json!(0.0056)
    );
    assert!(ledger.rollback(&proposal.id, "", 31).is_err());
    ledger.rollback(&proposal.id, "new evidence", 40).unwrap();
    assert!(ledger.frontier().is_empty());
    assert_eq!(ledger.events.len(), 4);
    assert_eq!(ledger.events[1].prev, ledger.events[0].hash);
    ledger.verify().unwrap();
    ledger.events[0].data["hypothesis"] = json!("tampered");
    assert!(ledger.verify().unwrap_err().contains("modified"));
}

#[test]
fn ledger_binds_environment_baseline_and_time() {
    let env = environment();
    let mut ledger = Ledger::new(&env.id);
    let proposal = proposal();
    ledger.propose(&proposal, 10).unwrap();
    let mut unrelated = baseline();
    unrelated.candidate = "unrelated".into();
    assert!(
        ledger
            .evaluate(&proposal.id, &env, &unrelated, &candidate(), 20)
            .unwrap_err()
            .contains("rollback target")
    );
    assert!(
        ledger
            .evaluate(&proposal.id, &env, &baseline(), &candidate(), 9)
            .unwrap_err()
            .contains("earlier")
    );
    ledger.environment = "different".into();
    assert!(ledger.verify().unwrap_err().contains("chain broken"));
}

#[test]
fn interleaved_promotion_uses_the_requested_evaluation_and_zero_cost_is_valid() {
    let env = environment();
    let mut proposal = proposal();
    proposal.thresholds.max_cost_per_success = Some(0.0);
    let mut ledger = Ledger::new(&env.id);
    ledger.propose(&proposal, 10).unwrap();
    let mut candidate = candidate();
    for run in &mut candidate.runs {
        for case in &mut run.cases {
            case.cost = Some(0.0);
        }
    }
    ledger
        .evaluate(&proposal.id, &env, &baseline(), &candidate, 20)
        .unwrap();
    let mut other = proposal.clone();
    other.id = "other".into();
    other.rollback_to = "baseline".into();
    ledger.propose(&other, 30).unwrap();
    assert_eq!(ledger.evaluation(&proposal.id).unwrap().change, proposal.id);
    assert!(ledger.promote(&proposal.id, 40).is_ok());
}

#[test]
fn frontier_supersedes_prior_changes_and_rollback_restores_them() {
    let env = environment();
    let mut ledger = Ledger::new(&env.id);
    let mut first = proposal();
    first.id = "first".into();
    ledger.propose(&first, 10).unwrap();
    let mut first_candidate = candidate();
    first_candidate.candidate = "first".into();
    ledger
        .evaluate("first", &env, &baseline(), &first_candidate, 20)
        .unwrap();
    ledger.promote("first", 30).unwrap();
    assert_eq!(ledger.frontier(), ["first"]);
    let mut second = proposal();
    second.id = "second".into();
    second.rollback_to = "first".into();
    second.thresholds.objective = Objective::Cost;
    second.thresholds.min_gain = 0.0;
    ledger.propose(&second, 40).unwrap();
    let mut second_baseline = candidate();
    second_baseline.candidate = "first".into();
    let mut second_candidate = candidate();
    second_candidate.candidate = "second".into();
    for run in &mut second_candidate.runs {
        for case in &mut run.cases {
            case.cost = Some(0.01);
        }
    }
    ledger
        .evaluate("second", &env, &second_baseline, &second_candidate, 50)
        .unwrap();
    ledger.promote("second", 60).unwrap();
    assert_eq!(ledger.frontier(), ["second"]);
    assert!(ledger.rollback("first", "superseded", 65).is_err());
    let mut third = proposal();
    third.id = "third".into();
    third.rollback_to = "first".into();
    ledger.propose(&third, 70).unwrap();
    let mut third_candidate = candidate();
    third_candidate.candidate = "third".into();
    assert!(
        ledger
            .evaluate("third", &env, &second_baseline, &third_candidate, 80)
            .unwrap_err()
            .contains("frontier")
    );
    ledger.rollback("second", "restore prior", 90).unwrap();
    assert_eq!(ledger.frontier(), ["first"]);
}

#[test]
fn promotion_rechecks_frontier_after_another_change_promotes() {
    let env = environment();
    let mut ledger = Ledger::new(&env.id);
    for (id, at) in [("first", 10), ("second", 20)] {
        let mut proposal = proposal();
        proposal.id = id.into();
        ledger.propose(&proposal, at).unwrap();
        let mut candidate = candidate();
        candidate.candidate = id.into();
        ledger
            .evaluate(id, &env, &baseline(), &candidate, at + 1)
            .unwrap();
    }
    ledger.promote("first", 30).unwrap();
    assert!(
        ledger
            .promote("second", 40)
            .unwrap_err()
            .contains("frontier")
    );
}

#[test]
fn legacy_genesis_is_verifiable_and_migratable_without_losing_identity() {
    let env = environment();
    let mut ledger = Ledger::new(&env.id);
    ledger.propose(&proposal(), 10).unwrap();
    legacy_genesis(&mut ledger);
    ledger.verify().unwrap();
    let mut tampered = ledger.clone();
    tampered.environment = "different".into();
    assert!(tampered.verify().is_err());
    assert!(ledger.migrate().unwrap());
    assert!(!ledger.migrate().unwrap());
    ledger.verify().unwrap();
    assert_ne!(ledger.events[0].prev, "genesis");
    assert_eq!(ledger.schema, LEDGER_SCHEMA);
}

#[test]
fn legacy_timestamp_inversions_migrate_without_allowing_new_inversions() {
    let env = environment();
    let mut ledger = Ledger::new(&env.id);
    ledger.propose(&proposal(), 20).unwrap();
    ledger
        .evaluate(&proposal().id, &env, &baseline(), &candidate(), 30)
        .unwrap();
    ledger.events[1].at = 10;
    legacy_genesis(&mut ledger);
    ledger.verify().unwrap();
    let mut tampered = ledger.clone();
    tampered.environment = "different".into();
    assert!(tampered.verify().is_err());
    assert!(ledger.migrate().unwrap());
    assert!(!ledger.migrate().unwrap());
    ledger.verify().unwrap();
    assert_ne!(ledger.events[0].prev, "genesis");
    assert_eq!(ledger.events[0].at, 20);
    assert_eq!(ledger.events[1].at, 10);
    let mut tampered = ledger.clone();
    tampered.schema = LEDGER_SCHEMA.into();
    assert!(tampered.verify().is_err());
    let mut tampered = ledger.clone();
    tampered.events[1].at = 21;
    assert!(tampered.verify().is_err());
    assert!(
        ledger
            .promote(&proposal().id, 19)
            .unwrap_err()
            .contains("earlier")
    );
    ledger.promote(&proposal().id, 20).unwrap();
    ledger.verify().unwrap();
    ledger
        .rollback(&proposal().id, "restore baseline", 21)
        .unwrap();
    ledger.verify().unwrap();
    let mut tampered = ledger.clone();
    tampered.events[2].at = 19;
    assert!(tampered.verify().is_err());
}

#[test]
fn cli_verifies_and_migrates_legacy_timestamp_inversions() {
    let dir = test_dir();
    let path = dir.join("ledger.json");
    let env = environment();
    let mut ledger = Ledger::new(&env.id);
    ledger.propose(&proposal(), 20).unwrap();
    ledger
        .evaluate(&proposal().id, &env, &baseline(), &candidate(), 30)
        .unwrap();
    ledger.events[1].at = 10;
    legacy_genesis(&mut ledger);
    fs::write(&path, serde_json::to_vec(&ledger).unwrap()).unwrap();
    let args = |command| ["change", command, "--ledger", path.to_str().unwrap()];
    output(
        &dir,
        &["change", "status", "--ledger", path.to_str().unwrap()],
    );
    let migrated = output(&dir, &args("migrate"));
    assert_eq!(migrated["migrated"], true);
    assert_eq!(output(&dir, &args("migrate"))["migrated"], false);
    let stored: Ledger = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(stored.events[1].at, 10);
    stored.verify().unwrap();
    let failed = run(
        &dir,
        &[
            "change",
            "promote",
            &proposal().id,
            "--ledger",
            path.to_str().unwrap(),
            "--at",
            "19",
        ],
    );
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("earlier"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn migration_preserves_legacy_timestamps_recovering_below_an_old_maximum() {
    let env = environment();
    let mut ledger = Ledger::new(&env.id);
    ledger.propose(&proposal(), 20).unwrap();
    ledger
        .evaluate(&proposal().id, &env, &baseline(), &candidate(), 30)
        .unwrap();
    ledger.promote(&proposal().id, 40).unwrap();
    ledger.events[1].at = 10;
    ledger.events[2].at = 15;
    legacy_genesis(&mut ledger);
    ledger.verify().unwrap();
    assert!(ledger.migrate().unwrap());
    ledger.verify().unwrap();
    assert_eq!(ledger.events[2].at, 15);
    assert!(
        ledger
            .rollback(&proposal().id, "restore", 19)
            .unwrap_err()
            .contains("earlier")
    );
    ledger.rollback(&proposal().id, "restore", 20).unwrap();
    ledger.verify().unwrap();
}

#[test]
fn concurrent_cli_proposals_do_not_lose_events() {
    use std::process::Command;
    let dir = test_dir();
    let ledger = dir.join("ledger.json");
    let first = dir.join("first.json");
    let second = dir.join("second.json");
    let mut proposal = proposal();
    fs::write(&first, serde_json::to_vec(&proposal).unwrap()).unwrap();
    proposal.id = "other".into();
    fs::write(&second, serde_json::to_vec(&proposal).unwrap()).unwrap();
    let args = |path: &Path| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_agent-kit"));
        command.current_dir(&dir).args([
            "change",
            "propose",
            path.to_str().unwrap(),
            "--ledger",
            ledger.to_str().unwrap(),
            "--at",
            "10",
        ]);
        command.stdout(std::process::Stdio::null());
        command
    };
    let mut one = args(&first).spawn().unwrap();
    let mut two = args(&second).spawn().unwrap();
    assert!(one.wait().unwrap().success());
    assert!(two.wait().unwrap().success());
    let ledger: Ledger = serde_json::from_slice(&fs::read(ledger).unwrap()).unwrap();
    ledger.verify().unwrap();
    assert_eq!(ledger.events.len(), 2);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_evaluation_cannot_be_promoted_or_expired() {
    let env = environment();
    let mut proposal = proposal();
    proposal.expires_at = Some(15);
    let mut ledger = Ledger::new(&env.id);
    ledger.propose(&proposal, 10).unwrap();
    assert!(
        ledger
            .evaluate(&proposal.id, &env, &baseline(), &candidate(), 16)
            .is_err()
    );
    proposal.expires_at = None;
    let mut ledger = Ledger::new(&env.id);
    ledger.propose(&proposal, 10).unwrap();
    ledger
        .evaluate(&proposal.id, &env, &baseline(), &baseline(), 20)
        .unwrap_err();
    let mut unchanged = candidate();
    unchanged.runs = baseline().runs;
    unchanged.expert_labels = baseline().expert_labels;
    ledger
        .evaluate(&proposal.id, &env, &baseline(), &unchanged, 20)
        .unwrap();
    assert!(
        ledger
            .promote(&proposal.id, 30)
            .unwrap_err()
            .contains("did not pass")
    );
}

#[test]
fn classifier_prioritizes_the_first_meaningful_defect() {
    let mut trace: Trace = load("learning-trace.json");
    assert_eq!(classify(&trace).layer, Some(Layer::Workflow));
    assert_eq!(classify(&trace).levers, [Lever::Workflow, Lever::Context]);
    trace.steps[0].ok = Some(false);
    assert_eq!(classify(&trace).layer, Some(Layer::Environment));
    trace.steps[0].ok = None;
    assert_eq!(classify(&trace).layer, Some(Layer::Observability));
    trace.trace_id = None;
    assert_eq!(classify(&trace).layer, Some(Layer::Observability));
    let mut trace: Trace = load("learning-trace.json");
    trace.steps[1].error = Some("timeout".into());
    assert_eq!(classify(&trace).layer, Some(Layer::Operational));
}

#[test]
fn native_golden_results_map_explicit_and_conventional_assertions() {
    let mut env = environment();
    env.cases[0].golden_run_id = Some("native-normal".into());
    let results = import_golden(&env, "retry-fix", &[("run-1".into(), native(true))]).unwrap();
    assert_eq!(results.runs[0].cases[0].case_id, "normal");
    assert_eq!(
        results.runs[0].cases[0].verdicts["must-hold"],
        Verdict::Pass
    );
    assert_eq!(
        results.runs[0].cases[0].verdicts["exact-outcome"],
        Verdict::Pass
    );
    assert!(
        !results.runs[0].cases[0]
            .verdicts
            .contains_key("expert-quality")
    );
    assert_eq!(results.runs[0].cases[0].cost, None);
    assert!(
        import_golden(
            &env,
            "retry-fix",
            &[
                ("run-1".into(), native(true)),
                ("run-1".into(), native(true))
            ]
        )
        .is_err()
    );
    env.rubric[0].golden_assertion = Some("A7".into());
    assert!(
        validate_environment(&env)
            .errors
            .iter()
            .any(|e| e.contains("Golden"))
    );
}

#[test]
fn cli_complete_offline_loop_and_native_import() {
    let dir = test_dir();
    let env_path = dir.join("environment.json");
    let ledger = dir.join("ledger.json");
    let proposal = data("learning-proposal.json");
    let base = data("learning-baseline.json");
    let candidate = data("learning-candidate.json");
    let source = data("learning-environment.json");
    let output = output(
        &dir,
        &[
            "env",
            "init",
            "pilot",
            "--owner",
            "team",
            "--output",
            env_path.to_str().unwrap(),
        ],
    );
    assert_eq!(output["id"], "pilot");
    let again = run(
        &dir,
        &[
            "env",
            "init",
            "pilot",
            "--owner",
            "team",
            "--output",
            env_path.to_str().unwrap(),
        ],
    );
    assert!(!again.status.success());
    let value = output_value(&dir, &["env", "snapshot", &source]);
    assert_eq!(value["cases"], 3);
    let value = output_value(&dir, &["classify", &data("learning-trace.json")]);
    assert_eq!(value["layer"], "workflow");
    let report = output_value(
        &dir,
        &[
            "report",
            "--env",
            &source,
            "--results",
            &base,
            "--results",
            &candidate,
        ],
    );
    assert_eq!(report["results"].as_array().unwrap().len(), 2);
    output_value(
        &dir,
        &[
            "change",
            "propose",
            &proposal,
            "--ledger",
            ledger.to_str().unwrap(),
            "--at",
            "10",
        ],
    );
    let value = output_value(
        &dir,
        &[
            "change",
            "evaluate",
            "retry-fix",
            "--env",
            &source,
            "--ledger",
            ledger.to_str().unwrap(),
            "--baseline",
            &base,
            "--candidate",
            &candidate,
            "--at",
            "20",
        ],
    );
    assert_eq!(value["eligible"], true);
    let mut interleaved = self::proposal();
    interleaved.id = "other".into();
    let interleaved_path = dir.join("interleaved.json");
    fs::write(&interleaved_path, serde_json::to_vec(&interleaved).unwrap()).unwrap();
    output_value(
        &dir,
        &[
            "change",
            "propose",
            interleaved_path.to_str().unwrap(),
            "--ledger",
            ledger.to_str().unwrap(),
            "--at",
            "25",
        ],
    );
    output_value(
        &dir,
        &[
            "change",
            "promote",
            "retry-fix",
            "--env",
            &source,
            "--ledger",
            ledger.to_str().unwrap(),
            "--at",
            "30",
        ],
    );
    let value = output_value(
        &dir,
        &["change", "status", "--ledger", ledger.to_str().unwrap()],
    );
    assert_eq!(value["frontier"], json!(["retry-fix"]));
    let value = output_value(
        &dir,
        &[
            "report",
            "--env",
            &source,
            "--ledger",
            ledger.to_str().unwrap(),
            "--results",
            &candidate,
        ],
    );
    assert_eq!(value["ledger"]["counts"]["promoted"], 1);
    let native = dir.join("native.json");
    fs::write(&native, serde_json::to_vec(&self::native(true)).unwrap()).unwrap();
    let spec = format!("run-1={}", native.display());
    let value = output_value(
        &dir,
        &[
            "env",
            "import",
            &source,
            "--candidate",
            "retry-fix",
            "--golden",
            &spec,
        ],
    );
    assert_eq!(
        value["runs"][0]["cases"][0]["verdicts"]["must-hold"],
        "pass"
    );
    fs::remove_dir_all(dir).unwrap();
}

fn output_value(dir: &Path, args: &[&str]) -> Value {
    output(dir, args)
}

#[test]
fn reports_keep_missing_evidence_visible() {
    let env = environment();
    let mut results = baseline();
    for run in &mut results.runs {
        run.cases[0].verdicts = BTreeMap::new();
    }
    results.expert_labels.clear();
    let summary = summarize(&env, &results).unwrap();
    assert!(summary.unknown_rate > 0.0);
    assert!(summary.judge_agreement.is_none());
    assert!(summary.cost_per_success.is_some());
    assert_eq!(summary.consistency_eligible, 5);
}
