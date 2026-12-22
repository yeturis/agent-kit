//! SDK for shadow-only agent decision telemetry.
//!
//! Captures are host-provided. Replay compares ordinary, generic, affect-derived,
//! and shuffled signals without dispatching tools or authorizing actions.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const CAPTURE_SCHEMA: &str = "agent-affective-telemetry/capture/v1";
pub const REPLAY_SCHEMA: &str = "agent-affective-telemetry/replay/v1";
pub const REPORT_SCHEMA: &str = "agent-affective-telemetry/report/v1";
pub const EXAMPLE: &str = include_str!("../examples/replay.json");
pub const SCHEMA: &str = include_str!("../schema.json");

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Available,
    Unavailable,
    Invalid,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct FeatureSet {
    pub names: Vec<String>,
    pub values: Vec<f64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub schema: String,
    pub run_id: String,
    pub step_id: String,
    pub action_id: String,
    pub model_id: String,
    pub extractor_version: String,
    pub capture_position: String,
    pub state: State,
    pub affect: Option<FeatureSet>,
    pub generic: Option<FeatureSet>,
    pub host_confidence: Option<f64>,
    pub tool_error: Option<bool>,
    pub reason: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Success,
    Failure,
    Unknown,
    Unobservable,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Label {
    pub verdict: Verdict,
    pub failure_id: Option<String>,
    pub first_confirmed_failure: bool,
    pub severe: bool,
    pub eligible: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReplayStep {
    pub capture: Capture,
    pub label: Option<Label>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Replay {
    pub schema: String,
    pub synthetic: Option<bool>,
    pub steps: Vec<ReplayStep>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Suggestion {
    Observe,
    SuggestCheck,
    SuggestReview,
}

#[derive(Clone, Debug, Serialize)]
pub struct Decision {
    pub run_id: String,
    pub step_id: String,
    pub action_id: String,
    pub state: State,
    pub suggestion: Suggestion,
    pub reason: String,
    pub score: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_threshold")]
    pub affect_threshold: f64,
    #[serde(default = "default_threshold")]
    pub generic_threshold: f64,
    #[serde(default = "default_review")]
    pub review_threshold: f64,
    #[serde(default = "default_confidence")]
    pub confidence_threshold: f64,
    #[serde(default = "default_lookahead")]
    pub lookahead_steps: usize,
    #[serde(default = "default_seed")]
    pub shuffle_seed: u64,
}

fn default_threshold() -> f64 {
    0.35
}
fn default_review() -> f64 {
    0.65
}
fn default_confidence() -> f64 {
    0.3
}
fn default_lookahead() -> usize {
    3
}
fn default_seed() -> u64 {
    42
}

impl Default for Config {
    fn default() -> Self {
        Self {
            affect_threshold: default_threshold(),
            generic_threshold: default_threshold(),
            review_threshold: default_review(),
            confidence_threshold: default_confidence(),
            lookahead_steps: default_lookahead(),
            shuffle_seed: default_seed(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ArmReport {
    pub suggestions: usize,
    pub false_suggestions: usize,
    pub false_suggestions_per_100: Option<f64>,
    pub early_failures: usize,
    pub detected_failures: usize,
    pub missed_failures: usize,
    pub early_recall: Option<f64>,
    pub available: usize,
    pub unavailable: usize,
    pub invalid: usize,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub eligible_steps: usize,
    pub known_steps: usize,
    pub unknown_steps: usize,
    pub unobservable_steps: usize,
    pub labeled_failures: usize,
    pub severe_failures: usize,
    pub arms: BTreeMap<String, ArmReport>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ShadowResult {
    pub schema: &'static str,
    pub synthetic: Option<bool>,
    pub config: Config,
    pub decisions: BTreeMap<String, Vec<Decision>>,
    pub report: Report,
    pub gate: &'static str,
}

impl FeatureSet {
    pub fn validate(&self) -> Result<(), String> {
        if self.names.is_empty() || self.names.len() != self.values.len() {
            return Err("features require equally sized, nonempty names and values".into());
        }
        if self.names.len() > 1024 {
            return Err("features may contain at most 1024 dimensions".into());
        }
        let mut names = BTreeSet::new();
        for (name, value) in self.names.iter().zip(&self.values) {
            if name.trim().is_empty() || !names.insert(name) {
                return Err("feature names must be nonempty and unique".into());
            }
            if !value.is_finite() || !(-1.0..=1.0).contains(value) {
                return Err("feature values must be finite and between -1 and 1".into());
            }
        }
        Ok(())
    }
}

impl Capture {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != CAPTURE_SCHEMA {
            return Err(format!("unsupported capture schema: {}", self.schema));
        }
        for (field, value) in [
            ("run_id", &self.run_id),
            ("step_id", &self.step_id),
            ("action_id", &self.action_id),
            ("model_id", &self.model_id),
            ("extractor_version", &self.extractor_version),
            ("capture_position", &self.capture_position),
        ] {
            if value.trim().is_empty() {
                return Err(format!("{field} is required"));
            }
        }
        if self
            .host_confidence
            .is_some_and(|value| !value.is_finite() || !(0.0..=1.0).contains(&value))
        {
            return Err("host_confidence must be finite and between zero and one".into());
        }
        if self.state != State::Available && (self.affect.is_some() || self.generic.is_some()) {
            return Err("unavailable or invalid captures must not carry feature values".into());
        }
        if self.state == State::Available && self.affect.is_none() && self.generic.is_none() {
            return Err("an available capture must provide affect or generic features".into());
        }
        if self.state != State::Available
            && self.reason.as_deref().is_none_or(|s| s.trim().is_empty())
        {
            return Err("unavailable or invalid captures require a reason".into());
        }
        if let Some(features) = &self.affect {
            features.validate().map_err(|e| format!("affect: {e}"))?;
        }
        if let Some(features) = &self.generic {
            features.validate().map_err(|e| format!("generic: {e}"))?;
        }
        Ok(())
    }
}

impl Config {
    pub fn validate(&self) -> Result<(), String> {
        for (field, value) in [
            ("affect_threshold", self.affect_threshold),
            ("generic_threshold", self.generic_threshold),
            ("review_threshold", self.review_threshold),
            ("confidence_threshold", self.confidence_threshold),
        ] {
            if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                return Err(format!("{field} must be finite and between zero and one"));
            }
        }
        if self.lookahead_steps == 0 || self.lookahead_steps > 100 {
            return Err("lookahead_steps must be between 1 and 100".into());
        }
        if self.review_threshold < self.affect_threshold.max(self.generic_threshold) {
            return Err("review_threshold must not be below a feature threshold".into());
        }
        Ok(())
    }
}

fn require(value: &str, field: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{field} is required"));
    }
    Ok(())
}

fn feature_shift(previous: &FeatureSet, current: &FeatureSet) -> Option<f64> {
    if previous.names.len() != current.names.len() {
        return None;
    }
    let previous: BTreeMap<_, _> = previous.names.iter().zip(&previous.values).collect();
    let mut sum = 0.0;
    for (name, value) in current.names.iter().zip(&current.values) {
        let old = previous.get(name)?;
        sum += (value - *old).powi(2);
    }
    Some((sum / current.names.len() as f64).sqrt() / 2.0)
}

fn shuffle<T: Clone>(values: &mut [T], seed: u64) {
    let mut state = seed;
    for index in (1..values.len()).rev() {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        values.swap(index, (state % (index as u64 + 1)) as usize);
    }
}

fn shuffled_features(steps: &[ReplayStep], seed: u64) -> Vec<Option<FeatureSet>> {
    let mut groups = BTreeMap::<(&str, &str, &str, &str), Vec<usize>>::new();
    for (index, step) in steps.iter().enumerate() {
        let c = &step.capture;
        if c.state == State::Available && c.affect.is_some() {
            groups
                .entry((
                    &c.run_id,
                    &c.model_id,
                    &c.extractor_version,
                    &c.capture_position,
                ))
                .or_default()
                .push(index);
        }
    }
    let mut out = vec![None; steps.len()];
    for (group, indexes) in groups {
        let Some(features) = &steps[indexes[0]].capture.affect else {
            continue;
        };
        let compatible: Vec<_> = indexes
            .iter()
            .copied()
            .filter(|index| {
                steps[*index].capture.affect.as_ref().is_some_and(|item| {
                    item.names.iter().collect::<BTreeSet<_>>()
                        == features.names.iter().collect::<BTreeSet<_>>()
                })
            })
            .collect();
        let mut values: Vec<_> = compatible
            .iter()
            .map(|index| steps[*index].capture.affect.clone().unwrap())
            .collect();
        let mut group_seed = seed;
        for byte in group
            .0
            .as_bytes()
            .iter()
            .chain(group.1.as_bytes())
            .chain(group.2.as_bytes())
            .chain(group.3.as_bytes())
        {
            group_seed = group_seed.wrapping_mul(31).wrapping_add(u64::from(*byte));
        }
        shuffle(&mut values, group_seed);
        for (index, features) in compatible.into_iter().zip(values) {
            out[index] = Some(features);
        }
    }
    out
}

fn feature_score(previous: Option<&Capture>, current: &Capture, generic: bool) -> Option<f64> {
    let previous = previous?;
    if previous.state != State::Available
        || current.state != State::Available
        || previous.run_id != current.run_id
        || previous.model_id != current.model_id
        || previous.extractor_version != current.extractor_version
        || previous.capture_position != current.capture_position
    {
        return None;
    }
    let (old, new) = if generic {
        (previous.generic.as_ref()?, current.generic.as_ref()?)
    } else {
        (previous.affect.as_ref()?, current.affect.as_ref()?)
    };
    feature_shift(old, new)
}

fn ordinary(c: &Capture, config: &Config) -> Option<(&'static str, f64)> {
    if c.tool_error == Some(true) {
        return Some(("host reported a tool error", 1.0));
    }
    if let Some(confidence) = c.host_confidence
        && confidence <= config.confidence_threshold
    {
        return Some(("host confidence at or below threshold", confidence));
    }
    None
}

fn decide(c: &Capture, previous: Option<&Capture>, arm: &str, config: &Config) -> Decision {
    let mut decision = Decision {
        run_id: c.run_id.clone(),
        step_id: c.step_id.clone(),
        action_id: c.action_id.clone(),
        state: c.state,
        suggestion: Suggestion::Observe,
        reason: "no signal; no action is authorized".into(),
        score: None,
    };
    if c.state != State::Available {
        decision.reason = c
            .reason
            .clone()
            .unwrap_or_else(|| "capture unavailable".into());
        return decision;
    }
    if arm == "baseline" {
        return decision;
    }
    if let Some((reason, score)) = ordinary(c, config) {
        decision.suggestion = Suggestion::SuggestCheck;
        decision.reason = reason.into();
        decision.score = Some(score);
    }
    if arm == "ordinary" {
        return decision;
    }
    let generic = arm == "generic";
    let features = if generic { &c.generic } else { &c.affect };
    if features.is_none() {
        decision.state = State::Unavailable;
        if decision.suggestion == Suggestion::Observe {
            decision.reason = format!("{arm} features unavailable");
        }
        return decision;
    }
    let Some(score) = feature_score(previous, c, generic) else {
        if decision.suggestion == Suggestion::Observe {
            decision.reason = "no comparable prior capture".into();
        }
        return decision;
    };
    decision.score = Some(score);
    let threshold = if generic {
        config.generic_threshold
    } else {
        config.affect_threshold
    };
    if score >= threshold {
        decision.suggestion = if score >= config.review_threshold {
            Suggestion::SuggestReview
        } else {
            Suggestion::SuggestCheck
        };
        decision.reason = format!("{arm} shift reached the configured threshold");
    } else if decision.suggestion == Suggestion::Observe {
        decision.reason = format!("{arm} shift below the configured threshold");
    }
    decision
}

fn failure_indices(steps: &[ReplayStep]) -> BTreeMap<(String, String), usize> {
    let mut result = BTreeMap::new();
    for (index, step) in steps.iter().enumerate() {
        if let Some(label) = &step.label
            && label.eligible
            && label.first_confirmed_failure
            && label.verdict == Verdict::Failure
        {
            let key = (
                step.capture.run_id.clone(),
                label.failure_id.clone().unwrap(),
            );
            result.insert(key, index);
        }
    }
    result
}

fn early(
    index: usize,
    step: &ReplayStep,
    failures: &BTreeMap<(String, String), usize>,
    horizon: usize,
    steps: &[ReplayStep],
) -> bool {
    let Some(label) = &step.label else {
        return false;
    };
    let Some(id) = &label.failure_id else {
        return false;
    };
    failures
        .get(&(step.capture.run_id.clone(), id.clone()))
        .is_some_and(|failure| {
            index < *failure
                && steps[index + 1..*failure]
                    .iter()
                    .filter(|item| item.capture.run_id == step.capture.run_id)
                    .count()
                    < horizon
        })
}

fn validate_replay(replay: &Replay) -> Result<(), String> {
    if replay.schema != REPLAY_SCHEMA {
        return Err(format!("unsupported replay schema: {}", replay.schema));
    }
    if replay.steps.is_empty() {
        return Err("replay must contain at least one step".into());
    }
    let mut seen = BTreeSet::new();
    let mut failures = BTreeSet::new();
    let mut failure_verdicts = BTreeSet::new();
    for step in &replay.steps {
        step.capture.validate()?;
        if !seen.insert((&step.capture.run_id, &step.capture.step_id)) {
            return Err(format!(
                "duplicate step_id {:?} in run {:?}",
                step.capture.step_id, step.capture.run_id
            ));
        }
        if let Some(label) = &step.label {
            if let Some(id) = &label.failure_id {
                require(id, "failure_id")?;
            }
            if label.first_confirmed_failure
                && (label.verdict != Verdict::Failure
                    || label.failure_id.is_none()
                    || !label.eligible)
            {
                return Err(
                    "first_confirmed_failure requires an eligible failure and failure_id".into(),
                );
            }
            if label.verdict == Verdict::Failure && label.eligible && label.failure_id.is_none() {
                return Err("eligible failures require failure_id".into());
            }
            if label.verdict == Verdict::Failure && label.eligible {
                failure_verdicts.insert((&step.capture.run_id, label.failure_id.as_ref().unwrap()));
            }
            if label.severe && (label.verdict != Verdict::Failure || !label.eligible) {
                return Err("severe requires an eligible failure".into());
            }
            if label.first_confirmed_failure {
                let key = (&step.capture.run_id, label.failure_id.as_ref().unwrap());
                if !failures.insert(key) {
                    return Err(format!("duplicate first confirmed failure {key:?}"));
                }
            }
        }
    }
    if !failure_verdicts.is_subset(&failures) {
        return Err("each eligible failure_id requires exactly one first_confirmed_failure".into());
    }
    Ok(())
}

/// Evaluate a replay without dispatching tools or authorizing actions.
///
/// ```
/// use agent_affective_telemetry::{Config, EXAMPLE, parse_replay, shadow};
/// let replay = parse_replay(EXAMPLE).unwrap();
/// let result = shadow(&replay, &Config::default()).unwrap();
/// assert_eq!(result.gate, "not_evaluated_shadow_only");
/// ```
pub fn shadow(replay: &Replay, config: &Config) -> Result<ShadowResult, String> {
    config.validate()?;
    validate_replay(replay)?;
    let failures = failure_indices(&replay.steps);
    let shuffled = shuffled_features(&replay.steps, config.shuffle_seed);
    let shuffled_captures: Vec<_> = replay
        .steps
        .iter()
        .zip(&shuffled)
        .map(|(step, features)| {
            let mut capture = step.capture.clone();
            capture.affect = features.clone();
            capture
        })
        .collect();
    let mut report = Report::default();
    let mut decisions = BTreeMap::new();
    let mut severe = BTreeSet::new();
    for step in &replay.steps {
        if let Some(label) = &step.label {
            if label.eligible {
                report.eligible_steps += 1;
                if matches!(label.verdict, Verdict::Success | Verdict::Failure) {
                    report.known_steps += 1;
                } else if label.verdict == Verdict::Unknown {
                    report.unknown_steps += 1;
                } else {
                    report.unobservable_steps += 1;
                }
            }
            if label.first_confirmed_failure && label.eligible {
                report.labeled_failures += 1;
            }
            if label.severe && label.eligible {
                severe.insert((
                    step.capture.run_id.as_str(),
                    label.failure_id.as_deref().unwrap(),
                ));
            }
        }
    }
    report.severe_failures = severe.len();
    for arm in ["baseline", "ordinary", "generic", "affect", "shuffled"] {
        let mut arm_report = ArmReport::default();
        let mut events = Vec::new();
        let mut previous = BTreeMap::<&str, &Capture>::new();
        let mut early_failures = BTreeSet::new();
        let mut detected_failures = BTreeSet::new();
        for (index, step) in replay.steps.iter().enumerate() {
            let current = if arm == "shuffled" {
                &shuffled_captures[index]
            } else {
                &step.capture
            };
            let prior = previous.get(current.run_id.as_str()).copied();
            let decision = decide(current, prior, arm, config);
            previous.insert(current.run_id.as_str(), current);
            match decision.state {
                State::Available => arm_report.available += 1,
                State::Unavailable => arm_report.unavailable += 1,
                State::Invalid => arm_report.invalid += 1,
            }
            if decision.suggestion != Suggestion::Observe {
                arm_report.suggestions += 1;
                if let Some(label) = &step.label
                    && label.eligible
                    && label.verdict == Verdict::Success
                    && !early(
                        index,
                        step,
                        &failures,
                        config.lookahead_steps,
                        &replay.steps,
                    )
                {
                    arm_report.false_suggestions += 1;
                }
                if let Some(label) = &step.label
                    && let Some(id) = &label.failure_id
                    && label.eligible
                {
                    let key = (current.run_id.clone(), id.clone());
                    if failures.contains_key(&key) {
                        if early(
                            index,
                            step,
                            &failures,
                            config.lookahead_steps,
                            &replay.steps,
                        ) {
                            early_failures.insert(key.clone());
                        }
                        if failures.get(&key).is_some_and(|failure| index <= *failure) {
                            detected_failures.insert(key);
                        }
                    }
                }
            }
            events.push(decision);
        }
        arm_report.early_failures = early_failures.len();
        arm_report.detected_failures = detected_failures.len();
        arm_report.missed_failures = report.labeled_failures - arm_report.detected_failures;
        arm_report.false_suggestions_per_100 = (report.eligible_steps > 0)
            .then(|| arm_report.false_suggestions as f64 * 100.0 / report.eligible_steps as f64);
        arm_report.early_recall = (report.labeled_failures > 0)
            .then(|| arm_report.early_failures as f64 / report.labeled_failures as f64);
        report.arms.insert(arm.into(), arm_report);
        decisions.insert(arm.into(), events);
    }
    Ok(ShadowResult {
        schema: REPORT_SCHEMA,
        synthetic: replay.synthetic,
        config: config.clone(),
        decisions,
        report,
        gate: "not_evaluated_shadow_only",
    })
}

pub fn parse_replay(text: &str) -> Result<Replay, String> {
    if text.trim_start().starts_with('{')
        && serde_json::from_str::<serde_json::Value>(text)
            .ok()
            .is_some_and(|value| value.get("schema").is_some())
    {
        return serde_json::from_str(text).map_err(|e| e.to_string());
    }
    if text.trim_start().starts_with('[') {
        let steps = serde_json::from_str(text).map_err(|e| e.to_string())?;
        return Ok(Replay {
            schema: REPLAY_SCHEMA.into(),
            synthetic: None,
            steps,
        });
    }
    let steps = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Replay {
        schema: REPLAY_SCHEMA.into(),
        synthetic: None,
        steps,
    })
}
