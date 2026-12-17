# Live step correction: from a report card to a nervous system

Status: implemented as an optional `agent-kit loop` host controller and `agent_kit::step` Rust SDK. The host owns dispatch, sensing, authority, and model selection. The controller does not silently enable every plugin or own a hosted service.

## Why this matters

Today's evals often grade a finished run. They can tell us that an agent failed, but by then a wrong assumption may already have affected several actions, contaminated later context, or reached a user. A live correction loop evaluates the boundary between each action and its next decision. It can stop, reconcile, or correct a gap before that gap spreads.

The proposed change is **predict, act, sense, compare, correct**. The agent predicts the effect, acts, and an independent checker observes the target. The difference between expected and actual results determines whether the run continues, retries a safe action, switches models, asks a human, or stops. The same records then feed offline evals. A failure is no longer only a score at the end: it is a correction opportunity while the run is still going.

The brain analogy is useful, not a claim about model internals: dopamine is associated with prediction error, and the cerebellum compares predicted and actual results. The engineering requirement is simpler: preserve the prediction outside the model context and compare it with evidence produced independently of that context. An agent's confidence or final message is not an independent sensor.

## Run it

```sh
agent-kit loop --example
agent-kit loop --golden-example
agent-kit loop loop-config.json steps.json
agent-kit loop --golden loop-config.json steps.json > golden-runs.json
```

The offline example uses checked-in synthetic events and never emits a signed receipt. It shows a lost shipping write reconciled by idempotency key, a deterministic mismatch corrected and independently re-verified, an unobservable send that blocks `done`, and a read timeout that retries only the read. The native Golden export is accepted by `agent-golden-eval ingest --input golden-runs.json`. The host must set a unique `run_id` when it needs to avoid overwriting prior runs for the same task.

Live configuration:

```json
{
  "mode": "live",
  "proof_binary": "agent-proof-of-done",
  "catalog": {"tools":[{"name":"update_shipping","kind":"write","observable":true,"inverse":"get_shipping"},{"name":"get_shipping","kind":"read","observable":true}]},
  "action": {"binary":"host-action-adapter","timeout_ms":5000},
  "sense": {"binary":"host-read-adapter","timeout_ms":5000},
  "max_read_attempts":2,
  "max_retries":0
}
```

The host supplies `AGENT_PROOF_KEY` to the controller process; it is never a JSON field. The action adapter receives `task_id`, `action_id`, `tool`, `input`, `kind`, and optional `idempotency_key` as JSON on stdin. It returns `{"outcome":"success"}`, `rejected_before_effect`, `timeout`, `failed`, or `unknown`. The independent sense adapter receives the same binding and returns an observation or `{"observations":[...]}`. It must be separate from the model context and from the action's own response. The controller validates signed pre/post/final Proof of Done receipts. It does not auto-run a correction or a model switch: decisions are returned to the host.

Steps are a JSON array. Each step has `task_id`, `action_id`, `tool`, `expected_input`, and host-captured `actual_input`. The two inputs must match exactly before dispatch. Optional fields include `kind`, `observability`, `idempotency_key`, `semantic`, `correction_available`, `retry_safe`, `attempt`, `terminal_claim`, `injected_gap`, `corrects_action_id`, `reasoning_failure`, `model_switch_allowed`, and `timestamp` (Unix seconds as a string). `reasoning_failure` and `model_switch_allowed` are host-owned facts, not model confidence. The host must reserve the switch through Agent Run Budget before allowing it.

`event_file` appends normalized NDJSON. `event_sink` can send each event to another command. `judge` is optional and runs only for explicitly semantic confirmed effects; `escalation` can forward only conclusive Proof of Done labels. The output hashes expected and actual input and idempotency keys; it does not include raw input values. Host adapters must not put secrets in stderr.

## The inner loop

