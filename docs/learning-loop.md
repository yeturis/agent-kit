# Agent Kit: the agent learning loop

Agent Kit is a local Rust CLI and catalog of independent plugins. The learning
loop adds a versioned record for one consequential workflow, a result format,
and an explicit promotion/rollback ledger. It does not deploy agents, fine-tune
models, dispatch writes, automatically change permissions, or silently enable
plugins. The host remains responsible for dispatch and rollback execution.

## 1. Encode

```sh
agent-kit env init retry-triage --owner team@example.invalid --output environment.json
agent-kit env validate environment.json
agent-kit env snapshot environment.json
```

`init` refuses to overwrite an existing output. Replace the template text with
real workflow data. The environment contains `schema`, `id`, `owner`, `job`,
`rubric`, `cases`, `tools`, `policies` and `pass_threshold`. `job` names the
objective, entry, exit and downstream success outcome. Every criterion names
its statement, severity, positive weight and grader. Cases name an input and a
reference answer or checkable end state. The `kind` is `representative` or
`hard`. Cases and rubrics are private to the host; do not put secrets in a
shared repository. `validate` returns warnings for fewer than 20 cases and for
missing hard cases or critical criteria; those warnings are not a pass/fail
gate. Missing owners, references or tool approval paths are errors.

Tool modes are `none`, `mock`, `shim` and `real`. The environment records
permissions and approval paths; it does not grant access. Real write tools
require an explicit approval path. The environment ID is a lowercase slug.
The snapshot digest binds graded results to the environment file; change any
rubric or case and regrade against the new snapshot. The environment digest
does not prove who authored it.

## 2. Evaluate

Results have `schema: agent-kit/results/v1`, an environment ID and its digest,
a candidate ID, and repeated `runs`. Each run has `run_id` and `cases`; each
case has `case_id`, criterion-to-verdict mappings (`pass`, `fail`, `unknown`)
and an optional numeric cost. Unlisted criteria or environment cases are
unknown, not passes. `expert_labels` are optional, held-back labels keyed by
`run_id`, `case_id` and `criterion`. Duplicate labels are rejected.

```sh
agent-kit report --env environment.json --results baseline.json --results candidate.json
```

Critical criteria must pass. The remaining weighted score must meet the
environment's `pass_threshold`. Unknown noncritical verdicts are not treated
as passes; a known failure can still prove a case fails. The report includes
success rates per run, their range as a noise band, unknown rate, criterion
consistency across repeated runs, cost per success and judge/expert agreement.
Consistency excludes any criterion/case combination with an unknown verdict
in any run; the report exposes the eligible and total combinations.
Cost per success is absent when any case cost is missing or no case passed; it
is a sum of supplied costs divided by confirmed successes, not model spend
inferred from token counts. Judge agreement excludes deterministic criteria
and unknown expert labels; automated abstentions are reported separately.

### Native Agent Golden Eval import

Use native `agent-golden-eval evaluate --out evaluations.json` output. The
environment can give a case `golden_run_id` when the native `run_id` is not
the case ID. Each deterministic criterion can give `golden_assertion` as `A1`
through `A5` (or the full native ID, such as `A2-schema-grounding`), or `all`
for the native overall pass. By convention a criterion ID such as `a1` also
maps to `A1`. Unmapped criteria remain unknown, and the importer does not
invent semantic grades, cost or expert labels. Unknown native case IDs and
duplicate cases or runs are errors.

```sh
agent-kit env import environment.json --candidate candidate --golden run-1=evaluations-1.json --golden run-2=evaluations-2.json --output candidate.json
```

The output is a new file and cannot overwrite an existing one. The CLI never
starts Golden Eval or a hosted judge. A host can use `agent-kit loop --golden`
to produce native Golden run input separately; this import consumes Golden's
evaluation output, not its input runs.

## 3. Improve

Classify a trace object or array:

```sh
agent-kit classify trace.json
```

