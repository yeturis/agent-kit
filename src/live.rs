//! Opt-in live evaluation. Counters are maintained as signed deltas; expiring
//! windows are subtracted rather than replayed. Policy decisions are separate
//! from the agent's environment and never mutate its rubric or release gates.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::learn::{Case, CaseKind, Environment, validate_environment};

pub const CONFIG_SCHEMA: &str = "agent-kit/live-config/v1";
pub const STATE_SCHEMA: &str = "agent-kit/live-state/v1";
const GLOBAL: &str = "global";

fn default_window() -> u64 {
    300
}
fn default_retention() -> usize {
    12
}
fn default_min() -> usize {
    200
}
fn default_alert_windows() -> usize {
    2
}
fn default_delta() -> f64 {
    0.1
}
fn default_cooldown() -> u64 {
    1800
}
fn default_boost_windows() -> usize {
    2
}
fn default_one() -> f64 {
    1.0
}
fn default_max_cohorts() -> usize {
    1000
}
fn default_max_proposals() -> usize {
    100
}
fn default_max_alerts() -> usize {
    100
}
fn default_judge_timeout() -> u64 {
    5000
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Sampling {
    pub representative: f64,
    pub targeted: f64,
    pub judge_budget: usize,
    #[serde(default)]
    pub representative_reserve: Option<usize>,
    #[serde(default)]
    pub coverage_reserve: Option<usize>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Baseline {
    pub cohort: BTreeMap<String, String>,
    pub failure_rate: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub schema: String,
    pub environment: String,
    pub feature: String,
    pub release: String,
    pub owner: String,
    #[serde(default)]
    pub cohort_keys: Vec<String>,
    pub sampling: Sampling,
    #[serde(default)]
    pub coverage_floor_per_cohort: usize,
    #[serde(default = "default_window")]
    pub window_seconds: u64,
    #[serde(default = "default_retention")]
    pub retention_windows: usize,
    #[serde(default = "default_min")]
    pub min_observations: usize,
    #[serde(default = "default_alert_windows")]
    pub alert_after_windows: usize,
    #[serde(default = "default_delta")]
    pub failure_rate_delta: f64,
    #[serde(default = "default_cooldown")]
    pub cooldown_seconds: u64,
    #[serde(default = "default_boost_windows")]
    pub boost_windows: usize,
    #[serde(default = "default_one")]
    pub boosted_targeted: f64,
    #[serde(default)]
    pub baseline_failure_rate: Option<f64>,
    #[serde(default)]
    pub cohort_baselines: Vec<Baseline>,
    #[serde(default = "default_max_cohorts")]
    pub max_cohorts: usize,
    #[serde(default = "default_max_proposals")]
    pub max_open_proposals: usize,
    #[serde(default = "default_max_alerts")]
    pub max_alerts: usize,
    #[serde(default = "default_judge_timeout")]
    pub judge_timeout_ms: u64,
}

fn not_empty(value: &str) -> bool {
    !value.trim().is_empty()
}

fn slug(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && !value.ends_with('-')
        && value
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
}

fn key(cohort: &BTreeMap<String, Option<String>>) -> String {
    if cohort.is_empty() {
        return GLOBAL.into();
    }
    serde_json::to_string(cohort).expect("cohort serializes")
}

impl Config {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != CONFIG_SCHEMA {
            return Err(format!("schema must be {CONFIG_SCHEMA}"));
        }
        if !slug(&self.environment)
            || !slug(&self.feature)
            || !not_empty(&self.release)
            || !not_empty(&self.owner)
        {
            return Err(
                "environment and feature must be slugs; release and owner are required".into(),
            );
        }
        let mut names = BTreeSet::new();
        for name in &self.cohort_keys {
            if !not_empty(name) || !names.insert(name) {
                return Err(format!("invalid or duplicate cohort key: {name}"));
            }
        }
        for (name, value) in [
            ("representative", self.sampling.representative),
            ("targeted", self.sampling.targeted),
            ("boosted_targeted", self.boosted_targeted),
        ] {
            if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                return Err(format!("{name} must be in [0, 1]"));
            }
        }
        if self.boosted_targeted < self.sampling.targeted {
            return Err("boosted_targeted must not lower the targeted rate".into());
        }
        if self
            .sampling
            .representative_reserve
            .is_some_and(|reserve| reserve > self.sampling.judge_budget)
        {
            return Err("representative_reserve exceeds judge_budget".into());
        }
        if self
            .sampling
            .coverage_reserve
            .is_some_and(|reserve| reserve > self.sampling.judge_budget)
        {
            return Err("coverage_reserve exceeds judge_budget".into());
        }
        if self.reserve().saturating_add(self.coverage_reserve()) > self.sampling.judge_budget {
            return Err("representative and coverage reserves exceed judge_budget".into());
        }
        if self.coverage_floor_per_cohort == 0
            && self
                .sampling
                .coverage_reserve
                .is_some_and(|reserve| reserve > 0)
        {
            return Err("coverage_reserve requires coverage_floor_per_cohort".into());
        }
        if self.window_seconds == 0
            || self.retention_windows == 0
            || self.min_observations == 0
            || self.alert_after_windows == 0
            || self.boost_windows == 0
            || self.max_cohorts == 0
            || self.max_open_proposals == 0
            || self.max_alerts == 0
            || self.judge_timeout_ms == 0
        {
            return Err(
                "window, retention, minimums, boost, limits, and timeout must be positive".into(),
            );
        }
        if !self.failure_rate_delta.is_finite()
            || !(0.0..=1.0).contains(&self.failure_rate_delta)
            || self.failure_rate_delta == 0.0
        {
            return Err("failure_rate_delta must be in (0, 1]".into());
        }
        if self
            .baseline_failure_rate
            .is_some_and(|rate| !rate.is_finite() || !(0.0..=1.0).contains(&rate))
        {
            return Err("baseline_failure_rate must be in [0, 1]".into());
        }
        let mut baselines = BTreeSet::new();
        for baseline in &self.cohort_baselines {
            if !baseline.failure_rate.is_finite() || !(0.0..=1.0).contains(&baseline.failure_rate) {
                return Err("cohort baseline failure_rate must be in [0, 1]".into());
            }
            let baseline_key =
                serde_json::to_string(&baseline.cohort).expect("baseline serializes");
            if baseline.cohort.is_empty()
                || baseline
                    .cohort
                    .iter()
                    .any(|(name, value)| !names.contains(name) || !not_empty(value))
                || !baselines.insert(baseline_key)
            {
                return Err("cohort baselines must use configured keys and must not repeat".into());
            }
        }
        if self.alert_after_windows > self.retention_windows {
            return Err("alert_after_windows exceeds retained windows".into());
        }
        Ok(())
    }

    pub fn reserve(&self) -> usize {
        if self.sampling.representative == 0.0 {
            return 0;
        }
        self.sampling
            .representative_reserve
            .unwrap_or(self.sampling.judge_budget / 10)
    }

    pub fn coverage_reserve(&self) -> usize {
        if self.coverage_floor_per_cohort == 0 {
            return 0;
        }
        self.sampling.coverage_reserve.unwrap_or_else(|| {
            self.sampling
                .judge_budget
                .min((self.sampling.judge_budget / 10).max(1))
        })
    }
}

