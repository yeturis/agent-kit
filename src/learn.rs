//! Learning loop: an owned environment record per workflow, results scoring,
//! a hash-chained change ledger, first-defect classification, and reporting.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const ENVIRONMENT_SCHEMA: &str = "agent-kit/environment/v1";
pub const RESULTS_SCHEMA: &str = "agent-kit/results/v1";
pub const LEDGER_SCHEMA: &str = "agent-kit/ledger/v1";
// The suffix bounds grandfathered history; new events must still be monotonic.
const LEGACY_TIMESTAMP_SCHEMA: &str = "agent-kit/ledger/v1-legacy-timestamps/";
pub const RECOMMENDED_MIN_CASES: usize = 20;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Critical,
    Major,
    Minor,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Grader {
    Deterministic,
    Classifier,
    Judge,
    AgenticJudge,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CaseKind {
    Representative,
    Hard,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ToolMode {
    #[serde(rename = "none")]
    NoTool,
    Mock,
    Shim,
    Real,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    pub objective: String,
    pub starts: String,
    pub ends: String,
    pub success_outcome: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Criterion {
    pub id: String,
    pub statement: String,
    pub severity: Severity,
    pub weight: f64,
    pub grader: Grader,
    #[serde(default)]
    pub golden_assertion: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub id: String,
    pub kind: CaseKind,
    pub input: Value,
    pub reference: Value,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub golden_run_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    pub name: String,
    pub mode: ToolMode,
    pub writes: bool,
    #[serde(default)]
    pub approval: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PolicySource {
    pub id: String,
    pub source: String,
}

/// One consequential workflow: who owns it, what good means, the cases it is
/// judged on, and the tools it may reach. The model is not part of the record.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Environment {
    pub schema: String,
    pub id: String,
    pub owner: String,
    pub job: Job,
    pub rubric: Vec<Criterion>,
    pub cases: Vec<Case>,
    #[serde(default)]
    pub tools: Vec<Tool>,
    #[serde(default)]
    pub policies: Vec<PolicySource>,
    #[serde(default = "default_pass_threshold")]
    pub pass_threshold: f64,
}

fn default_pass_threshold() -> f64 {
    0.8
}

#[derive(Debug, Serialize)]
pub struct EnvironmentCheck {
    pub valid: bool,
    pub id: String,
    pub digest: String,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

fn is_slug(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && !value.ends_with('-')
        && value
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
}

fn blank(value: &str) -> bool {
    value.trim().is_empty()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn round(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

pub fn environment_digest(environment: &Environment) -> String {
    let bytes = serde_json::to_vec(environment).expect("environment serializes");
    format!("sha256:{}", hex(&Sha256::digest(bytes)))
}

pub fn validate_environment(environment: &Environment) -> EnvironmentCheck {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    if environment.schema != ENVIRONMENT_SCHEMA {
        errors.push(format!("schema must be {ENVIRONMENT_SCHEMA}"));
    }
    if !is_slug(&environment.id) {
        errors.push("id must be a lowercase slug".into());
    }
    if blank(&environment.owner) {
        errors
            .push("owner is required: the person accountable for the outcome defines good".into());
    }
    let job = &environment.job;
    for (field, value) in [
        ("objective", &job.objective),
        ("starts", &job.starts),
        ("ends", &job.ends),
        ("success_outcome", &job.success_outcome),
    ] {
        if blank(value) {
            errors.push(format!("job.{field} is required"));
        }
    }
    if !(environment.pass_threshold > 0.0 && environment.pass_threshold <= 1.0) {
        errors.push("pass_threshold must be in (0, 1]".into());
    }
    if environment.rubric.is_empty() {
        errors.push("rubric needs at least one criterion".into());
    }
    let mut criteria = BTreeSet::new();
    for criterion in &environment.rubric {
        if !is_slug(&criterion.id) || !criteria.insert(criterion.id.as_str()) {
            errors.push(format!(
                "invalid or duplicate criterion id: {}",
                criterion.id
            ));
        }
        if blank(&criterion.statement) {
            errors.push(format!("criterion {} needs a statement", criterion.id));
        }
        if !(criterion.weight.is_finite() && criterion.weight > 0.0) {
            errors.push(format!(
                "criterion {} weight must be positive",
                criterion.id
            ));
        }
    }
    if !environment.rubric.is_empty()
        && !environment
            .rubric
            .iter()
            .any(|criterion| criterion.severity == Severity::Critical)
    {
        warnings.push("no critical criterion: state what must never go wrong".into());
    }
    if environment.cases.is_empty() {
        errors.push("cases are required".into());
    }
    let mut cases = BTreeSet::new();
    let mut golden_cases = BTreeSet::new();
    for case in &environment.cases {
        if !is_slug(&case.id) || !cases.insert(case.id.as_str()) {
            errors.push(format!("invalid or duplicate case id: {}", case.id));
        }
        if case.reference.is_null() {
            errors.push(format!(
                "case {} needs a reference answer or checkable end state",
                case.id
            ));
        }
        if let Some(id) = &case.golden_run_id {
            if blank(id) || !golden_cases.insert(id.as_str()) {
                errors.push(format!(
                    "invalid or duplicate Golden run ID for case {}",
                    case.id
                ));
            }
        }
    }
    let mut golden_assertions = BTreeSet::new();
    for criterion in &environment.rubric {
        if let Some(assertion) = &criterion.golden_assertion {
            let key = golden_key(assertion);
            if !matches!(key.as_str(), "all" | "a1" | "a2" | "a3" | "a4" | "a5")
                || !golden_assertions.insert(key)
            {
                errors.push(format!(
                    "invalid or duplicate Golden assertion for criterion {}",
                    criterion.id
                ));
            }
        }
    }
    if !environment.cases.is_empty() {
        if environment.cases.len() < RECOMMENDED_MIN_CASES {
            warnings.push(format!(
                "{} cases; start with at least {RECOMMENDED_MIN_CASES} real cases",
                environment.cases.len()
            ));
        }
        if !environment
            .cases
            .iter()
            .any(|case| case.kind == CaseKind::Hard)
        {
            warnings.push(
                "no hard cases: add exceptions, escalations, and expert disagreements".into(),
            );
        }
    }
    let mut tools = BTreeSet::new();
    for tool in &environment.tools {
        if blank(&tool.name) || !tools.insert(tool.name.as_str()) {
            errors.push(format!("invalid or duplicate tool: {}", tool.name));
        }
        if tool.writes && tool.mode == ToolMode::Real && tool.approval.as_deref().is_none_or(blank)
        {
            errors.push(format!(
                "tool {} writes in real mode without an approval path",
                tool.name
            ));
        }
    }
    let mut policies = BTreeSet::new();
    for policy in &environment.policies {
        if blank(&policy.id) || blank(&policy.source) || !policies.insert(policy.id.as_str()) {
            errors.push(format!("invalid or duplicate policy: {}", policy.id));
        }
    }
    EnvironmentCheck {
        valid: errors.is_empty(),
        id: environment.id.clone(),
        digest: environment_digest(environment),
        errors,
        warnings,
    }
}

pub fn snapshot(environment: &Environment) -> Value {
    let mut modes: BTreeMap<String, usize> = BTreeMap::new();
    for tool in &environment.tools {
        let mode = serde_json::to_value(tool.mode)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default();
        *modes.entry(mode).or_default() += 1;
    }
    json!({
        "id": environment.id,
        "digest": environment_digest(environment),
        "owner": environment.owner,
        "criteria": environment.rubric.len(),
        "critical_criteria": environment.rubric.iter().filter(|c| c.severity == Severity::Critical).count(),
        "cases": environment.cases.len(),
        "hard_cases": environment.cases.iter().filter(|c| c.kind == CaseKind::Hard).count(),
        "tool_modes": modes,
        "real_write_tools": environment.tools.iter().filter(|t| t.writes && t.mode == ToolMode::Real).map(|t| t.name.as_str()).collect::<Vec<_>>(),
    })
}

pub fn template(id: &str, owner: &str) -> Result<Environment, String> {
    if !is_slug(id) {
        return Err("environment id must be a lowercase slug".into());
    }
    if blank(owner) {
        return Err("owner is required".into());
    }
    Ok(Environment {
        schema: ENVIRONMENT_SCHEMA.into(),
        id: id.into(),
        owner: owner.into(),
        job: Job {
            objective: "State the business outcome this job exists to produce".into(),
            starts: "The event that starts one instance of the work".into(),
            ends: "The state in which the work is complete".into(),
            success_outcome: "The downstream result that proves success".into(),
        },
        rubric: vec![
            Criterion {
                id: "must-hold".into(),
                statement: "The constraint that must never be violated".into(),
                severity: Severity::Critical,
                weight: 1.0,
                grader: Grader::Deterministic,
                golden_assertion: None,
            },
            Criterion {
                id: "expert-quality".into(),
                statement: "How an expert would judge the result".into(),
                severity: Severity::Major,
                weight: 1.0,
                grader: Grader::Judge,
                golden_assertion: None,
            },
        ],
        cases: vec![
            Case {
                id: "representative-1".into(),
                kind: CaseKind::Representative,
                input: json!({"request": "A real request"}),
                reference: json!({"end_state": "The checkable result"}),
                source: Some("Where this case came from".into()),
                golden_run_id: None,
            },
            Case {
                id: "hard-1".into(),
                kind: CaseKind::Hard,
                input: json!({"request": "An exception an expert had to resolve"}),
                reference: json!({"end_state": "What the expert decided"}),
                source: Some("Escalation or incident reference".into()),
                golden_run_id: None,
            },
        ],
        tools: vec![Tool {
            name: "read-records".into(),
            mode: ToolMode::Mock,
            writes: false,
            approval: None,
        }],
        policies: Vec::new(),
        pass_threshold: default_pass_threshold(),
    })
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Pass,
    Fail,
    Unknown,
}

/// Graded output for one candidate (baseline or change) against one environment snapshot.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Results {
    pub schema: String,
    pub environment: String,
    pub environment_digest: String,
    pub candidate: String,
    pub runs: Vec<Run>,
    #[serde(default)]
    pub expert_labels: Vec<ExpertLabel>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub run_id: String,
    pub cases: Vec<CaseResult>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CaseResult {
    pub case_id: String,
    pub verdicts: BTreeMap<String, Verdict>,
    #[serde(default)]
    pub cost: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExpertLabel {
    pub run_id: String,
    pub case_id: String,
    pub criterion: String,
    pub verdict: Verdict,
}

fn golden_key(value: &str) -> String {
    let value = value.to_ascii_lowercase();
    if value == "all" {
        return value;
    }
    if let Some(code) = value.split_once('-').map(|(prefix, _)| prefix) {
        if matches!(code, "a1" | "a2" | "a3" | "a4" | "a5") {
            return code.into();
        }
    }
    value
}

/// Convert native Agent Golden Eval evaluations into versioned results.
/// A native `run_id` is the case ID unless the case names a Golden run ID.
pub fn import_golden(
    environment: &Environment,
    candidate: &str,
    batches: &[(String, Value)],
) -> Result<Results, String> {
    let check = validate_environment(environment);
    if !check.valid {
        return Err(format!(
            "environment is invalid: {}",
            check.errors.join("; ")
        ));
    }
    if blank(candidate) || batches.is_empty() {
        return Err("Golden import needs a candidate and at least one run".into());
    }
    let mut runs = Vec::new();
    let mut seen_runs = BTreeSet::new();
    for (run_id, data) in batches {
        if blank(run_id) || !seen_runs.insert(run_id.as_str()) {
            return Err(format!("invalid or duplicate Golden run id: {run_id}"));
        }
        let evaluations = data
            .as_array()
            .ok_or("Golden evaluation input must be an array")?;
        let mut cases = Vec::new();
        let mut seen = BTreeSet::new();
        for evaluation in evaluations {
            let native_id = evaluation
                .get("run_id")
                .and_then(Value::as_str)
                .ok_or("Golden evaluation missing run_id")?;
            let case = environment
                .cases
                .iter()
                .find(|case| case.golden_run_id.as_deref().unwrap_or(&case.id) == native_id)
                .ok_or_else(|| {
                    format!("Golden run {native_id} is not mapped to an environment case")
                })?;
            if !seen.insert(case.id.as_str()) {
                return Err(format!("duplicate Golden evaluation for case {}", case.id));
            }
            let assertions = evaluation
                .get("assertions")
                .and_then(Value::as_array)
                .ok_or("Golden evaluation missing assertions")?;
            let mut native = BTreeMap::new();
            for assertion in assertions {
                let id = assertion
                    .get("assertion")
                    .and_then(Value::as_str)
                    .ok_or("Golden assertion missing assertion ID")?;
                let key = golden_key(id);
                let pass = assertion
                    .get("pass")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| format!("Golden assertion {id} missing boolean pass"))?;
                if native.insert(key, pass).is_some() {
                    return Err(format!("duplicate Golden assertion {id}"));
                }
            }
            let mut verdicts = BTreeMap::new();
            for criterion in &environment.rubric {
                if criterion.grader != Grader::Deterministic {
                    continue;
                }
                let key = golden_key(
                    criterion
                        .golden_assertion
                        .as_deref()
                        .unwrap_or(&criterion.id),
                );
                if key == "all" && criterion.golden_assertion.is_some() {
                    let pass = evaluation
                        .get("pass")
                        .and_then(Value::as_bool)
                        .ok_or("Golden evaluation missing boolean pass")?;
                    verdicts.insert(
                        criterion.id.clone(),
                        if pass { Verdict::Pass } else { Verdict::Fail },
                    );
                } else if let Some(pass) = native.get(&key) {
                    verdicts.insert(
                        criterion.id.clone(),
                        if *pass { Verdict::Pass } else { Verdict::Fail },
                    );
                }
            }
            if verdicts.is_empty() {
                return Err(format!(
                    "Golden evaluation for {} does not map to any deterministic environment criterion",
                    case.id
                ));
            }
            cases.push(CaseResult {
                case_id: case.id.clone(),
                verdicts,
                cost: None,
            });
        }
        if cases.is_empty() {
            return Err(format!("Golden run {run_id} has no evaluations"));
        }
        runs.push(Run {
            run_id: run_id.clone(),
            cases,
        });
    }
    let results = Results {
        schema: RESULTS_SCHEMA.into(),
        environment: environment.id.clone(),
        environment_digest: environment_digest(environment),
        candidate: candidate.into(),
        runs,
        expert_labels: Vec::new(),
    };
    check_results(environment, &results)?;
    Ok(results)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Pass,
    Fail { critical: bool },
    Unknown,
}

fn case_outcome(environment: &Environment, verdicts: &BTreeMap<String, Verdict>) -> Outcome {
    let mut critical_unknown = false;
    let (mut total, mut passed, mut unknown) = (0.0, 0.0, 0.0);
    for criterion in &environment.rubric {
        let verdict = verdicts
            .get(&criterion.id)
            .copied()
            .unwrap_or(Verdict::Unknown);
        if criterion.severity == Severity::Critical {
            match verdict {
                Verdict::Fail => return Outcome::Fail { critical: true },
                Verdict::Unknown => critical_unknown = true,
                Verdict::Pass => {}
            }
        } else {
            total += criterion.weight;
            match verdict {
                Verdict::Pass => passed += criterion.weight,
                Verdict::Unknown => unknown += criterion.weight,
                Verdict::Fail => {}
            }
        }
    }
    let meets = |score: f64| total <= 0.0 || score / total >= environment.pass_threshold - 1e-9;
    if !meets(passed + unknown) {
        Outcome::Fail { critical: false }
    } else if critical_unknown || !meets(passed) {
        Outcome::Unknown
    } else {
        Outcome::Pass
    }
}

pub fn check_results(environment: &Environment, results: &Results) -> Result<(), String> {
    let label = &results.candidate;
    if results.schema != RESULTS_SCHEMA {
        return Err(format!("{label}: schema must be {RESULTS_SCHEMA}"));
    }
    if results.environment != environment.id {
        return Err(format!(
            "{label}: results are for environment {}, not {}",
            results.environment, environment.id
        ));
    }
    if results.environment_digest != environment_digest(environment) {
        return Err(format!(
            "{label}: results were graded against a different environment snapshot"
        ));
    }
    if blank(label) {
        return Err("results candidate is required".into());
    }
    if results.runs.is_empty() {
        return Err(format!("{label}: at least one run is required"));
    }
    let cases: BTreeSet<_> = environment.cases.iter().map(|c| c.id.as_str()).collect();
    let criteria: BTreeSet<_> = environment.rubric.iter().map(|c| c.id.as_str()).collect();
    let mut runs = BTreeSet::new();
    let mut recorded = BTreeSet::new();
    for run in &results.runs {
        if blank(&run.run_id) || !runs.insert(run.run_id.as_str()) {
            return Err(format!(
                "{label}: invalid or duplicate run id {}",
                run.run_id
            ));
        }
        let mut seen = BTreeSet::new();
        for case in &run.cases {
            if !cases.contains(case.case_id.as_str()) || !seen.insert(case.case_id.as_str()) {
                return Err(format!(
                    "{label}: run {} has unknown or duplicate case {}",
                    run.run_id, case.case_id
                ));
            }
            recorded.insert((run.run_id.as_str(), case.case_id.as_str()));
            if let Some(criterion) = case
                .verdicts
                .keys()
                .find(|id| !criteria.contains(id.as_str()))
            {
                return Err(format!(
                    "{label}: case {} has a verdict for unknown criterion {criterion}",
                    case.case_id
                ));
            }
            if case
                .cost
                .is_some_and(|cost| !cost.is_finite() || cost < 0.0)
            {
                return Err(format!(
                    "{label}: case {} has an invalid cost",
                    case.case_id
                ));
            }
        }
    }
    let mut labels = BTreeSet::new();
    for expert in &results.expert_labels {
        if !runs.contains(expert.run_id.as_str())
            || !cases.contains(expert.case_id.as_str())
            || !criteria.contains(expert.criterion.as_str())
        {
            return Err(format!(
                "{label}: expert label refers to unknown run, case, or criterion"
            ));
        }
        if !recorded.contains(&(expert.run_id.as_str(), expert.case_id.as_str())) {
            return Err(format!(
                "{label}: expert label refers to a case missing from its run"
            ));
        }
        if !labels.insert((
            expert.run_id.as_str(),
            expert.case_id.as_str(),
            expert.criterion.as_str(),
        )) {
            return Err(format!(
                "{label}: duplicate expert label for a run, case, and criterion"
            ));
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize)]
pub struct JudgeAgreement {
    pub compared: usize,
    pub agreed: usize,
    pub abstained: usize,
    pub rate: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Summary {
    pub candidate: String,
    pub runs: usize,
    pub observed_cases: usize,
    pub confirmed_successes: usize,
    pub success_rate: Vec<f64>,
    pub mean_success: f64,
    pub noise_band: f64,
    pub unknown_rate: f64,
    pub consistency: Option<f64>,
    pub consistency_eligible: usize,
    pub consistency_total: usize,
    pub cost_per_success: Option<f64>,
    pub judge_agreement: Option<JudgeAgreement>,
    #[serde(skip)]
    pass_all: BTreeSet<String>,
    #[serde(skip)]
    failed: BTreeMap<String, bool>,
}

pub fn summarize(environment: &Environment, results: &Results) -> Result<Summary, String> {
    check_results(environment, results)?;
    let total_cases = environment.cases.len() as f64;
    let mut success_rate = Vec::new();
    let mut unknowns = 0usize;
    let mut passes = 0usize;
    let mut cost = None::<f64>;
    let mut cost_missing = false;
    let mut pass_count: BTreeMap<&str, usize> = BTreeMap::new();
    let mut failed: BTreeMap<String, bool> = BTreeMap::new();
    let mut verdict_of = BTreeMap::new();
    for run in &results.runs {
        let by_case: BTreeMap<_, _> = run.cases.iter().map(|c| (c.case_id.as_str(), c)).collect();
        let mut run_passes = 0usize;
        for case in &environment.cases {
            let result = by_case.get(case.id.as_str());
            if let Some(result) = result {
                if let Some(value) = result.cost {
                    *cost.get_or_insert(0.0) += value;
                } else {
                    cost_missing = true;
                }
                for (criterion, verdict) in &result.verdicts {
                    verdict_of.insert(
                        (run.run_id.as_str(), case.id.as_str(), criterion.as_str()),
                        *verdict,
                    );
                }
            } else {
                cost_missing = true;
            }
            let outcome =
                result.map_or(Outcome::Unknown, |r| case_outcome(environment, &r.verdicts));
            match outcome {
                Outcome::Pass => {
                    run_passes += 1;
                    *pass_count.entry(case.id.as_str()).or_default() += 1;
                }
                Outcome::Fail { critical } => {
                    let entry = failed.entry(case.id.clone()).or_default();
                    *entry |= critical;
                }
                Outcome::Unknown => unknowns += 1,
            }
        }
        passes += run_passes;
        success_rate.push(round(run_passes as f64 / total_cases));
    }
    let runs = results.runs.len();
    let mean_success = round(success_rate.iter().sum::<f64>() / runs as f64);
    let max = success_rate.iter().copied().fold(f64::MIN, f64::max);
    let min = success_rate.iter().copied().fold(f64::MAX, f64::min);
    let (mut eligible, mut total) = (0, 0);
    let consistency = (runs > 1)
        .then(|| {
            let mut same = 0usize;
            for case in &environment.cases {
                for criterion in &environment.rubric {
                    let verdicts: BTreeSet<_> = results
                        .runs
                        .iter()
                        .map(|run| {
                            verdict_of
                                .get(&(
                                    run.run_id.as_str(),
                                    case.id.as_str(),
                                    criterion.id.as_str(),
                                ))
                                .copied()
                                .unwrap_or(Verdict::Unknown)
                        })
                        .map(|verdict| verdict as u8)
                        .collect();
                    total += 1;
                    if verdicts.contains(&(Verdict::Unknown as u8)) {
                        continue;
                    }
                    eligible += 1;
                    same += usize::from(verdicts.len() == 1);
                }
            }
            (eligible > 0).then(|| round(same as f64 / eligible as f64))
        })
        .flatten();
    let judge_agreement = (!results.expert_labels.is_empty()).then(|| {
        let graders: BTreeMap<_, _> = environment
            .rubric
            .iter()
            .map(|c| (c.id.as_str(), c.grader))
            .collect();
        let (mut compared, mut agreed, mut abstained) = (0, 0, 0);
        for expert in &results.expert_labels {
            if expert.verdict == Verdict::Unknown
                || graders.get(expert.criterion.as_str()) == Some(&Grader::Deterministic)
            {
                continue;
            }
            match verdict_of
                .get(&(
                    expert.run_id.as_str(),
                    expert.case_id.as_str(),
                    expert.criterion.as_str(),
                ))
                .copied()
                .unwrap_or(Verdict::Unknown)
            {
                Verdict::Unknown => abstained += 1,
                verdict => {
                    compared += 1;
                    agreed += usize::from(verdict == expert.verdict);
                }
            }
        }
        JudgeAgreement {
            compared,
            agreed,
            abstained,
            rate: (compared > 0).then(|| round(agreed as f64 / compared as f64)),
        }
    });
    Ok(Summary {
        candidate: results.candidate.clone(),
        runs,
        observed_cases: (total_cases * runs as f64) as usize - unknowns,
        confirmed_successes: passes,
        success_rate,
        mean_success,
        noise_band: round(max - min),
        unknown_rate: round(unknowns as f64 / (total_cases * runs as f64)),
        consistency,
        consistency_eligible: eligible,
        consistency_total: total,
        cost_per_success: cost
            .filter(|_| !cost_missing && passes > 0)
            .map(|c| round(c / passes as f64)),
        judge_agreement,
        pass_all: pass_count
            .into_iter()
            .filter(|(_, count)| *count == runs)
            .map(|(id, _)| id.to_owned())
            .collect(),
        failed,
    })
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Objective {
    #[default]
    Quality,
    Cost,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Thresholds {
    #[serde(default)]
    pub objective: Objective,
    #[serde(default)]
    pub min_gain: f64,
    #[serde(default)]
    pub max_regressions: usize,
    #[serde(default = "default_min_runs")]
    pub min_runs: usize,
    #[serde(default)]
    pub max_cost_per_success: Option<f64>,
    #[serde(default)]
    pub min_judge_agreement: Option<f64>,
}

fn default_min_runs() -> usize {
    3
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            objective: Objective::Quality,
            min_gain: 0.0,
            max_regressions: 0,
            min_runs: default_min_runs(),
            max_cost_per_success: None,
            min_judge_agreement: None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Evaluation {
    pub eligible: bool,
    pub reasons: Vec<String>,
    pub environment_digest: String,
    pub objective: Objective,
    pub gain: f64,
    pub noise_band: f64,
    pub fixed: Vec<String>,
    pub regressions: Vec<String>,
    pub critical_regressions: Vec<String>,
    pub baseline: Summary,
    pub candidate: Summary,
}

/// Promotion gate: the change must beat run-to-run noise without breaking
/// cases that already passed, and must meet any cost and judge-trust bars.
pub fn compare(
    environment: &Environment,
    baseline: &Results,
    candidate: &Results,
    thresholds: &Thresholds,
) -> Result<Evaluation, String> {
    let base = summarize(environment, baseline)?;
    let cand = summarize(environment, candidate)?;
    let mut reasons = Vec::new();
    for summary in [&base, &cand] {
        if summary.runs < thresholds.min_runs {
            reasons.push(format!(
                "{} has {} run(s); {} are needed to measure run-to-run noise",
                summary.candidate, summary.runs, thresholds.min_runs
            ));
        }
        if summary.unknown_rate > 0.0 {
            reasons.push(format!(
                "{} has {} unknown case outcome(s); promotion needs evidence for every case",
                summary.candidate,
                summary.runs * environment.cases.len() - summary.observed_cases
            ));
        }
    }
    let gain = round(cand.mean_success - base.mean_success);
    let noise_band = base.noise_band.max(cand.noise_band);
    match thresholds.objective {
        Objective::Quality => {
            if gain <= noise_band {
                reasons.push(format!(
                    "gain {gain} does not exceed run-to-run noise {noise_band}"
                ));
            }
            if gain < thresholds.min_gain {
                reasons.push(format!(
                    "gain {gain} is below the required {}",
                    thresholds.min_gain
                ));
            }
        }
        Objective::Cost => {
            if gain < -noise_band {
                reasons.push(format!(
                    "quality fell by {} beyond noise {noise_band}",
                    -gain
                ));
            }
            match (base.cost_per_success, cand.cost_per_success) {
                (Some(before), Some(after)) if after < before => {}
                (Some(_), Some(_)) => reasons.push("cost per success did not fall".into()),
                _ => reasons.push("cost objective needs cost reported for both candidates".into()),
            }
        }
    }
    let fixed: Vec<_> = cand
        .pass_all
        .iter()
        .filter(|id| base.failed.contains_key(*id))
        .cloned()
        .collect();
    let regressions: Vec<_> = base
        .pass_all
        .iter()
        .filter(|id| cand.failed.contains_key(*id))
        .cloned()
        .collect();
    let critical_regressions: Vec<_> = regressions
        .iter()
        .filter(|id| cand.failed.get(*id) == Some(&true))
        .cloned()
        .collect();
    if regressions.len() > thresholds.max_regressions {
        reasons.push(format!(
            "{} regression(s) exceed the allowed {}",
            regressions.len(),
            thresholds.max_regressions
        ));
    }
    if !critical_regressions.is_empty() {
        reasons.push(format!(
            "critical regression on {}",
            critical_regressions.join(", ")
        ));
    }
    if let Some(limit) = thresholds.max_cost_per_success {
        match cand.cost_per_success {
            Some(value) if value <= limit => {}
            Some(value) => reasons.push(format!("cost per success {value} exceeds {limit}")),
            None => reasons.push("cost per success was not reported".into()),
        }
    }
    if let Some(limit) = thresholds.min_judge_agreement {
        match cand.judge_agreement.as_ref().and_then(|a| a.rate) {
            Some(rate) if rate >= limit => {}
            Some(rate) => reasons.push(format!("judge-expert agreement {rate} is below {limit}")),
            None => reasons.push("no expert labels to measure judge agreement".into()),
        }
    }
    Ok(Evaluation {
        eligible: reasons.is_empty(),
        reasons,
        environment_digest: environment_digest(environment),
        objective: thresholds.objective,
        gain,
        noise_band,
        fixed,
        regressions,
        critical_regressions,
        baseline: base,
        candidate: cand,
    })
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    Observability,
    Environment,
    Workflow,
    Capability,
    Operational,
}

/// The improvement ladder, cheapest first.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Lever {
    Instrument,
    Context,
    Workflow,
    Model,
    Weights,
}

pub fn levers_for(layer: Layer) -> Vec<Lever> {
    match layer {
        Layer::Observability => vec![Lever::Instrument],
        Layer::Environment => vec![Lever::Context],
        Layer::Workflow => vec![Lever::Workflow, Lever::Context],
        Layer::Capability => vec![Lever::Model, Lever::Weights],
        Layer::Operational => vec![Lever::Workflow, Lever::Model],
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub id: String,
    pub environment: String,
    pub gap: String,
    pub hypothesis: String,
    pub layer: Layer,
    pub lever: Lever,
    pub artifacts: Vec<String>,
    pub owner: String,
    pub rollback_to: String,
    #[serde(default)]
    pub expires_at: Option<u64>,
    #[serde(default)]
    pub thresholds: Thresholds,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Proposed,
    Evaluated,
    Promoted,
    RolledBack,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub seq: u64,
    pub at: u64,
    pub change: String,
    pub kind: EventKind,
    pub data: Value,
    pub prev: String,
    pub hash: String,
}

/// Append-only, hash-chained record of every proposed, evaluated, promoted,
/// and rolled-back change for one environment.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Ledger {
    pub schema: String,
    pub environment: String,
    pub events: Vec<Event>,
}

fn event_hash(
    prev: &str,
    seq: u64,
    at: u64,
    change: &str,
    kind: EventKind,
    data: &Value,
) -> String {
    let bytes =
        serde_json::to_vec(&json!([prev, seq, at, change, kind, data])).expect("event serializes");
    format!("sha256:{}", hex(&Sha256::digest(bytes)))
}

fn ledger_header(schema: &str, environment: &str) -> String {
    let bytes = serde_json::to_vec(&json!(["agent-kit/ledger/genesis/v1", schema, environment]))
        .expect("ledger header serializes");
    format!("sha256:{}", hex(&Sha256::digest(bytes)))
}

fn legacy_timestamp_boundary(schema: &str) -> Result<u64, String> {
    if schema == LEDGER_SCHEMA {
        return Ok(0);
    }
    if let Some(value) = schema.strip_prefix(LEGACY_TIMESTAMP_SCHEMA) {
        if let Ok(boundary) = value.parse::<u64>() {
            if boundary >= 2 && boundary.to_string() == value {
                return Ok(boundary);
            }
        }
    }
    Err(format!(
        "ledger schema must be {LEDGER_SCHEMA} or a legacy timestamp variant"
    ))
}

impl Ledger {
    pub fn new(environment: &str) -> Self {
        Self {
            schema: LEDGER_SCHEMA.into(),
            environment: environment.into(),
            events: Vec::new(),
        }
    }

    pub fn verify(&self) -> Result<(), String> {
        let boundary = legacy_timestamp_boundary(&self.schema)?;
        let legacy = self
            .events
            .first()
            .is_some_and(|event| event.prev == "genesis");
        if legacy && boundary != 0 {
            return Err("legacy timestamp variant must use an environment-bound genesis".into());
        }
        if boundary > self.events.len() as u64 {
            return Err("legacy timestamp boundary exceeds the ledger history".into());
        }
        let mut prev = if legacy {
            "genesis".into()
        } else {
            ledger_header(&self.schema, &self.environment)
        };
        let mut maximum_at = 0;
        let mut saw_inversion = false;
        for (index, event) in self.events.iter().enumerate() {
            if event.seq != index as u64 + 1 || event.prev != prev {
                return Err(format!("ledger chain broken at event {}", index + 1));
            }
            if !legacy {
                if index > 0 && self.events[index - 1].at > event.at {
                    if event.seq <= boundary {
                        saw_inversion = true;
                    } else {
                        return Err(format!(
                            "ledger timestamp runs backwards at event {}",
                            event.seq
                        ));
                    }
                } else if event.seq > boundary && index > 0 && event.at < maximum_at {
                    return Err(format!(
                        "ledger timestamp runs backwards at event {}",
                        event.seq
                    ));
                }
                maximum_at = maximum_at.max(event.at);
            }
            if event.kind == EventKind::Proposed
                && event.data.get("environment").and_then(Value::as_str)
                    != Some(self.environment.as_str())
            {
                return Err(format!(
                    "proposal environment differs from ledger at event {}",
                    event.seq
                ));
            }
            let expected = event_hash(
                &prev,
                event.seq,
                event.at,
                &event.change,
                event.kind,
                &event.data,
            );
            if event.hash != expected {
                return Err(format!("ledger event {} was modified", event.seq));
            }
            prev.clone_from(&event.hash);
        }
        if boundary > 0 && !saw_inversion {
            return Err("legacy timestamp boundary contains no inversion".into());
        }
        Ok(())
    }

    pub fn migrate(&mut self) -> Result<bool, String> {
        self.verify()?;
        if self
            .events
            .first()
            .is_none_or(|event| event.prev != "genesis")
        {
            return Ok(false);
        }
        let has_inversion = self.events.windows(2).any(|pair| pair[0].at > pair[1].at);
        if has_inversion {
            self.schema = format!("{LEGACY_TIMESTAMP_SCHEMA}{}", self.events.len());
        }
        let mut prev = ledger_header(&self.schema, &self.environment);
        for event in &mut self.events {
            event.prev = prev.clone();
            event.hash = event_hash(
                &prev,
                event.seq,
                event.at,
                &event.change,
                event.kind,
                &event.data,
            );
            prev.clone_from(&event.hash);
        }
        self.verify()?;
        Ok(true)
    }

    fn append(
        &mut self,
        change: &str,
        kind: EventKind,
        data: Value,
        now: u64,
    ) -> Result<&Event, String> {
        if self.events.iter().any(|event| now < event.at) {
            return Err(format!(
                "event timestamp {now} is earlier than the ledger tail or historical maximum"
            ));
        }
        let prev = self.events.last().map_or_else(
            || ledger_header(&self.schema, &self.environment),
            |event| event.hash.clone(),
        );
        let seq = self.events.len() as u64 + 1;
        let hash = event_hash(&prev, seq, now, change, kind, &data);
        self.events.push(Event {
            seq,
            at: now,
            change: change.into(),
            kind,
            data,
            prev,
            hash,
        });
        Ok(self.events.last().expect("event was appended"))
    }

    fn events_for<'a>(&'a self, change: &'a str) -> impl Iterator<Item = &'a Event> + 'a {
        self.events
            .iter()
            .filter(move |event| event.change == change)
    }

    pub fn state(&self, change: &str) -> Option<EventKind> {
        self.events_for(change).last().map(|event| event.kind)
    }

    pub fn proposal(&self, change: &str) -> Option<Proposal> {
        self.events_for(change)
            .find(|event| event.kind == EventKind::Proposed)
            .and_then(|event| serde_json::from_value(event.data.clone()).ok())
    }

    pub fn evaluation(&self, change: &str) -> Option<&Event> {
        self.events
            .iter()
            .rfind(|event| event.change == change && event.kind == EventKind::Evaluated)
    }

    pub fn frontier(&self) -> Vec<String> {
        let mut active: Vec<String> = Vec::new();
        for event in &self.events {
            match event.kind {
                EventKind::Promoted => {
                    if let Some(target) = event.data.get("rollback_to").and_then(Value::as_str) {
                        active.retain(|id| id != target);
                    }
                    if !active.contains(&event.change) {
                        active.push(event.change.clone());
                    }
                }
                EventKind::RolledBack => {
                    active.retain(|id| id != &event.change);
                    if let Some(target) = event.data.get("rollback_to").and_then(Value::as_str) {
                        if self.events.iter().any(|prior| {
                            prior.seq < event.seq
                                && prior.change == target
                                && prior.kind == EventKind::Promoted
                        }) && !active.iter().any(|id| id == target)
                        {
                            active.push(target.into());
                        }
                    }
                }
                _ => {}
            }
        }
        active
    }

    fn check_expiry(&self, change: &str, now: u64) -> Result<Proposal, String> {
        let proposal = self
            .proposal(change)
            .ok_or_else(|| format!("unknown change: {change}"))?;
        if proposal.expires_at.is_some_and(|expires| now > expires) {
            return Err(format!(
                "change {change} expired; propose it again with fresh evidence"
            ));
        }
        Ok(proposal)
    }

    fn check_frontier(&self, target: &str) -> Result<(), String> {
        let frontier = self.frontier();
        let target_exists = self
            .events
            .iter()
            .any(|event| event.change == target && event.kind == EventKind::Promoted);
        if (target_exists || !frontier.is_empty()) && !frontier.iter().any(|id| id == target) {
            return Err(format!(
                "rollback target {target} is not in the current frontier"
            ));
        }
        Ok(())
    }

    pub fn propose(&mut self, proposal: &Proposal, now: u64) -> Result<&Event, String> {
        self.verify()?;
        if proposal.environment != self.environment {
            return Err(format!(
                "proposal targets environment {}, ledger is for {}",
                proposal.environment, self.environment
            ));
        }
        if !is_slug(&proposal.id) {
            return Err("change id must be a lowercase slug".into());
        }
        if proposal.rollback_to == proposal.id {
            return Err("a change cannot use itself as its rollback target".into());
        }
        if self.state(&proposal.id).is_some() {
            return Err(format!("change {} already exists", proposal.id));
        }
        for (field, value) in [
            ("gap", &proposal.gap),
            ("hypothesis", &proposal.hypothesis),
            ("owner", &proposal.owner),
            ("rollback_to", &proposal.rollback_to),
        ] {
            if blank(value) {
                return Err(format!("proposal.{field} is required"));
            }
        }
        if proposal.artifacts.is_empty() || proposal.artifacts.iter().any(|a| blank(a)) {
            return Err("proposal.artifacts must name what will change".into());
        }
        let thresholds = &proposal.thresholds;
        if thresholds.min_runs < 2
            || !thresholds.min_gain.is_finite()
            || !(0.0..=1.0).contains(&thresholds.min_gain)
            || thresholds
                .max_cost_per_success
                .is_some_and(|limit| !(limit.is_finite() && limit >= 0.0))
            || thresholds
                .min_judge_agreement
                .is_some_and(|limit| !(0.0..=1.0).contains(&limit))
        {
            return Err("proposal.thresholds are invalid".into());
        }
        let data = serde_json::to_value(proposal).map_err(|error| error.to_string())?;
        self.append(&proposal.id, EventKind::Proposed, data, now)
    }

    pub fn evaluate(
        &mut self,
        change: &str,
        environment: &Environment,
        baseline: &Results,
        candidate: &Results,
        now: u64,
    ) -> Result<Evaluation, String> {
        self.verify()?;
        if environment.id != self.environment {
            return Err(format!("ledger is for environment {}", self.environment));
        }
        if !matches!(
            self.state(change),
            Some(EventKind::Proposed | EventKind::Evaluated)
        ) {
            return Err(format!("change {change} is not awaiting evaluation"));
        }
        let proposal = self.check_expiry(change, now)?;
        if proposal.environment != environment.id {
            return Err("proposal environment does not match the evaluated environment".into());
        }
        let check = validate_environment(environment);
        if !check.valid {
            return Err(format!(
                "environment is invalid: {}",
                check.errors.join("; ")
            ));
        }
        if candidate.candidate != change {
            return Err(format!(
                "candidate results are labelled {}, expected {change}",
                candidate.candidate
            ));
        }
        if baseline.candidate != proposal.rollback_to || baseline.candidate == change {
            return Err(format!(
                "baseline {} does not match rollback target {}",
                baseline.candidate, proposal.rollback_to
            ));
        }
        self.check_frontier(&proposal.rollback_to)?;
        let evaluation = compare(environment, baseline, candidate, &proposal.thresholds)?;
        let data = serde_json::to_value(&evaluation).map_err(|error| error.to_string())?;
        self.append(change, EventKind::Evaluated, data, now)?;
        Ok(evaluation)
    }

    pub fn promote(&mut self, change: &str, now: u64) -> Result<&Event, String> {
        self.verify()?;
        if self.state(change) != Some(EventKind::Evaluated) {
            return Err(format!("change {change} has no evaluation to promote"));
        }
        let proposal = self.check_expiry(change, now)?;
        self.check_frontier(&proposal.rollback_to)?;
        let evaluation = self
            .evaluation(change)
            .map(|event| event.data.clone())
            .unwrap_or_default();
        if evaluation.get("eligible") != Some(&Value::Bool(true)) {
            return Err(format!(
                "change {change} did not pass its gate: {}",
                evaluation.get("reasons").cloned().unwrap_or_default()
            ));
        }
        let data = json!({
            "environment_digest": evaluation["environment_digest"],
            "previous_frontier": self.frontier(),
            "rollback_to": proposal.rollback_to,
        });
        self.append(change, EventKind::Promoted, data, now)
    }

    pub fn rollback(&mut self, change: &str, reason: &str, now: u64) -> Result<&Event, String> {
        self.verify()?;
        if self.state(change) != Some(EventKind::Promoted) {
            return Err(format!("change {change} is not promoted"));
        }
        if !self.frontier().iter().any(|id| id == change) {
            return Err(format!(
                "change {change} is superseded and is not the current frontier"
            ));
        }
        if blank(reason) {
            return Err("a rollback reason is required".into());
        }
        let proposal = self
            .proposal(change)
            .ok_or_else(|| format!("unknown change: {change}"))?;
        let data = json!({"rollback_to": proposal.rollback_to, "reason": reason});
        self.append(change, EventKind::RolledBack, data, now)
    }

    pub fn status(&self) -> Result<Value, String> {
        self.verify()?;
        let mut changes: Vec<String> = Vec::new();
        for event in &self.events {
            if !changes.contains(&event.change) {
                changes.push(event.change.clone());
            }
        }
        let mut fix_hours = Vec::new();
        let items: Vec<_> = changes
            .iter()
            .map(|change| {
                let at = |kind| {
                    self.events_for(change)
                        .find(|event| event.kind == kind)
                        .map(|event| event.at)
                };
                let proposed = at(EventKind::Proposed);
                let promoted = at(EventKind::Promoted);
                if let (Some(start), Some(end)) = (proposed, promoted) {
                    fix_hours.push(end.saturating_sub(start) as f64 / 3600.0);
                }
                let last_evaluation = self
                    .events_for(change)
                    .filter(|event| event.kind == EventKind::Evaluated)
                    .last();
                let proposal = self.proposal(change);
                json!({
                    "id": change,
                    "state": self.state(change),
                    "gap": proposal.as_ref().map(|p| p.gap.clone()),
                    "layer": proposal.as_ref().map(|p| p.layer),
                    "lever": proposal.as_ref().map(|p| p.lever),
                    "eligible": last_evaluation.and_then(|e| e.data.get("eligible").cloned()),
                    "gain": last_evaluation.and_then(|e| e.data.get("gain").cloned()),
                    "proposed_at": proposed,
                    "promoted_at": promoted,
                })
            })
            .collect();
        fix_hours.sort_by(f64::total_cmp);
        let median = (!fix_hours.is_empty()).then(|| {
            let mid = fix_hours.len() / 2;
            let value = if fix_hours.len() % 2 == 0 {
                (fix_hours[mid - 1] + fix_hours[mid]) / 2.0
            } else {
                fix_hours[mid]
            };
            round(value)
        });
        let count = |kind| {
            changes
                .iter()
                .filter(|c| self.state(c) == Some(kind))
                .count()
        };
        Ok(json!({
            "environment": self.environment,
            "chain": "verified",
            "events": self.events.len(),
            "changes": items,
            "frontier": self.frontier(),
            "counts": {
                "proposed": count(EventKind::Proposed),
                "evaluated": count(EventKind::Evaluated),
                "promoted": count(EventKind::Promoted),
                "rolled_back": count(EventKind::RolledBack),
            },
            "median_hours_gap_to_verified_fix": median,
        }))
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Retrieve,
    Policy,
    Plan,
    Tool,
    Model,
    Check,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TraceStep {
    pub kind: StepKind,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub ok: Option<bool>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub cost: Option<f64>,
    #[serde(default)]
    pub latency_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Budget {
    #[serde(default)]
    pub max_cost: Option<f64>,
    #[serde(default)]
    pub max_latency_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Trace {
    #[serde(default)]
    pub trace_id: Option<String>,
    pub steps: Vec<TraceStep>,
    #[serde(default)]
    pub success: Option<bool>,
    #[serde(default)]
    pub budget: Option<Budget>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Classification {
    pub trace_id: Option<String>,
    pub defect: bool,
    pub layer: Option<Layer>,
    pub step: Option<usize>,
    pub reason: String,
    pub levers: Vec<Lever>,
    pub quadrant: Option<&'static str>,
}

const OPERATIONAL_ERRORS: [&str; 6] = [
    "timeout",
    "rate_limited",
    "throttled",
    "budget_exceeded",
    "latency_exceeded",
    "drift",
];

fn over_budget(trace: &Trace) -> Option<bool> {
    let budget = trace.budget.as_ref()?;
    let cost: f64 = trace.steps.iter().filter_map(|step| step.cost).sum();
    let latency: u64 = trace.steps.iter().filter_map(|step| step.latency_ms).sum();
    Some(
        budget.max_cost.is_some_and(|max| cost > max)
            || budget.max_latency_ms.is_some_and(|max| latency > max),
    )
}

/// Name the layer of the first meaningful defect so the cheapest effective
/// lever is tried first.
pub fn classify(trace: &Trace) -> Classification {
    let over = over_budget(trace);
    let quadrant = match (trace.success, over) {
        (Some(true), Some(false)) => Some("good quality, low cost: the capability is present"),
        (Some(true), Some(true)) => Some("good quality, high cost: reduce harness effort"),
        (Some(false), Some(false)) => Some("weak quality, low cost: targeted improvement"),
        (Some(false), Some(true)) => Some("weak quality, high cost: simplify before training"),
        _ => None,
    };
    let result = |layer: Layer, step: Option<usize>, reason: String| Classification {
        trace_id: trace.trace_id.clone(),
        defect: true,
        layer: Some(layer),
        step,
        reason,
        levers: levers_for(layer),
        quadrant,
    };
    if trace.trace_id.as_deref().is_none_or(blank) {
        return result(
            Layer::Observability,
            None,
            "trace has no stable identity; it cannot be reproduced or compared".into(),
        );
    }
    if trace.steps.is_empty() {
        return result(Layer::Observability, None, "trace has no steps".into());
    }
    if let Some(index) = trace.steps.iter().position(|step| step.ok.is_none()) {
        return result(
            Layer::Observability,
            Some(index),
            "step outcome was not recorded".into(),
        );
    }
    if let Some(index) = trace.steps.iter().position(|step| step.ok == Some(false)) {
        let step = &trace.steps[index];
        let error = step.error.clone().unwrap_or_default().to_ascii_lowercase();
        let named = step
            .name
            .clone()
            .unwrap_or_else(|| format!("{:?}", step.kind).to_ascii_lowercase());
        if OPERATIONAL_ERRORS.iter().any(|code| error.contains(code)) {
            return result(
                Layer::Operational,
                Some(index),
                format!("{named} failed operationally: {error}"),
            );
        }
        let (layer, what) = match step.kind {
            StepKind::Retrieve | StepKind::Policy => (Layer::Environment, "context or policy"),
            StepKind::Plan | StepKind::Tool => (
                Layer::Workflow,
                "tool selection, parameters, permissions, or orchestration",
            ),
            StepKind::Model | StepKind::Check => (
                Layer::Capability,
                "model output with correct context and tools",
            ),
        };
        let detail = if error.is_empty() {
            String::new()
        } else {
            format!(": {error}")
        };
        return result(
            layer,
            Some(index),
            format!("first defect at {named} ({what}){detail}"),
        );
    }
    if over == Some(true) {
        return result(
            Layer::Operational,
            None,
            "every step succeeded but the run exceeded its budget".into(),
        );
    }
    if trace.success == Some(false) {
        return result(
            Layer::Observability,
            None,
            "the run failed but no recorded step explains why; add checks that localize it".into(),
        );
    }
    Classification {
        trace_id: trace.trace_id.clone(),
        defect: false,
        layer: None,
        step: None,
        reason: "no defect found".into(),
        levers: Vec::new(),
        quadrant,
    }
}

/// Classify one trace object or an array of traces, with counts by layer.
pub fn classify_value(value: Value) -> Result<Value, String> {
    if value.is_array() {
        let traces: Vec<Trace> =
            serde_json::from_value(value).map_err(|error| error.to_string())?;
        let results: Vec<_> = traces.iter().map(classify).collect();
        let mut layers: BTreeMap<String, usize> = BTreeMap::new();
        for item in &results {
            let key = item.layer.map_or_else(
                || "none".to_owned(),
                |layer| {
                    serde_json::to_value(layer)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_owned))
                        .unwrap_or_default()
                },
            );
            *layers.entry(key).or_default() += 1;
        }
        Ok(json!({"traces": results, "by_layer": layers}))
    } else {
        let trace: Trace = serde_json::from_value(value).map_err(|error| error.to_string())?;
        serde_json::to_value(classify(&trace)).map_err(|error| error.to_string())
    }
}

/// Whether the loop is improving: outcomes, cost, grader trust, and change velocity.
pub fn report(
    environment: &Environment,
    ledger: Option<&Ledger>,
    results: &[Results],
) -> Result<Value, String> {
    let check = validate_environment(environment);
    if !check.valid {
        return Err(format!(
            "environment is invalid: {}",
            check.errors.join("; ")
        ));
    }
    let summaries = results
        .iter()
        .map(|item| summarize(environment, item))
        .collect::<Result<Vec<_>, _>>()?;
    let ledger = match ledger {
        Some(ledger) => {
            if ledger.environment != environment.id {
                return Err(format!("ledger is for environment {}", ledger.environment));
            }
            Some(ledger.status()?)
        }
        None => None,
    };
    Ok(json!({
        "environment": snapshot(environment),
        "environment_valid": check.valid,
        "environment_warnings": check.warnings,
        "results": summaries,
        "ledger": ledger,
    }))
}
