# Agent Kit

Verify what an agent changed, grade it against a standard you own, and improve the next version with evidence. Agent Kit is a model-agnostic Rust CLI, a local JSON contract library, and a catalog of independent plugins.

It is not a framework for building an agent. Bring an agent, model, or orchestration stack; Agent Kit supplies evaluation, verification, change tracking, and discoverable safety tools around it. It does not silently enable plugins, own a model, run model training, or provide a hosted runtime.

```text
agent work -> verification and evaluation -> defect classification -> proposed change -> evidence-backed decision
```

## 60-second offline quickstart

With Rust 1.85 or newer installed, clone the repository and run the checked-in synthetic learning example. These commands do not require a model, credentials, a hosted judge, or a running collector.

```sh
git clone https://github.com/yeturis/agent-kit
cd agent-kit

cargo run --locked -- env validate examples/learning-environment.json
cargo run --locked -- report \
  --env examples/learning-environment.json \
  --results examples/learning-baseline.json \
  --results examples/learning-candidate.json
cargo run --locked -- classify examples/learning-trace.json
```

The first command should report `"valid": true`. The warning about having three cases is expected because this is a small synthetic example:

```json
{
  "valid": true,
  "id": "retry-triage",
  "errors": [],
  "warnings": ["3 cases; start with at least 20 real cases"]
}
```

The report should show the checked-in candidate improving the synthetic hard case:

```json
{"candidate":"baseline","confirmed_successes":6,"mean_success":0.6667}
{"candidate":"retry-fix","confirmed_successes":9,"mean_success":1.0}
```

The classifier should identify the first meaningful defect at the workflow layer:

```json
{
  "layer": "workflow",
  "reason": "first defect at update-record (tool selection, parameters, permissions, or orchestration): permission_denied",
  "trace_id": "synthetic-write-timeout"
}
```

These numbers describe the checked-in fixtures. They are not product benchmarks or production evidence. See [the learning loop contract](docs/learning-loop.md) for the full proposal, evaluation, promotion, and rollback sequence.

## Start with these plugins