pub fn judge_command(
    binary: &Path,
    args: &[String],
    timeout_ms: u64,
    event: &Event,
) -> Result<Outcome, String> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let input = json!({"event_id":event.id,"feature":event.feature,"release":event.release,"cohort":event.cohort,"outcome":event.outcome,"signals":event.signals,"input":event.judge_input});
    let input = serde_json::to_vec(&input).map_err(|error| error.to_string())?;
    let mut child = Command::new(binary)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot start {}: {error}", binary.display()))?;
    let mut stdin = child.stdin.take().ok_or("judge stdin unavailable")?;
    let writer = thread::spawn(move || {
        let result = stdin.write_all(&input).and_then(|_| stdin.flush());
        drop(stdin);
        result
    });
    loop {
        if child
            .try_wait()
            .map_err(|error| error.to_string())?
            .is_some()
        {
            let output = child
                .wait_with_output()
                .map_err(|error| error.to_string())?;
            if let Err(error) = writer
                .join()
                .map_err(|_| "judge input writer panicked".to_string())?
            {
                if output.status.success() {
                    return Err(format!("judge input write failed: {error}"));
                }
            }
            if !output.status.success() {
                return Err(format!(
                    "judge failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ));
            }
            let value: Value = serde_json::from_slice(&output.stdout)
                .map_err(|error| format!("invalid judge output: {error}"))?;
            return serde_json::from_value(
                value
                    .get("verdict")
                    .cloned()
                    .ok_or("judge output missing verdict")?,
            )
            .map_err(|error| format!("invalid judge verdict: {error}"));
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            let _ = writer.join();
            return Err(format!("judge timed out after {timeout_ms}ms"));
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Pass,
    Fail,
    Unknown,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Signal {
    Error,
    Escalation,
    UnseenToolPath,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CaseEvidence {
    #[serde(default)]
    pub id: Option<String>,
    pub input: Value,
    pub reference: Value,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub id: String,
    pub feature: String,
    pub release: String,
    pub at: u64,
    #[serde(default)]
    pub cohort: BTreeMap<String, String>,
    pub outcome: Outcome,
    #[serde(default)]
    pub signals: Vec<Signal>,
    #[serde(default)]
    pub judge_input: Option<Value>,
    #[serde(default)]
    pub case: Option<CaseEvidence>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Counts {
    pub eligible: u64,
    pub passed: u64,
    pub failed: u64,
    pub unknown: u64,
    pub representative: u64,
    pub targeted: u64,
    pub judge_selected: u64,
    pub representative_judge: u64,
    pub targeted_judge: u64,
    #[serde(default)]
    pub coverage_candidates: u64,
    #[serde(default)]
    pub coverage_judge: u64,
    pub judge_budget_skipped: u64,
    pub judge_missing_input: u64,
    pub judge_passed: u64,
    pub judge_failed: u64,
    pub judge_unknown: u64,
    pub judge_errors: u64,
}

impl Counts {
    fn change(&mut self, other: &Self, add: bool) {
        let update = |left: &mut u64, right: u64| {
            if add {
                *left += right;
            } else {
                *left = left.saturating_sub(right);
            }
        };
        update(&mut self.eligible, other.eligible);
        update(&mut self.passed, other.passed);
        update(&mut self.failed, other.failed);
        update(&mut self.unknown, other.unknown);
        update(&mut self.representative, other.representative);
        update(&mut self.targeted, other.targeted);
        update(&mut self.judge_selected, other.judge_selected);
        update(&mut self.representative_judge, other.representative_judge);
        update(&mut self.targeted_judge, other.targeted_judge);
        update(&mut self.coverage_candidates, other.coverage_candidates);
        update(&mut self.coverage_judge, other.coverage_judge);
        update(&mut self.judge_budget_skipped, other.judge_budget_skipped);
        update(&mut self.judge_missing_input, other.judge_missing_input);
        update(&mut self.judge_passed, other.judge_passed);
        update(&mut self.judge_failed, other.judge_failed);
        update(&mut self.judge_unknown, other.judge_unknown);
        update(&mut self.judge_errors, other.judge_errors);
    }

    pub fn failure_rate(&self) -> Option<f64> {
        let known = self.passed + self.failed;
        (known > 0).then(|| self.failed as f64 / known as f64)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CohortCounts {
    pub cohort: BTreeMap<String, Option<String>>,
    pub counts: Counts,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Window {
    pub global: Counts,
    pub cohorts: BTreeMap<String, CohortCounts>,
}

impl Window {
    fn update(&mut self, cohort: &BTreeMap<String, Option<String>>, delta: &Counts, add: bool) {
        self.global.change(delta, add);
        if cohort.is_empty() {
            return;
        }
        let key = key(cohort);
        if add {
            self.cohorts
                .entry(key)
                .or_insert_with(|| CohortCounts {
                    cohort: cohort.clone(),
                    counts: Counts::default(),
                })
                .counts
                .change(delta, true);
        } else if let Some(value) = self.cohorts.get_mut(&key) {
            value.counts.change(delta, false);
            if value.counts.eligible == 0 {
                self.cohorts.remove(&key);
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Streak {
    pub window: u64,
    pub consecutive: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Alert {
    pub window: u64,
    pub cohort: BTreeMap<String, Option<String>>,
    pub failure_rate: f64,
    pub baseline: f64,
    pub eligible: u64,
    pub known: u64,
    pub boost_until: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProposalStatus {
    Proposed,
    Approved,
    Rejected,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Proposal {
    pub id: String,
    pub event: String,
    pub created_at: u64,
    pub cohort: BTreeMap<String, Option<String>>,
    pub evidence: CaseEvidence,
    pub status: ProposalStatus,
    pub reviewer: Option<String>,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct JudgeRecord {
    pub window: u64,
    pub verdict: Option<Outcome>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub schema: String,
    pub config: Config,
    pub watermark: Option<u64>,
    #[serde(default)]
    pub latest_at: Option<u64>,
    pub windows: BTreeMap<u64, Window>,
    pub rolling: Window,
    pub seen: BTreeMap<String, (u64, String)>,
    pub cohort_keys: BTreeSet<String>,
    pub streaks: BTreeMap<String, Streak>,
    pub last_alert: BTreeMap<String, (u64, u64)>,
    pub boosts: BTreeMap<String, (u64, u64)>,
    pub alerts: Vec<Alert>,
    pub proposals: BTreeMap<String, Proposal>,
    #[serde(default)]
    pub judges: BTreeMap<String, JudgeRecord>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Decision {
    pub event: String,
    pub duplicate: bool,
    pub window: u64,
    pub cohort: BTreeMap<String, Option<String>>,
    pub representative: bool,
    pub target_candidate: bool,
    pub targeted: bool,
    pub coverage_candidate: bool,
    pub coverage_floor_met: bool,
    pub boosted: bool,
    pub judge: String,
    pub judge_reason: Option<String>,
    pub judge_verdict: Option<Outcome>,
    pub judge_error: Option<String>,
    pub proposal: Option<String>,
    pub proposal_skipped: Option<String>,
    pub alerts: Vec<Alert>,
}

fn digest(value: &str) -> String {
    let bytes = Sha256::digest(value.as_bytes());
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn fingerprint(event: &Event) -> Result<String, String> {
    serde_json::to_string(event)
        .map(|value| digest(&value))
        .map_err(|error| error.to_string())
}

fn sampled(salt: &str, feature: &str, release: &str, event: &str, rate: f64) -> bool {
    if rate <= 0.0 {
        return false;
    }
    if rate >= 1.0 {
        return true;
    }
    let hash = Sha256::digest(
        serde_json::to_vec(&[salt, feature, release, event]).expect("sample key serializes"),
    );
    let value = u64::from_be_bytes(hash[..8].try_into().expect("eight digest bytes"));
    (value as f64 / u64::MAX as f64) < rate
}

fn outcome_delta(outcome: Outcome, counts: &mut Counts) {
    match outcome {
        Outcome::Pass => counts.passed += 1,
        Outcome::Fail => counts.failed += 1,
        Outcome::Unknown => counts.unknown += 1,
    }
}

impl State {
    pub fn new(config: Config) -> Result<Self, String> {
        config.validate()?;
        Ok(Self {
            schema: STATE_SCHEMA.into(),
            config,
            watermark: None,
            latest_at: None,
            windows: BTreeMap::new(),
            rolling: Window::default(),
            seen: BTreeMap::new(),
            cohort_keys: BTreeSet::new(),
            streaks: BTreeMap::new(),
            last_alert: BTreeMap::new(),
            boosts: BTreeMap::new(),
            alerts: Vec::new(),
            proposals: BTreeMap::new(),
            judges: BTreeMap::new(),
        })
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.schema != STATE_SCHEMA {
            return Err(format!("schema must be {STATE_SCHEMA}"));
        }
        self.config.validate()
    }

    pub fn configure(&mut self, config: Config) -> Result<(), String> {
        self.validate()?;
        config.validate()?;
        if config.environment != self.config.environment
            || config.feature != self.config.feature
            || config.release != self.config.release
            || config.owner != self.config.owner
            || config.cohort_keys != self.config.cohort_keys
            || config.window_seconds != self.config.window_seconds
            || config.retention_windows != self.config.retention_windows
            || config.max_cohorts
                < self
                    .active_cohorts(self.watermark.map_or(0, |window| {
                        window.saturating_sub(self.config.retention_windows as u64 - 1)
                    }))
                    .len()
        {
            return Err("feature, release, owner, environment, cohort keys, window, retention and active cohort capacity are immutable; create a new state".into());
        }
        self.config = config;
        Ok(())
    }

    fn cohort(&self, event: &Event) -> BTreeMap<String, Option<String>> {
        self.config
            .cohort_keys
            .iter()
            .map(|name| (name.clone(), event.cohort.get(name).cloned()))
            .collect()
    }

    fn expire(&mut self, current: u64) {
        let cutoff = current.saturating_sub(self.config.retention_windows as u64 - 1);
        let expired: Vec<_> = self
            .windows
            .keys()
            .copied()
            .filter(|window| *window < cutoff)
            .collect();
        for index in expired {
            if let Some(window) = self.windows.remove(&index) {
                self.rolling.global.change(&window.global, false);
                for (id, cohort) in window.cohorts {
                    if let Some(value) = self.rolling.cohorts.get_mut(&id) {
                        value.counts.change(&cohort.counts, false);
                        if value.counts.eligible == 0 {
                            self.rolling.cohorts.remove(&id);
                        }
                    }
                }
            }
        }
        self.seen
            .retain(|_, (at, _)| *at / self.config.window_seconds >= cutoff);
        self.streaks.retain(|_, value| value.window >= cutoff);
        self.judges.retain(|_, value| value.window >= cutoff);
        self.last_alert.retain(|_, (_, window)| *window >= cutoff);
        self.boosts.retain(|_, (_, end)| *end >= current);
        self.cohort_keys
            .retain(|id| self.rolling.cohorts.contains_key(id));
    }

    fn active_cohorts(&self, cutoff: u64) -> BTreeSet<String> {
        self.windows
            .iter()
            .filter(|(window, _)| **window >= cutoff)
            .flat_map(|(_, window)| window.cohorts.keys().cloned())
            .collect()
    }

    fn invalidate_boost(&mut self, id: &str, window: u64, future: bool) {
        if self.boosts.get(id).is_some_and(|(start, _)| {
            if future {
                *start >= window
            } else {
                *start == window
            }
        }) {
            self.boosts.remove(id);
        }
    }

    fn baseline(
        &self,
        cohort_key: &str,
        cohort: &BTreeMap<String, Option<String>>,
        window: u64,
    ) -> Option<f64> {
        if cohort_key == GLOBAL {
            if let Some(rate) = self.config.baseline_failure_rate {
                return Some(rate);
            }
        } else {
            let mut matches: Vec<_> = self
                .config
                .cohort_baselines
                .iter()
                .filter(|baseline| {
                    baseline.cohort.iter().all(|(name, value)| {
                        cohort.get(name).and_then(Option::as_ref) == Some(value)
                    })
                })
                .collect();
            matches.sort_by(|a, b| {
                b.cohort.len().cmp(&a.cohort.len()).then_with(|| {
                    serde_json::to_string(&a.cohort)
                        .expect("baseline serializes")
                        .cmp(&serde_json::to_string(&b.cohort).expect("baseline serializes"))
                })
            });
            if let Some(baseline) = matches.first() {
                return Some(baseline.failure_rate);
            }
        }
        if let Some(prior) = window
            .checked_sub(1)
            .and_then(|index| self.windows.get(&index))
        {
            let counts = if cohort.is_empty() {
                Some(&prior.global)
            } else {
                prior.cohorts.get(cohort_key).map(|value| &value.counts)
            };
            if let Some(counts) = counts.filter(|counts| {
                counts.passed + counts.failed >= self.config.min_observations as u64
            }) {
                if let Some(rate) = counts.failure_rate() {
                    return Some(rate);
                }
            }
        }
        self.config.baseline_failure_rate
    }

    fn alerts(
        &mut self,
        window: u64,
        at: u64,
        cohort: &BTreeMap<String, Option<String>>,
    ) -> Vec<Alert> {
        let mut emitted = Vec::new();
        let mut keys = vec![(GLOBAL.to_owned(), BTreeMap::new())];
        if !cohort.is_empty() {
            keys.push((key(cohort), cohort.clone()));
        }
        for (id, cohort) in keys {
            let Some(current) = self.windows.get(&window) else {
                continue;
            };
            let counts = if id == GLOBAL {
                &current.global
            } else if let Some(value) = current.cohorts.get(&id) {
                &value.counts
            } else {
                continue;
            };
            let known = counts.passed + counts.failed;
            let Some(rate) = counts
                .failure_rate()
                .filter(|_| known >= self.config.min_observations as u64)
            else {
                if !self
                    .streaks
                    .get(&id)
                    .is_some_and(|old| old.window.checked_add(1) == Some(window))
                {
                    self.streaks.insert(
                        id.clone(),
                        Streak {
                            window,
                            consecutive: 0,
                        },
                    );
                }
                self.invalidate_boost(&id, window, true);
                continue;
            };
            let Some(baseline) = self.baseline(&id, &cohort, window) else {
                if !self
                    .streaks
                    .get(&id)
                    .is_some_and(|old| old.window.checked_add(1) == Some(window))
                {
                    self.streaks.insert(
                        id.clone(),
                        Streak {
                            window,
                            consecutive: 0,
                        },
                    );
                }
                self.invalidate_boost(&id, window, true);
                continue;
            };
            let breached = rate - baseline >= self.config.failure_rate_delta - 1e-9;
            let previous = self.streaks.get(&id);
            let consecutive = if breached {
                if previous.is_some_and(|old| old.window == window) {
                    previous.map_or(1, |old| old.consecutive.max(1))
                } else if previous.is_some_and(|old| old.window.checked_add(1) == Some(window)) {
                    previous.map_or(1, |old| old.consecutive + 1)
                } else {
                    1
                }
            } else {
                0
            };
            self.streaks.insert(
                id.clone(),
                Streak {
                    window,
                    consecutive,
                },
            );
            if consecutive < self.config.alert_after_windows {
                self.invalidate_boost(&id, window, !breached);
                continue;
            }
            let boost_until = window.saturating_add(self.config.boost_windows as u64 - 1);
            self.boosts.insert(id.clone(), (window, boost_until));
            if self
                .last_alert
                .get(&id)
                .is_some_and(|(last_at, last_window)| {
                    *last_window == window
                        || at.saturating_sub(*last_at) < self.config.cooldown_seconds
                })
            {
                continue;
            }
            let alert = Alert {
                window,
                cohort,
                failure_rate: rate,
                baseline,
                eligible: counts.eligible,
                known,
                boost_until,
            };
            self.last_alert.insert(id.clone(), (at, window));
            self.alerts.push(alert.clone());
            if self.alerts.len() > self.config.max_alerts {
                let excess = self.alerts.len() - self.config.max_alerts;
                self.alerts.drain(..excess);
            }
            emitted.push(alert);
        }
        emitted
    }

    pub fn preflight(&self, events: &[Event]) -> Result<(), String> {
        self.validate()?;
        let mut seen = BTreeMap::new();
        let current = events
            .iter()
            .map(|event| event.at / self.config.window_seconds)
            .max()
            .map_or(self.watermark, |window| {
                Some(self.watermark.map_or(window, |mark| mark.max(window)))
            });
        let cutoff = current
            .map(|window| window.saturating_sub(self.config.retention_windows as u64 - 1))
            .unwrap_or(0);
        let mut projected = self.active_cohorts(cutoff);
        for event in events {
            if !not_empty(&event.id)
                || event.feature != self.config.feature
                || event.release != self.config.release
            {
                return Err(format!("event {} has invalid scope", event.id));
            }
            if event
                .cohort
                .iter()
                .any(|(name, value)| !self.config.cohort_keys.contains(name) || !not_empty(value))
            {
                return Err(format!(
                    "event {} has invalid cohort keys or values",
                    event.id
                ));
            }
            if event.at / self.config.window_seconds < cutoff {
                return Err(format!("event {} is outside retained windows", event.id));
            }
            let fingerprint = fingerprint(event)?;
            let identity = (event.at, fingerprint);
            if self
                .seen
                .get(&event.id)
                .is_some_and(|prior| prior != &identity)
                || seen
                    .insert(event.id.clone(), identity.clone())
                    .is_some_and(|prior| prior != identity)
            {
                return Err(format!(
                    "event {} was already observed with different content",
                    event.id
                ));
            }
            let cohort = self.cohort(event);
            if !cohort.is_empty() {
                projected.insert(key(&cohort));
                if projected.len() > self.config.max_cohorts {
                    return Err(format!("cohort limit {} reached", self.config.max_cohorts));
                }
            }
        }
        Ok(())
    }

    fn proposal(
        &mut self,
        event: &Event,
        cohort: &BTreeMap<String, Option<String>>,
        failed: bool,
    ) -> (Option<String>, Option<String>) {
        let Some(evidence) = &event.case else {
            return (None, None);
        };
        if !failed {
            return (
                None,
                Some("case evidence is only proposed for explicit host or judge failures".into()),
            );
        }
        let id = evidence
            .id
            .clone()
            .unwrap_or_else(|| format!("live-{}", &digest(&event.id)[..16]));
        if !slug(&id) {
            return (
                None,
                Some("case proposal ID must be a lowercase slug".into()),
            );
        }
        if evidence.reference.is_null() {
            return (
                None,
                Some("case proposal needs a reference or checkable end state".into()),
            );
        }
        if let Some(existing) = self.proposals.get(&id) {
            if existing.event != event.id {
                return (
                    None,
                    Some(format!("case proposal ID {id} belongs to another event")),
                );
            }
            return (Some(id), None);
        }
        if self
            .proposals
            .values()
            .filter(|p| p.status == ProposalStatus::Proposed)
            .count()
            >= self.config.max_open_proposals
        {
            return (
                None,
                Some(
                    "open proposal limit reached; owner must approve or reject existing proposals"
                        .into(),
                ),
            );
        }
        let mut evidence = evidence.clone();
        if evidence
            .source
            .as_deref()
            .is_none_or(|value| !not_empty(value))
        {
            evidence.source = Some(format!("live-event:{}", event.id));
        }
        self.proposals.insert(
            id.clone(),
            Proposal {
                id: id.clone(),
                event: event.id.clone(),
                created_at: event.at,
                cohort: cohort.clone(),
                evidence,
                status: ProposalStatus::Proposed,
                reviewer: None,
                reason: None,
            },
        );
        (Some(id), None)
    }

    pub fn ingest<F>(&mut self, event: &Event, judge: Option<&mut F>) -> Result<Decision, String>
    where
        F: FnMut(&Event) -> Result<Outcome, String>,
    {
        self.validate()?;
        if !not_empty(&event.id)
            || event.feature != self.config.feature
            || event.release != self.config.release
        {
            return Err("event ID, feature and release must match the live configuration".into());
        }
        if event
            .cohort
            .iter()
            .any(|(name, value)| !self.config.cohort_keys.contains(name) || !not_empty(value))
        {
            return Err("event cohort contains unconfigured keys or empty values".into());
        }
        let window = event.at / self.config.window_seconds;
        let cohort = self.cohort(event);
        let cohort_id = key(&cohort);
        let fingerprint = fingerprint(event)?;
        if let Some(prior) = self.seen.get(&event.id) {
            if prior != &(event.at, fingerprint) {
                return Err(format!(
                    "event {} was already observed with different content",
                    event.id
                ));
            }
            let record = self.judges.get(&event.id);
            let judge = record.map_or("duplicate", |record| {
                if record.verdict.is_some() {
                    "judged"
                } else if record.error.is_some() {
                    "failed"
                } else {
                    "pending"
                }
            });
            return Ok(Decision {
                event: event.id.clone(),
                duplicate: true,
                window,
                cohort,
                representative: false,
                target_candidate: false,
                targeted: false,
                coverage_candidate: false,
                coverage_floor_met: false,
                boosted: false,
                judge: judge.into(),
                judge_reason: None,
                judge_verdict: record.and_then(|record| record.verdict),
                judge_error: record.and_then(|record| record.error.clone()),
                proposal: None,
                proposal_skipped: None,
                alerts: Vec::new(),
            });
        }
        let current = self.watermark.map_or(window, |mark| mark.max(window));
        let cutoff = current.saturating_sub(self.config.retention_windows as u64 - 1);
        if window < cutoff {
            return Err(format!(
                "event {} is outside the retained window range",
                event.id
            ));
        }
        let active = self.active_cohorts(cutoff);
        if !cohort.is_empty()
            && !active.contains(&cohort_id)
            && active.len() >= self.config.max_cohorts
        {
            return Err(format!(
                "cohort limit {} reached; configure a higher limit or use a new state",
                self.config.max_cohorts
            ));
        }
        if self.watermark.is_none_or(|mark| current > mark) {
            self.watermark = Some(current);
            self.expire(current);
        }
        self.latest_at = Some(
            self.latest_at
                .map_or(event.at, |latest| latest.max(event.at)),
        );
        if !cohort.is_empty() {
            self.cohort_keys.insert(cohort_id.clone());
        }
        let representative = sampled(
            "representative",
            &event.feature,
            &event.release,
            &event.id,
            self.config.sampling.representative,
        );
        let is_target = event.outcome == Outcome::Fail || !event.signals.is_empty();
        let boosted = self
            .boosts
            .get(&cohort_id)
            .is_some_and(|(start, end)| *start <= window && window <= *end)
            || self
                .boosts
                .get(GLOBAL)
                .is_some_and(|(start, end)| *start <= window && window <= *end);
        let target_rate = if boosted {
            self.config.boosted_targeted
        } else {
            self.config.sampling.targeted
        };
        let targeted = is_target
            && sampled(
                "targeted",
                &event.feature,
                &event.release,
                &event.id,
                target_rate,
            );
        let prior_counts = self.windows.get(&window).and_then(|current| {
            if cohort.is_empty() {
                Some(&current.global)
            } else {
                current.cohorts.get(&cohort_id).map(|value| &value.counts)
            }
        });
        let prior_judged = prior_counts.map_or(0, |counts| counts.judge_selected);
        let coverage_candidate = self.config.coverage_floor_per_cohort > 0
            && prior_judged < self.config.coverage_floor_per_cohort as u64;
        let mut delta = Counts {
            eligible: 1,
            representative: u64::from(representative),
            targeted: u64::from(targeted),
            coverage_candidates: u64::from(coverage_candidate),
            ..Counts::default()
        };
        outcome_delta(event.outcome, &mut delta);
        let mut judge_verdict = None;
        let mut judge_error = None;
        let mut judge_reason = None;
        let judge = if !representative && !targeted && !coverage_candidate {
            "not_sampled".into()
        } else if event.judge_input.is_none() {
            delta.judge_missing_input = 1;
            "missing_judge_input".into()
        } else {
            let counts = self.windows.entry(window).or_default();
            let used = counts.global.judge_selected as usize;
            let reserve = self.config.reserve();
            let coverage_reserve = self.config.coverage_reserve();
            let representative_limit = if reserve > 0 {
                reserve
            } else {
                self.config
                    .sampling
                    .judge_budget
                    .saturating_sub(coverage_reserve)
                    + (counts.global.coverage_judge as usize).min(coverage_reserve)
            };
            let representative_available = representative
                && (reserve == 0 || counts.global.representative_judge < reserve as u64)
                && used < representative_limit;
            let targeted_limit = self
                .config
                .sampling
                .judge_budget
                .saturating_sub(reserve)
                .saturating_sub(coverage_reserve)
                + (counts.global.representative_judge as usize).min(reserve)
                + (counts.global.coverage_judge as usize).min(coverage_reserve);
            let targeted_available = targeted && used < targeted_limit;
            let coverage_available = coverage_candidate
                && counts.global.coverage_judge < coverage_reserve as u64
                && used < self.config.sampling.judge_budget;
            let available = representative_available || targeted_available || coverage_available;
            if !available {
                delta.judge_budget_skipped = 1;
                "budget_exhausted".into()
            } else {
                delta.judge_selected = 1;
                if representative_available {
                    delta.representative_judge = 1;
                    judge_reason = Some("representative".into());
                } else if targeted_available {
                    delta.targeted_judge = 1;
                    judge_reason = Some("targeted".into());
                } else {
                    delta.coverage_judge = 1;
                    judge_reason = Some("coverage".into());
                }
                if let Some(judge) = judge {
                    match judge(event) {
                        Ok(verdict) => {
                            judge_verdict = Some(verdict);
                            match verdict {
                                Outcome::Pass => delta.judge_passed = 1,
                                Outcome::Fail => delta.judge_failed = 1,
                                Outcome::Unknown => delta.judge_unknown = 1,
                            }
                            "judged".into()
                        }
                        Err(error) => {
                            delta.judge_errors = 1;
                            judge_error = Some(error);
                            "failed".into()
                        }
                    }
                } else {
                    "selected".into()
                }
            }
        };
        self.windows
            .entry(window)
            .or_default()
            .update(&cohort, &delta, true);
        self.rolling.update(&cohort, &delta, true);
        self.seen.insert(event.id.clone(), (event.at, fingerprint));
        if delta.judge_selected > 0 {
            self.judges.insert(
                event.id.clone(),
                JudgeRecord {
                    window,
                    verdict: judge_verdict,
                    error: judge_error.clone(),
                },
            );
        }
        let (proposal, proposal_skipped) = self.proposal(
            event,
            &cohort,
            event.outcome == Outcome::Fail || judge_verdict == Some(Outcome::Fail),
        );
        let mut alerts = Vec::new();
        if let Some(latest) = self.watermark {
            for index in window..=latest {
                alerts.extend(self.alerts(index, self.latest_at.unwrap_or(event.at), &cohort));
            }
        }
        Ok(Decision {
            event: event.id.clone(),
            duplicate: false,
            window,
            cohort,
            representative,
            target_candidate: is_target,
            targeted,
            coverage_candidate,
            coverage_floor_met: self.config.coverage_floor_per_cohort > 0
                && prior_judged + delta.judge_selected
                    >= self.config.coverage_floor_per_cohort as u64,
            boosted,
            judge,
            judge_reason,
            judge_verdict,
            judge_error,
            proposal,
            proposal_skipped,
            alerts,
        })
    }

    pub fn record_judge(
        &mut self,
        event: &Event,
        result: Result<Outcome, String>,
    ) -> Result<(Option<String>, Option<String>), String> {
        let record = self
            .judges
            .get(&event.id)
            .ok_or_else(|| format!("event {} has no judge selection", event.id))?;
        if let Some(verdict) = record.verdict {
            return if result.as_ref().ok() == Some(&verdict) {
                Ok((None, None))
            } else {
                Err("judge result conflicts with a completed selection".into())
            };
        }
        if let Some(error) = &record.error {
            return if result.as_ref().err() == Some(error) {
                Ok((None, None))
            } else {
                Err("judge result conflicts with a completed selection".into())
            };
        }
        let window = record.window;
        let mut delta = Counts::default();
        match &result {
            Ok(Outcome::Pass) => delta.judge_passed = 1,
            Ok(Outcome::Fail) => delta.judge_failed = 1,
            Ok(Outcome::Unknown) => delta.judge_unknown = 1,
            Err(_) => delta.judge_errors = 1,
        }
        let cohort = self.cohort(event);
        self.windows
            .entry(window)
            .or_default()
            .update(&cohort, &delta, true);
        self.rolling.update(&cohort, &delta, true);
        let record = self.judges.get_mut(&event.id).expect("record exists");
        record.verdict = result.as_ref().ok().copied();
        record.error = result.as_ref().err().cloned();
        Ok(self.proposal(
            event,
            &cohort,
            event.outcome == Outcome::Fail || result.as_ref().ok() == Some(&Outcome::Fail),
        ))
    }

    pub fn approve(
        &mut self,
        id: &str,
        owner: &str,
        environment: &mut Environment,
    ) -> Result<(), String> {
        self.validate()?;
        let check = validate_environment(environment);
        if !check.valid {
            return Err(check.errors.join("; "));
        }
        if owner != self.config.owner
            || environment.owner != owner
            || environment.id != self.config.environment
        {
            return Err("approval requires the configured environment owner".into());
        }
        let proposal = self
            .proposals
            .get(id)
            .ok_or_else(|| format!("unknown proposal: {id}"))?;
        if proposal.status == ProposalStatus::Rejected {
            return Err(format!("proposal {id} is not awaiting approval"));
        }
        let evidence = &proposal.evidence;
        let expected = Case {
            id: id.into(),
            kind: CaseKind::Hard,
            input: evidence.input.clone(),
            reference: evidence.reference.clone(),
            source: evidence.source.clone(),
            golden_run_id: None,
        };
        if let Some(existing) = environment.cases.iter().find(|case| case.id == id) {
            if existing != &expected {
                return Err(format!(
                    "environment already contains a different case {id}"
                ));
            }
        } else {
            environment.cases.push(expected);
        }
        let proposal = self.proposals.get_mut(id).expect("proposal exists");
        proposal.status = ProposalStatus::Approved;
        proposal.reviewer = Some(owner.into());
        Ok(())
    }

    pub fn reject(&mut self, id: &str, owner: &str, reason: &str) -> Result<(), String> {
        self.validate()?;
        if owner != self.config.owner || !not_empty(reason) {
            return Err("rejection requires the configured owner and a reason".into());
        }
        let proposal = self
            .proposals
            .get_mut(id)
            .ok_or_else(|| format!("unknown proposal: {id}"))?;
        if proposal.status != ProposalStatus::Proposed {
            return Err(format!("proposal {id} is not awaiting approval"));
        }
        proposal.status = ProposalStatus::Rejected;
        proposal.reviewer = Some(owner.into());
        proposal.reason = Some(reason.into());
        Ok(())
    }

    pub fn status(&self) -> Result<Value, String> {
        self.validate()?;
        let current = self.watermark.and_then(|index| self.windows.get(&index));
        let coverage = current.map(|window| {
            let floor = self.config.coverage_floor_per_cohort as u64;
            if self.config.cohort_keys.is_empty() {
                vec![json!({"cohort":{},"selected":window.global.judge_selected,"floor":floor,"met":floor > 0 && window.global.judge_selected >= floor})]
            } else {
                window.cohorts.values().map(|cohort| json!({"cohort":cohort.cohort,"selected":cohort.counts.judge_selected,"floor":floor,"met":floor > 0 && cohort.counts.judge_selected >= floor})).collect::<Vec<_>>()
            }
        }).unwrap_or_default();
        let proposals = self.proposals.values().map(|p| json!({"id":p.id,"event":p.event,"created_at":p.created_at,"cohort":p.cohort,"status":p.status,"reviewer":p.reviewer,"reason":p.reason})).collect::<Vec<_>>();
        let pending_judges = self
            .judges
            .iter()
            .filter(|(_, record)| record.verdict.is_none() && record.error.is_none())
            .map(|(id, _)| id)
            .collect::<Vec<_>>();
        Ok(
            json!({"environment":self.config.environment,"feature":self.config.feature,"release":self.config.release,"watermark":self.watermark,"current":current,"rolling":self.rolling,"boosts":self.boosts,"alerts":self.alerts,"proposals":proposals,"coverage":coverage,"pending_judges":pending_judges}),
        )
    }
}
