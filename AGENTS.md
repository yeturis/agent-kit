# Agent Kit

Agent Kit verifies agent work and helps a host improve it against a standard it owns. It is a model-agnostic Rust CLI and a catalog of independent plugins, not a framework for building agents or a hosted runtime.

Use `agent-kit list` to enumerate plugins, `agent-kit catalog` for the machine-readable registry, `agent-kit plan <goal>` to choose an ordered workflow, `agent-kit guide <plugin>` for one plugin's objective and contract, and `agent-kit show <plugin>` for its repository. Install only the plugins the task needs. A recommendation is not authorization to write, deploy, publish, or grant access.

The kit has three separate opt-in loops. `agent-kit loop` is the inner, per-action predict-act-sense-compare-correct controller. `agent-kit env`, `classify`, `report`, and `change` form the outer workflow learning loop. `agent-kit live` is the local JSON/NDJSON bridge for rollout sampling, drift, and case proposals. It is not an OTLP HTTP collector; `agent-golden-eval serve` is a separate plugin command.

For the inner loop and its evaluation metrics, run `agent-kit loop --example` and read [Live step correction](docs/live-step-correction.md). Live mode requires host adapters and signed proof; the offline mode is explicitly synthetic.

For a workflow's owned environment, graded results, change ledger and failure classification, run `agent-kit env validate <path>`, `agent-kit change status --ledger <path>`, `agent-kit classify <trace.json>` and `agent-kit report --env <path>`. Read [the learning loop contract](docs/learning-loop.md). The ledger records decisions; it does not execute writes or deploy an agent.

For opt-in live rollout evaluation, use `agent-kit live --example` or `agent-kit live ingest --state <path> --input <path|->`. Read [the live evaluation contract](docs/live-evaluation.md). The controller adapts sampling only; it never rewrites rubrics or release gates.

For interruptions and task switching, start with `agent-kit guide agent-task-state`. Its buffer is provisional and task-local; `agent-experience` is for independently confirmed cross-session knowledge. Follow each plugin guide's prerequisites and failure behavior, and prefer deterministic evidence and explicit handoffs over model self-report.

For optional affective-telemetry research, run `cargo run -p agent-affective-telemetry -- shadow --example` and read `plugin/affective-telemetry/README.md` and `plugin/affective-telemetry/AGENTS.md`. It is SDK-first: Rust owns capture validation and replay, and Python is optional for model-side capture. It is a bundled experimental plugin, not a published standalone repository or proof; suggestions never authorize an action.
