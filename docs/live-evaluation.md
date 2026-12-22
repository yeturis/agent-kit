# Adaptive live evaluation

`agent-kit live` is an opt-in local controller for a feature release. It
consumes host-supplied event outcomes and decides whether a semantic judge
should score each event. It can invoke a host-provided judge, but never a
model or hosted service implicitly. It does not replay writes or change a
rubric, deployment policy, or release gate.

## Start

```sh
agent-kit live --example
mkdir -p target/agent-kit-live
cp examples/learning-environment.json target/agent-kit-live/environment.json
agent-kit live init --config examples/live-eval.json --state target/agent-kit-live/state.json
agent-kit live ingest --state target/agent-kit-live/state.json --input examples/live-events.ndjson
agent-kit live status --state target/agent-kit-live/state.json
agent-kit live approve live-pro-timeout --state target/agent-kit-live/state.json --env target/agent-kit-live/environment.json --owner workflow-owner@example.invalid
```

The example is synthetic. The approval command modifies only the ignored
scratch copy under `target/`. `init` refuses to overwrite state. `ingest`
accepts a single JSON object, an array, NDJSON, or `--input -` for stdin. A
state file is scoped to one environment, feature, release and owner. Use a new
state for another release.
`live configure --config new.json --state state.json` can change sampling,
thresholds and budgets; it refuses to change the feature, release, owner,
environment, cohort keys, window, retention or active cohort capacity.
Mutating commands hold an advisory lock on `<state>.lock`; concurrent
writers wait up to five seconds and fail explicitly if it remains busy.

## Configuration

See [the example](../examples/live-eval.json).

| Field | Meaning |
|---|---|
| `schema` | `agent-kit/live-config/v1` |
| `environment`, `feature`, `release`, `owner` | Scope and approval owner; environment and feature are lowercase slugs |
| `cohort_keys` | Configured keys to group, e.g. `tier`, `region`; missing values are separate from named values |
| `sampling.representative` | Fixed stable hash rate in `[0,1]`; independent of outcomes and targeting |
| `sampling.targeted` | Hash rate for explicit failures, errors, escalations and unseen tool paths |
| `sampling.judge_budget` | Hard maximum selections per window, global across cohorts |
| `sampling.representative_reserve` | Optional budget reserved for representative samples; default one tenth of the budget, rounded down |
| `coverage_floor_per_cohort` | Optional minimum judge selections per cohort per window; zero disables usage-based coverage |
| `sampling.coverage_reserve` | Optional global budget cap for coverage-only selections; defaults to one tenth of the budget (at least one when budget exists) when a coverage floor is configured |
| `window_seconds`, `retention_windows` | Event-time windows and retained window count, including the latest window |
| `min_observations` | Minimum known outcomes per window for drift; unknowns are not failures |
| `alert_after_windows` | Consecutive windows above the configured delta; must not exceed retention |
| `failure_rate_delta` | Minimum increase in failure rate over baseline, in `(0,1]` |
| `baseline_failure_rate` | Optional explicit global baseline; otherwise compare with the previous window |
| `cohort_baselines` | Optional list of `{cohort, failure_rate}`. More specific matching cohorts win; ties are ordered by canonical cohort key |
| `cooldown_seconds` | Minimum time between alerts for the same cohort; also at most one alert per window |
| `boost_windows`, `boosted_targeted` | Increase targeted sampling after an alert; it may not lower the configured targeted rate |
| `max_cohorts`, `max_open_proposals`, `max_alerts` | Cardinality and retained history limits |
| `judge_timeout_ms` | Host judge timeout, default 5000 |

Capacity is measured from retained windows, so an expired cohort does not
block a new cohort from advancing the watermark. Late evidence can invalidate
an obsolete boost without deleting the historical alert.

When the representative reserve is nonzero, targeted events cannot consume
that reserve until representative samples have used it. Representative
samples cannot use more than their reserve; an event that is also targeted
can still use targeted capacity. With reserve zero, sampling shares the full
budget without a guarantee for either class. When budget is exhausted the
decision reports `budget_exhausted`; missing judge input reports
`missing_judge_input`. Neither is treated as a pass.

Coverage is usage-based: each new cohort receives up to its floor of judge
selections, then stops receiving extra coverage-only samples for that window.
Representative and targeted selections already count toward the floor.
Coverage-only selections cannot use more than their reserved budget; if
traffic exceeds that budget, skipped coverage is reported. The fixed
representative sample remains separate from this biased coverage sample.
Busy stable cohorts therefore do not consume the whole coverage budget.

## Event format

```json
{
  "id":"trace-123",
  "feature":"new-feature",
  "release":"v2",
  "at":1760000000,
  "cohort":{"tier":"pro","region":"eu"},
  "outcome":"fail",
  "signals":["error","escalation","unseen_tool_path"],
  "judge_input":{"request":"sanitized input"},
  "case":{"id":"live-trace-123","input":{"request":"sanitized case"},"reference":{"end_state":"checkable result"},"source":"incident-123"}
}
```