1. [Agent Proof of Done](https://github.com/yeturis/agent-proof-of-done): independently verify an exact effect and emit a signed completion receipt.
2. [Agent Eval Gate](https://github.com/yeturis/agent-eval-gate): run deterministic trajectory and data assertions, then route semantic cases to a calibrated judge.
3. [Agent Golden Eval](https://github.com/yeturis/agent-golden-eval): turn eligible live traces into rolling golden cases and correction bundles.

Inspect a recommendation before installing it:

```sh
cargo run --locked -- recommend "verify exact effect"
cargo run --locked -- guide agent-proof-of-done
cargo run --locked -- install agent-proof-of-done --dry-run
```

`install` clones only the explicitly selected plugin. A recommendation is not authorization to write, deploy, publish, or grant access.

## Inner loop, outer loop, and live bridge

| Loop | Scope | Command | What it does |
|---|---|---|---|
| Inner loop | One action inside a running host | `agent-kit loop` | Records a prediction, calls host action and sense adapters, compares expected and observed effects, and returns a bounded next-step decision. |
| Outer loop | A workflow across evaluated versions | `agent-kit env`, `classify`, `report`, `change` | Owns the job, rubric, cases, repeated results, defect classification, and promotion/rollback ledger. |
| Live bridge | A feature release receiving event outcomes | `agent-kit live` | Ingests local JSON or NDJSON, samples judge candidates, detects cohort drift, and proposes hard cases for owner review. |

The three loops are separate and opt-in:

- `agent-kit loop` is the per-action predict-act-sense-compare-correct controller. It does not dispatch a blind retry or own the model.
- The outer loop evaluates changes between versions. A promotion record is evidence, not a deployment, and the ledger never executes a rollback.
- `agent-kit live` is a process-local JSON/NDJSON controller. It does not start an OTLP HTTP collector, run a hosted judge, rewrite rubrics, or change release gates automatically. `agent-golden-eval serve` is a separate collector supplied by that plugin.
- A proposed live hard case changes the environment only after the configured owner approves it. That approval is not an authentication system.
- None of these paths retrains or fine-tunes a model.

Try the two offline controllers with checked-in synthetic data:

```sh
cargo run --locked -- loop --example
cargo run --locked -- loop --golden-example
cargo run --locked -- live --example
```

Read [live step correction](docs/live-step-correction.md) for the inner loop and [adaptive live evaluation](docs/live-evaluation.md) for the live bridge.

## Experimental: affective telemetry

The bundled `agent-affective-telemetry` plugin is SDK-first: use the Rust library from a host project, or use the optional Python SDK to capture model-side features. It tests whether model-internal shifts detect failures earlier than ordinary host signals or a generic hidden-state control. It is opt-in and shadow-only: it never dispatches tools, authorizes a write, or supplies proof. Synthetic replay runs without Python, a model, or a hosted service.

```sh
cargo run --locked -p agent-affective-telemetry -- shadow --example
cargo run --locked -p agent-affective-telemetry -- schema
cargo run --locked -- guide agent-affective-telemetry
```

See [the SDK and experiment contract](plugin/affective-telemetry/README.md) for Git dependency installation, Rust and Python APIs, replay, model adapters, and limitations. The catalog also exposes `agent-kit guide agent-affective-telemetry`; it is an in-progress bundled plugin, not a separate published repository.

## Persistent live state without touching fixtures

`live` writes JSON state. Keep that state and any approved environment copy under an ignored scratch path:

```sh
mkdir -p target/agent-kit-live
cp examples/learning-environment.json target/agent-kit-live/environment.json

cargo run --locked -- live init \
  --config examples/live-eval.json \
  --state target/agent-kit-live/state.json
cargo run --locked -- live ingest \
  --state target/agent-kit-live/state.json \
  --input examples/live-events.ndjson
cargo run --locked -- live approve live-pro-timeout \
  --state target/agent-kit-live/state.json \
  --env target/agent-kit-live/environment.json \
  --owner workflow-owner@example.invalid
```

An optional `--judge <binary>` runs a host-provided local judge with a timeout. Without it, selected events are returned to the host for scoring. The host remains responsible for redaction, identity, file concurrency, and scheduling.

## Discover the catalog

```sh
cargo run --locked -- list
cargo run --locked -- catalog
cargo run --locked -- guides
cargo run --locked -- plans
cargo run --locked -- contracts
cargo run --locked -- validate
cargo run --locked -- show agent-proof-of-done
cargo run --locked -- guide agent-golden-eval
cargo run --locked -- plan ship-safely
```

Output is JSON for agents and automation. `list`, `show`, `guide`, and `recommend` use the catalog bundled in the binary and do not fetch plugin repositories. [catalog.json](catalog.json) is the machine-readable registry, and [gameplans.json](gameplans.json) defines plugin objectives, contracts, failure behavior, and ordered plans. [AGENTS.md](AGENTS.md) provides the same entry point for agent hosts.

## Plugins

| Plugin | Use it when |
|---|---|
| [Agent Audit](https://github.com/yeturis/agent-audit) | An MCP write needs fresh evidence and an audit decision |
| [Agent Policy Lookup](https://github.com/yeturis/agent-policy-lookup) | Business rules conflict across authority, scope, or time |
| [Agent Workflow Replay](https://github.com/yeturis/agent-workflow-replay) | A recurring workflow should replay without a planner and stop on contract drift |
| [Agent Eval Gate](https://github.com/yeturis/agent-eval-gate) | Every change needs deterministic trajectory and data assertions |
| [Agent Experience](https://github.com/yeturis/agent-experience) | Sessions should retain confirmed notes and prune tools reversibly |
| [Agent Task-Bound Writes](https://github.com/yeturis/agent-task-bound-writes) | A proposed MCP write must match an exact task binding |
| [Agent Run Budget](https://github.com/yeturis/agent-run-budget) | Model switching needs hard per-task cost and latency limits |
| [Agent Escalation Gate](https://github.com/yeturis/agent-escalation-gate) | A risky action needs a task-specific confidence check |
| [Agent Proof of Done](https://github.com/yeturis/agent-proof-of-done) | Completion needs independent readback, exact targets, and signed receipts |
| [Agent Golden Eval](https://github.com/yeturis/agent-golden-eval) | Eligible traces should become rolling golden cases and correction bundles |
| [Agent Delegation](https://github.com/yeturis/agent-delegation) | A consequential action needs exact task-scoped authority, expiry, revocation, and signed evidence |
| [Agent Tool Drift](https://github.com/yeturis/agent-tool-drift) | An MCP tool may have changed behavior while its schema and version stayed unchanged |
| [Agent Task State](https://github.com/yeturis/agent-task-state) | An agent must switch tasks or recover from interruption without stale, unbounded context |

## Shared contracts

The catalog names the contracts each plugin uses: `tool-effect`, `verification-receipt`, `outcome-label`, `trace`, `policy-decision`, `session`, `run-step`, `task-state`, and `step-outcome`. The outer and live loops also publish `environment`, `learning-results`, `change-ledger`, `live-config`, and `live-state`.

These are documented interfaces, not a claim that the kits already share a compiled Rust crate. No model or hosted service is required to discover plugins.

## GitHub discovery

Recommended repository description, accurate to the public CLI without advertising unmerged adaptive or live features:

> Model-agnostic Rust CLI to verify agent work, evaluate outcomes, and discover independent agent plugins.

Recommended topics: `agent-kit`, `agent-tools`, `ai-agents`, `mcp`, `mcp-tools`, `plugin-registry`, `rust`, `agent-evaluation`, `llm-evals`, `opentelemetry`, `agent-observability`, `model-agnostic`, and `agent-safety`. No production benchmark, adoption claim, or hosted judge is implied.

## Connect an agent to Agent Golden Eval

Agent Golden Eval is a separate plugin with its own install and process lifecycle:

```sh
cargo run --locked -- guide agent-golden-eval
cargo run --locked -- install agent-golden-eval --into plugins/agent-golden-eval
cd plugins/agent-golden-eval
cargo build --release
./target/release/agent-golden-eval init --agent-id my-agent
./target/release/agent-golden-eval serve
```

Use the plugin's `health` command and configure the agent's standard OpenTelemetry exporter to point to that collector. Agent Kit itself does not run this collector. This integration does not auto-install a native Copilot plugin or configure a hosted service; the agent host must run the CLI and configure its exporter.

## Cross-plugin flow

`flow` verifies a host-signed Agent Proof of Done report, forwards conclusive outcome labels to Agent Escalation Gate, and admits a replay suite only when proof is confirmed. Configure executable paths explicitly:

```json
{"proof_binary":"agent-proof-of-done","report":"proof.json","escalation":{"binary":"agent-escalation-gate","state":"escalation.json"},"replay":{"binary":"agent-workflow-replay","suite":"suite.json"}}
```

`AGENT_PROOF_KEY` must be available to the host and proof binary. The flow never retries a write or feeds unconfirmed outcomes to replay.

## Credits

The five-move framing and "models are rented; learning is owned" follow [Ranveer Chandra, *How to Build the Enterprise Learning Loop*](https://techcommunity.microsoft.com/blog/microsoft_365blog/how-to-build-the-enterprise-learning-loop/4582543), Microsoft 365 Blog, December 16, 2026. Agent Kit's implementation and plugin combination are by [Sairam Yeturi](https://github.com/yeturis). The kit is independent of that article's Microsoft 365 implementation.

Grader calibration builds on [Zheng et al., *Judging LLM-as-a-Judge with MT-Bench and Chatbot Arena*](https://arxiv.org/abs/2306.05685), NeurIPS 2023. Incremental live counters are inspired by [Mihai Budiu, Frank McSherry, Leonid Ryzhyk and Val Tannen, *DBSP: Automatic Incremental View Maintenance for Rich Query Languages*](https://arxiv.org/abs/2203.16684), 2022; this is a small application of the idea, not a DBSP engine. Existing plugin attribution remains with each linked repository. The project uses [OpenTelemetry](https://opentelemetry.io/) trace conventions and does not require a particular model or host.

[MIT license](LICENSE).