| Step | What happens | What it must not become |
|---|---|---|
| 1. Predict | Before dispatch, record the expected change and, optionally, the agent's confidence. The host binds the task, action ID, target, exact arguments, and applicable policy. | A model's confidence or prediction does not authorize dispatch. The host captures the actual arguments; it must not let the model rewrite what was sent. |
| 2. Act | Dispatch through the host. Record the invocation, idempotency key when applicable, and its result or transport failure. | A tool response is evidence about what the tool reported, not independent proof of its effect. |
| 3. Sense | Independently read the target, reconcile an operation ID, or obtain a trustworthy external confirmation when available. Declare whether observation is immediate, eventual, external-only, or unavailable. | A successful send response is not proof of delivery. The same model context is not an independent checker. A read endpoint may prove only a declared observable state, not all real-world effects. |
| 4. Compare | Run deterministic checks first: exact target, fields, batch completeness, and declared effect. A calibrated small judge may handle explicitly semantic ambiguity; preserve disagreements and abstentions. | A judge must not override a deterministic mismatch. A low-confidence judge result is `needs_review`, not pass. |
| 5. Correct | Continue when independently confirmed; repair a bounded mismatch when policy permits; retry a read only within a bound; switch model within hard budget after a reasoning failure; ask a human when authority or interpretation is unclear; stop on unsafe or unknown effects. | Never blindly retry a write after a timeout or other unknown outcome. It may already have happened. A model switch does not establish authority or turn an unobservable action into a confirmed one. |

The host must retain the gap as a record even when the run stops. It should record the original prediction, what was actually sent, what the sensor could and could not observe, the comparison, and the next action and its reason.

### A gap is not always a failure

`confirmed`, `mismatch`, `absent`, `unknown`, and `unconfirmed` are different outcomes. An explicit rejection before any effect is different from a timeout after an effect may have happened. An `absent` result is conclusive only when the read contract distinguishes absence from access errors or transient failures. Unknown writes need reconciliation through an idempotency key or backend operation status; if that is unavailable, ask a human or stop. An observable target match proves only the declared state, not every downstream effect.

The prediction should not require hand-written outcome logic for every tool. Try a declared inverse and field mapping first, then an explicit host adapter for semantically renamed APIs, then conservative schema-derived mapping. Ambiguous mappings stay `unknown`; they must not silently become `confirmed`.

## How the outer loop changes

The live loop produces labeled evidence that offline evals can consume:

- **Cases from real runs:** each eligible step produces a prediction, an outcome, and a gap where observation supports comparison. Human labels are still needed for ambiguous semantics, unobservable effects, and independent adjudication; this does not eliminate them.
- **Judge calibration:** when deterministic checks and a judge disagree, retain that disagreement for review. Judge all high-impact semantic cases or a bounded sample of low-risk cases, plus disagreements. Compare by task, tool, risk, and judge version rather than reporting one pooled score.
- **Trust in repeated runs:** test whether the same task succeeds consistently, not just once. `pass^k` and held-out runs are useful; `pass@k` alone does not show reliable repeated success.
- **What to compile:** only workflows whose held-out runs show no unresolved gaps and whose tool contracts remain pinned should become deterministic replay candidates. Familiarity or a previous pass is not enough.

The value is not that every agent step gets a model judge. Deterministic checks should run on every eligible step. Judge calls and deeper reconciliation should be risk-weighted: prioritize consequential or irreversible actions, uncertainty, long trajectories, errors, and negative feedback. Record added time and cost so that correction does not become an unmeasured tax on every run.

## What to measure

Proposed headline: **the share of real gaps caught and corrected before they spread**, reported alongside **how often an agent claimed `done` without confirmation**. The first is a proposed metric, not an existing benchmark result. Production logs cannot identify every unnoticed gap, so use a labeled denominator for containment and report observed intervention separately.

| Metric | Definition |
|---|---|
| Injected gap containment | Labeled injected gaps corrected and independently re-verified before propagation, divided by all labeled injected gaps. Report unresolved and unobservable cases separately. |
| Correction effectiveness | Detected gaps corrected and independently re-verified before propagation, divided by all detected gaps eligible for correction. This is not recall: it does not count gaps nobody noticed. |
| Intervention rate | Eligible steps where the host corrected or blocked propagation, divided by all eligible steps. Report separately from containment; an intervention is not automatically a success. |
| False-done rate | Terminal `done` claims without a valid confirming receipt, divided by all terminal `done` claims eligible for verification. Report invalid, missing, mismatched, and non-confirmed receipts separately. |