The classifier takes a stable `trace_id`, ordered steps with `kind` and `ok`,
and optional `name`, `error`, `cost`, `latency_ms`, `success` and a `budget`.
Step kinds are `retrieve`, `policy`, `plan`, `tool`, `model`, `check`. The
first unrecorded step is an observability defect; otherwise the first failed
step identifies environment, workflow or capability. Recognized operational
errors such as `timeout`, `rate_limited`, `throttled`, `budget_exceeded`,
`latency_exceeded` and `drift` map to operations. When `success` and a budget
are present, the report also distinguishes quality/cost quadrants. It is a
heuristic: a missing trace, unknown step outcome or a failed overall run with
no failed step remains an observability gap, not proof of a model failure.

Suggested levers are `instrument`, `context`, `workflow`, `model`, `weights`.
Weights are suggested only as a later lever; the CLI never tunes a model.
The source for the improvement ladder is Ranveer Chandra's article, credited
below. The plugin-level [live step correction](live-step-correction.md) also
checks exact targets and side effects independently before allowing completion.

## 4. Deploy through evidence

```sh
agent-kit change propose proposal.json --ledger ledger.json
agent-kit change evaluate retry-fix --env environment.json --ledger ledger.json --baseline baseline.json --candidate candidate.json
agent-kit change promote retry-fix --env environment.json --ledger ledger.json
agent-kit change rollback retry-fix --ledger ledger.json --reason "new production incident"
agent-kit change status --ledger ledger.json
```

Proposals use `id`, `environment`, `gap`, `hypothesis`, `layer`, `lever`,
`artifacts`, `owner`, `rollback_to`, optional `expires_at` (Unix seconds),
and `thresholds`. Thresholds include `objective` (`quality` or `cost`),
`min_gain` (default `0`), `max_regressions` (default `0`), `min_runs`
(default `3`, minimum `2`), `max_cost_per_success` and `min_judge_agreement`. The
quality gate requires a gain strictly above the observed noise band and at
least `min_gain`. The cost gate requires lower measured cost per success
without a quality fall beyond the noise band. Critical regressions always
block promotion, regardless of `max_regressions`. A case regresses when it
passed every baseline run and failed at least one candidate run.
Unknown case outcomes in either candidate or baseline block promotion; they
are still visible in reports. A fixed case must have explicitly failed in the
baseline and passed in every candidate run.

The ledger stores a SHA-256 hash chain and validates it before every command.
It records proposals, evaluated evidence, promotions and rollback decisions.
The genesis hash binds the ledger schema and environment; changing the
environment invalidates the chain. The baseline candidate must equal the
proposal's rollback target and, when a frontier exists, that target must be
active in it. New event timestamps cannot precede the latest timestamp
previously recorded. Mutating CLI commands hold an advisory lock on
`<ledger>.lock`; concurrent commands wait up to five seconds and fail
explicitly if the lock remains busy.
Legacy v1 ledgers using `"genesis"` remain verifiable against their proposal
environment. `agent-kit change migrate --ledger ledger.json` rewrites that
chain to the environment-bound genesis; migration is idempotent. If the
legacy history contains timestamp inversions, migration preserves them and
records the length of that history in the `schema` field as
`agent-kit/ledger/v1-legacy-timestamps/<event-count>`; subsequent events must
not precede any timestamp already recorded.
Promotion requires a passing evaluation and refuses an expired proposal.
Rollback records the proposal's `rollback_to` and the reason; it does not
execute a rollback. `--env` on promotion verifies that the snapshot matches
the evaluated environment; omit it only when the caller already established
that binding. Commands accept `--at <unix-seconds>` for reproducible records.
The ledger is not a signature or an authorization system.

## 5. Compound

Use `report --ledger ledger.json` to view change states, frontier and median
hours from proposal to promotion, alongside candidate metrics. The value is
the observed interval between proposal and promotion, not a claim about when
the gap first occurred. A promotion is not a live deployment. The host should
feed production corrections and incidents back as cases, request expert
labels, and version new rubrics and results; the kit does not do this
automatically. `agent-experience` holds independently confirmed cross-session
observations; `agent-task-state` holds provisional task-local memory.

### Live evals and rollout adaptation

