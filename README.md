# Agent Kit: the agent learning loop

Build an agent with any framework. Use Agent Kit to verify its work and improve it against a standard you own. It is a Rust CLI and a catalog of independent plugins, not an agent framework or hosted runtime. The kit's learning loop is local and JSON-first; it does not silently enable every plugin or own your model.

An agent can say "done" without a side effect being verified. A model upgrade can also erase a workaround that only lived in one session. Agent Kit keeps the job definition, rubric, hard cases and change history separate from the model. The optional live loop applies explicit host policy and delegates signed proof to Agent Proof of Done.

```text
agent-kit list -> discover plugins
agent-kit catalog -> machine-readable plugins, contracts, guides, and plans
agent-kit recommend "proof done" -> choose a plugin
agent-kit install agent-proof-of-done --into plugins/agent-proof-of-done
```

## Rust CLI

```sh
cargo run --locked -- list
cargo run --locked -- catalog
cargo run --locked -- show agent-proof-of-done
cargo run --locked -- recommend "confidence escalation"
cargo run --locked -- install agent-proof-of-done --dry-run
cargo run --locked -- install agent-proof-of-done --into plugins/agent-proof-of-done
cargo run --locked -- contracts
cargo run --locked -- roadmap
cargo run --locked -- guide agent-proof-of-done
cargo run --locked -- plan ship-safely
cargo run --locked -- flow flow.json
cargo run --locked -- loop --example
cargo run --locked -- loop --golden-example
cargo run --locked -- env validate examples/learning-environment.json
cargo run --locked -- classify examples/learning-trace.json
cargo run --locked -- live --example
cargo test --locked
```

Output is JSON for agents and automation. `install` clones explicitly selected plugins; it does not fetch anything during `list`, `show`, or `recommend`. The destination must not already exist.

## The agent learning loop

| Move | What you own | Agent Kit commands and plugins |
|---|---|---|
| 1. Encode | A workflow's owner, outcome, rubric, cases, references and tool modes | `env init`, `env validate`, `env snapshot`; `agent-policy-lookup`, `agent-delegation`, `agent-task-bound-writes` |
| 2. Evaluate | Stable case IDs, held-back expert labels and an explicit unknown verdict | `env import` maps native Golden Eval assertions; `agent-golden-eval`, `agent-eval-gate`, `agent-proof-of-done` |
| 3. Improve | The first meaningful defect, cheapest fix, hypothesis and rollback target | `classify`; `change propose`; `agent-run-budget`, `agent-experience` |
| 4. Deploy | The evaluated snapshot and a promotion/rollback record; no write is dispatched by the ledger | `change evaluate`, `change promote`, `change rollback`; `agent-audit`, `agent-escalation-gate`, `agent-workflow-replay`, `agent-tool-drift` |
| 5. Compound | Production cases, corrections and reports that show whether quality, cost and grader trust improved | `report`, `change status`; `agent-golden-eval` rolling cases and `agent-experience` confirmed learning |

Run the checked-in, offline example:

```sh
cargo run --locked -- env validate examples/learning-environment.json
cargo run --locked -- report --env examples/learning-environment.json --results examples/learning-baseline.json --results examples/learning-candidate.json
cargo run --locked -- classify examples/learning-trace.json
```

See [the learning loop contract and walkthrough](docs/learning-loop.md) for the proposal/evaluation/promotion sequence, Golden Eval import, result fields, and what the example does and does not prove.

## Adaptive live evaluation

`agent-kit live` is an opt-in, stateful controller for one feature release. It
ingests JSON or NDJSON events, keeps global and cohort failure rates, samples
representative and targeted traces under a judge budget, and boosts targeted
sampling when a cohort degrades across configured windows. A usage-based
coverage floor gives quiet cohorts a minimum judge sample without increasing
coverage spend for busy stable cohorts. Failed events can
propose sanitized hard cases; only the configured environment owner can approve
them. The controller never changes rubrics or release gates, and it does not
dispatch tool writes.

```sh
agent-kit live --example
agent-kit live init --config live.json --state live-state.json
agent-kit live ingest --state live-state.json --input events.ndjson
agent-kit live status --state live-state.json
agent-kit live approve <case-id> --state live-state.json --env environment.json --owner owner@example.invalid
```

An optional `--judge <binary>` runs a host-provided local judge with a timeout.
Without it, selected traces are returned to the host for scoring. The state
counts and expires windows incrementally; it does not replay the whole trace
history. See [the live evaluation contract](docs/live-evaluation.md) for
configuration, event format, exact budget behavior and operational limits.

## Discover every plugin

All public plugins are listed below and in the machine-readable [catalog.json](catalog.json). Each plugin's objective, inputs, outputs, failure behavior, and next steps are in [gameplans.json](gameplans.json). An agent can run `agent-kit catalog` once to retrieve the complete registry, or `agent-kit list` followed by `agent-kit guide <plugin>`. The root [AGENTS.md](AGENTS.md) gives agents the same entry point.

## Connect an agent to Golden Eval

From a shell with Rust and Git installed:

```powershell
git clone https://github.com/yeturis/agent-kit
cd agent-kit
cargo run --locked -- guide agent-golden-eval
cargo run --locked -- install agent-golden-eval --into plugins/agent-golden-eval
cd plugins/agent-golden-eval
cargo build --release
.\target\release\agent-golden-eval.exe init --agent-id my-agent
.\target\release\agent-golden-eval.exe serve
```

From the plugin directory in another terminal, check the collector with `.\target\release\agent-golden-eval.exe health`. Configure the agent's standard OpenTelemetry exporter:

```powershell
$env:OTEL_SERVICE_NAME = "my-agent"
$env:OTEL_EXPORTER_OTLP_PROTOCOL = "http/json"
$env:OTEL_EXPORTER_OTLP_ENDPOINT = "http://localhost:4318"
```