Also report eligible, excluded, unknown, and unobservable denominators; repeat-run consistency; task and tool mix; and added latency, tokens, and cost per confirmed success. Do not report a point estimate as a product improvement without a controlled baseline.

## Product boundary and existing kits

The missing piece is a **host-owned controller and a shared step-outcome contract**, not another standalone verifier or judge.

| Component | Responsibility |
|---|---|
| Proposed `agent-kit loop` integration | Bind action identity and authority, call the tools, coordinate independent sensing, select corrections, and enforce terminal-claim policy. It is an optional host integration, not an implicit change to all agents. |
| [Agent Proof of Done](https://github.com/yeturis/agent-proof-of-done) | Signed prediction-to-observation comparison, independent readback, and completion receipts; extend only where the current correction signal lacks necessary context. |
| [Agent Escalation Gate](https://github.com/yeturis/agent-escalation-gate) | Consume externally verified outcomes and apply task/risk policy. It must not accept model-produced outcome labels as truth. |
| [Agent Eval Gate](https://github.com/yeturis/agent-eval-gate) | Deterministic assertions, judge disagreements and calibration, paired comparisons, and repeated-run consistency. |
| [Agent Golden Eval](https://github.com/yeturis/agent-golden-eval) | Rolling production records, redaction, clustering, correction cases, and graduation signals. |
| [Agent Workflow Replay](https://github.com/yeturis/agent-workflow-replay) | Compile only verified workflows with no unresolved gaps and pinned contracts. |
| [Agent Run Budget](https://github.com/yeturis/agent-run-budget) | Hard limits when correction involves a different model or extra steps. |
| [Agent Task State](https://github.com/yeturis/agent-task-state) | Store task-scoped references to verified results, pending questions, and next actions. It must not own authority, signed proof, live receipts, or calibration history. |

The proposed `step-outcome` contract should include prediction and its origin; the host-captured dispatch and action ID; sensing method and limits; deterministic and optional judge results; correction action and reason; propagation boundary; and final receipt. Keep raw prompts and sensitive tool payloads out by default. An agent's prediction is a hypothesis; only the host can bind it to the actual call.

## Build order

1. Implemented: versioned step-outcome contract, host adapters, signed prediction and receipt validation, deterministic correction policy, and explicit unknown/stop behavior.
2. Implemented: offline lost-write walkthrough, mismatch/re-verification, unobservable send, read timeout, and native Golden export. Batch and ambiguous-inverse safety are inherited from Agent Proof of Done; the controller does not implement a separate verifier.
3. Implemented: optional semantic judge routing that cannot override deterministic mismatches. Judge disagreements are not automatically calibrated; the host can send them to Agent Eval Gate.
4. Implemented: conclusive escalation labels and bounded retry/read decisions. Model switching is an explicit host decision; the controller does not own model budgets or sampling.
5. Implemented: native Golden run export with gaps and false-done signals. Automatic workflow graduation remains owned by Agent Workflow Replay and is not performed by this controller.

Acceptance checks: a passing judge cannot override a deterministic mismatch; a matching tool response without independent sensing cannot produce `done`; an unknown write cannot be blindly resent; a mismatch must be re-verified before downstream propagation; a tampered prediction or receipt fails closed; partial batches cannot pass; an unobservable send remains unconfirmed; replay is rejected after drift or an unresolved gap.

## Evidence and limitations

The proposal and its brain analogy were supplied by the user. The user also supplied figures about self-calibration, 308 failed sessions passing on final-message trust, 13.6% pairwise preference flips, about 152 versus 3,200 milliseconds for small versus frontier judges, fabrication dropping from 17.3% to 10.8% under verification-first correction, and below-25% all-eight success on tau-bench retail. The user did not search for sources in that session; these figures are **not independently verified here** and are not product evidence. They should not be repeated as proven benefits of this kit without original sources, definitions, denominators, and comparable conditions.

External sends and other unobservable effects remain unconfirmed without trustworthy external evidence. The controller cannot guarantee that a read endpoint sees every downstream effect or that a correction is safe when the tool lacks an idempotency or reconciliation contract. The proposed containment metric needs injected or independently adjudicated cases; it cannot be inferred from ordinary production logs alone.