`outcome` is `pass`, `fail` or `unknown`, supplied by the host from
deterministic checks or an external outcome. The controller does not infer
an outcome from a model claim. `signals`, `judge_input`, and `case` are
optional. A failed outcome is targeted automatically; `error`, `escalation`,
and `unseen_tool_path` also target a trace. `judge_input` is the only
payload sent to the judge; do not include raw PII, secrets or sensitive data.
The host is responsible for redaction and consent. Only events with an explicit host or selected judge failure and case evidence
create case proposals.

An event ID is idempotent within retained windows. Repeating the same ID
and content is ignored; reusing it with different content is an error.
Events older than retention are rejected. Out-of-order events in retained
windows update their own window counters, but cannot emit an alert for an
older window. A later event in the current window can emit a new alert when
enough evidence exists.

## Judge adapter

```sh
agent-kit live ingest --state state.json --input events.ndjson --judge ./judge
# For interpreters: --judge python3 --judge-arg judge.py
```

The adapter receives JSON on stdin:
`{event_id,feature,release,cohort,outcome,signals,input}`. It must output
`{"verdict":"pass"}`, `{"verdict":"fail"}`, or `{"verdict":"unknown"}`.
Judge errors are recorded in state and returned explicitly; ingestion still
persists other decisions and exits nonzero. Judge selections consume budget
even when the adapter fails or when no adapter is configured. Without an
adapter, selected events are returned with `judge: "selected"` for a host to
score. This does not implement hosted judging or a retry queue. The command
does not start a daemon: schedule the host to invoke it or feed stdin.
Selections are persisted before an external judge runs. If a process stops
after selection, the event remains pending; re-send the same event with
`--retry-pending` only if the judge is safe to retry by event ID. Completed
results are not repeated automatically. An invalid later event fails batch
preflight before any judge call.

## DBSP-inspired incremental state

The state keeps per-window global/cohort counters and rolling counters. A new
event contributes a signed delta to just those counters. Expiring a window
subtracts its contributions rather than replaying traces. Late events in
retained windows add to the affected window and rolling totals. The state
also keeps bounded event fingerprints for deduplication and bounded alert
history. This is inspired by the stream integration/differentiation and
incremental composition in
[Mihai Budiu, Frank McSherry, Leonid Ryzhyk and Val Tannen, *DBSP: Automatic Incremental View Maintenance for Rich Query Languages*](https://arxiv.org/abs/2203.16684),
2022. It is not a DBSP engine, a general query compiler or an implementation
of recursive/fixed-point DBSP operators.

## Alerts and case approval

Alerts are global and per configured cohort. Failure rate is
`failed / (passed + failed)`; `unknown` is shown separately. The configured
cohort baseline is compared first; if none matches, the previous window for
the same cohort is used when it has enough known outcomes, then the global
baseline if configured. The controller emits an
alert only after enough known outcomes and enough consecutive windows. It
boosts targeted sampling for the configured window span; it never changes
representative sampling or the release gate.

Failed events with `case` evidence propose hard cases in the state. The
configured owner must approve each one:

```sh
agent-kit live approve live-trace-123 --state target/agent-kit-live/state.json --env target/agent-kit-live/environment.json --owner owner@example.invalid
agent-kit live reject live-trace-123 --state target/agent-kit-live/state.json --owner owner@example.invalid --reason "not representative"
```

Approval adds a hard case to the environment and marks the proposal approved.
It does not alter rubrics or thresholds. The CLI compares the supplied owner
to the state and environment owner; it is not an identity/authentication
system. The host must enforce identity and protect the state and environment
files. Resolved proposals are retained in state for provenance; rotate or
archive state at the host boundary when needed.
If a previous process stopped after writing an identical case, approval is
idempotent and completes the proposal; a conflicting existing case is rejected.

## Operational boundaries

The controller is process-local and persists JSON state. Do not run multiple
writers against the same state file concurrently; the host must serialize
access. No OTLP HTTP collector or hosted judge is started by this command;
`agent-golden-eval serve` is a separate collector. Judge spending is capped
per window, not in monetary units, and selected traces are not a guarantee
that a host judge succeeded. Sampling is not an unbiased estimate for the
targeted subset; use the fixed representative subset for comparisons and
report skipped evidence separately.

## Related prior art

[Arize Phoenix](https://arize.com/docs/phoenix) turns failed production runs
into dataset examples. [OpenTelemetry's adaptive tail sampling processor](https://explorer.opentelemetry.io/collector/components/contrib/adaptivetailsamplingprocessor)
supports adaptive trace sampling. Agent Kit combines usage-based coverage
floors, defect-driven sampling and owner-approved case proposals; this is
an integration choice, not a claim that either underlying capability is new.