This connects an agent that already emits OpenTelemetry traces. It does not auto-install a native Copilot plugin or configure a hosted service. The agent host must have shell access to run the CLI, and its exporter must be configured to send traces. Hosted judges and embedding providers are optional; local deterministic evaluation needs neither.

## Agent game plans

Use `guide <plugin>` to get its objective, when to use it, inputs, outputs, failure behavior, prerequisites, and next plugins. Use `plan <goal>` for an ordered workflow such as `learning-loop`, `ship-safely`, `improve-evals`, `control-cost`, or `manage-task-state`. `AGENTS.md` provides the same entry point for hosts that read repository instructions. The kit does not silently enable every plugin.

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
| [Agent Golden Eval](https://github.com/yeturis/agent-golden-eval) | Live traces should become 30-day golden sets with deterministic assertions and correction bundles |
| [Agent Delegation](https://github.com/yeturis/agent-delegation) | A consequential action needs exact task-scoped authority, expiry, revocation, and signed evidence |
| [Agent Tool Drift](https://github.com/yeturis/agent-tool-drift) | An MCP tool may have changed behavior while its schema and version stayed unchanged |
| [Agent Task State](https://github.com/yeturis/agent-task-state) | An agent must switch tasks or recover from interruption without stale, unbounded context |

## Shared contracts

The catalog names the contracts each plugin uses: `tool-effect`, `verification-receipt`, `outcome-label`, `trace`, `policy-decision`, `session`, `run-step`, `task-state`, and `step-outcome`. The learning loop also publishes `environment`, `learning-results`, `change-ledger`, `live-config`, and `live-state`. These are documented interfaces, not a claim that the kits already share a compiled Rust crate. Agent Proof of Done now includes an outcome comparator: capture a prediction before action, compare it to an independent read after action, and emit a correction signal. Confirmed outcomes can feed the escalation gate; verified runs can feed workflow replay.

Agent Task State holds provisional, task-local working memory. Agent Experience retains independently confirmed cross-session knowledge. Task State does not automatically promote entries into Experience or infer that a model's claim is authoritative.

The registry is bundled in the binary and validated in CI. `roadmap` lists ideas being built and their owning plugin before a separate repository exists. New standalone plugins are added to the main catalog when a public repository and stable interface exist. No model or hosted service is required to discover plugins.

Agent Golden Eval is published and installable from the catalog.

## Cross-plugin flow

`flow` verifies a host-signed Agent Proof of Done report, forwards conclusive outcome labels to Agent Escalation Gate, and admits a replay suite only when proof is confirmed. Configure executable paths explicitly:

```json
{"proof_binary":"agent-proof-of-done","report":"proof.json","escalation":{"binary":"agent-escalation-gate","state":"escalation.json"},"replay":{"binary":"agent-workflow-replay","suite":"suite.json"}}
```

`AGENT_PROOF_KEY` must be available to the host and proof binary. The flow never retries a write or feeds unconfirmed outcomes to replay.

## Live step correction

`agent-kit loop` is the optional host-owned controller. It captures a signed prediction, calls a host action adapter, obtains independent sensing, invokes Agent Proof of Done, and returns a next-step decision. It never dispatches a blind write retry or claims `done` without a signed final receipt. The generic SDK is `agent_kit::step`.

```sh
cargo run --locked -- loop --example
cargo run --locked -- loop --golden-example
cargo run --locked -- loop loop-config.json steps.json
cargo run --locked -- loop --golden loop-config.json steps.json > golden-runs.json
```

`--example` runs offline with no model or credentials. Its [recorded output](examples/live-loop-output.json) and [native Golden export](examples/live-loop-golden.json) are checked in. `--golden` emits native Agent Golden Eval run JSON; the host can pass it to `agent-golden-eval ingest --input golden-runs.json`. Live use requires `AGENT_PROOF_KEY`, an `agent-proof-of-done` executable, a tool catalog, and host action/sense adapters. The controller does not own a model or silently switch one: `switch_model` is a host decision requiring a host-confirmed reasoning failure and a Run Budget allowance. See [the live loop contract and walkthrough](docs/live-step-correction.md) and [step-outcome JSON Schema](docs/step-outcome.schema.json).

## Design notes

[Live step correction: from a report card to a nervous system](docs/live-step-correction.md) describes the predict-act-sense-compare-correct loop, its safety boundaries, and how live outcomes feed offline evals.

## Credits

The five-move framing (encode, evaluate, improve, deploy, compound) and "models are rented; learning is owned" follow [Ranveer Chandra, *How to Build the Enterprise Learning Loop*](https://techcommunity.microsoft.com/blog/microsoft_365blog/how-to-build-the-enterprise-learning-loop/4582543), Microsoft 365 Blog, December 16, 2026. The implementation and plugin combination are by [Sairam Yeturi](https://github.com/yeturis), including exact task-bound writes, behavioral MCP tool drift, signed proof of done, and reversible tool pruning. The kit is independent of that article's Microsoft 365 implementation. Grader calibration also builds on [Zheng et al., *Judging LLM-as-a-Judge with MT-Bench and Chatbot Arena*](https://arxiv.org/abs/2306.05685), NeurIPS 2023. Incremental live counters are inspired by [Mihai Budiu, Frank McSherry, Leonid Ryzhyk and Val Tannen, *DBSP: Automatic Incremental View Maintenance for Rich Query Languages*](https://arxiv.org/abs/2203.16684), 2022; this is a small application of the idea, not a DBSP engine. Traces use [OpenTelemetry](https://opentelemetry.io/); the kit does not require a particular model or host.

[MIT license](LICENSE).