The current loop is configurable at the environment and promotion boundary:
criterion severity and weight, case kind, tool mode, pass threshold, repeat
count, allowed regressions, minimum quality gain, maximum cost per success and
minimum expert/judge agreement. `agent-golden-eval` separately supports live
OpenTelemetry ingestion, rolling case selection and configurable drift
thresholds. The opt-in `agent-kit live` controller adapts judge sampling,
detects cohort drift and proposes sanitized hard cases. It never rewrites
rubrics or release gates, starts an OTLP HTTP collector, or supplies a hosted
judge. `agent-golden-eval serve` is a separate plugin command. See
[live evaluation](live-evaluation.md) for the implemented contract.

- Record feature and release IDs, cohort and eligible trace denominator; keep
  a deterministic baseline and a held-back regression suite. Compare like
  cohorts and versions and expose sampling/selection bias.
- Apply deterministic checks to all eligible, safe-to-observe events. For
  costly semantic judges, use a fixed representative sample and reserve
  additional budget for anomalies, errors, low-confidence cases and poorly
  covered cohorts. Keep a hard evaluation budget and a minimum sample per
  cohort; the sampling decision must not hide an increased traffic denominator.
- When a segment degrades beyond a configured bound, increase its targeted
  sample for the configured boost period and emit an alert. Failed events with
  explicitly supplied sanitized evidence can propose cases. Keep a sample floor
  and a cap, an evidence window, a cooldown and an owner review for rubric or
  threshold changes. Never replace the regression suite or silently lower the
  promotion bar.
- Do not repeat writes during replay. Use mocks, shims or read-only checks;
  production outcomes are observations, not permission to retry.

Comparable prior art: [LangSmith online evaluators](https://docs.langchain.com/langsmith/online-evaluations-llm-as-judge)
supports filters and sampling for production traces; [Langfuse](https://langfuse.com/docs/evaluation/get-started/online)
supports live rules, filters and sampling; [Arize Phoenix](https://arize.com/docs/phoenix)
supports live project evaluators and promotes failed runs to datasets;
[Evidently](https://docs.evidentlyai.com/metrics/preset_data_drift) documents
data drift against a reference dataset. The combination described here is
the governed adaptation loop: coverage- and defect-driven sampling, auditable
case proposals, and approval before a rubric or release gate changes.

## Synthetic walkthrough

The three checked-in cases are fictional, not a production claim. They show
one hard case closing while two existing cases keep passing. The baseline and
candidate each have three repeated runs and include explicit costs and expert
labels. The noise band is zero in this synthetic example; it is not an
expected production result. The environment warns about having fewer than 20
cases, and the native Golden import only populates mapped deterministic
criteria.

```sh
agent-kit env validate examples/learning-environment.json
agent-kit report --env examples/learning-environment.json --results examples/learning-baseline.json --results examples/learning-candidate.json
agent-kit change propose examples/learning-proposal.json --ledger target/learning-ledger.json --at 10
agent-kit change evaluate retry-fix --env examples/learning-environment.json --ledger target/learning-ledger.json --baseline examples/learning-baseline.json --candidate examples/learning-candidate.json --at 20
agent-kit change promote retry-fix --env examples/learning-environment.json --ledger target/learning-ledger.json --at 30
agent-kit change status --ledger target/learning-ledger.json
agent-kit classify examples/learning-trace.json
```

## Credits

The five-move learning-loop framing, rubric-before-skill, branch/rollback and
improvement ladder follow [Ranveer Chandra, *How to Build the Enterprise Learning Loop*](https://techcommunity.microsoft.com/blog/microsoft_365blog/how-to-build-the-enterprise-learning-loop/4582543),
Microsoft 365 Blog, December 16, 2026. Judge trust also draws on
[Zheng et al., *Judging LLM-as-a-Judge with MT-Bench and Chatbot Arena*](https://arxiv.org/abs/2306.05685),
NeurIPS 2023. This implementation is local, open-trace-based and independent
of the article's Microsoft 365 platform. [Sairam Yeturi](https://github.com/yeturis)
owns the Agent Kit implementation and plugin combination, including behavioral
MCP tool drift, exact task-bound writes, runtime proof of done, and provisional
task memory distinct from confirmed experience. [OpenTelemetry](https://opentelemetry.io/)
is the trace standard.
