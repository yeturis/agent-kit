# Agent Kit

Use `agent-kit list` to enumerate every plugin, `agent-kit catalog` for the complete machine-readable registry, `agent-kit plan <goal>` to choose an ordered workflow, `agent-kit guide <plugin>` to read one plugin's objective and contract, and `agent-kit show <plugin>` for its repository. Install only the plugins the task needs. Do not treat a plugin recommendation as authorization to write, deploy, or publish.

The kit is a collection of independent Rust plugins, not a runtime that silently enables them all. Follow each guide's prerequisites and failure behavior. Prefer deterministic evidence and explicit handoffs over model self-report.

For interruptions and task switching, start with `agent-kit guide agent-task-state`. Its buffer is provisional and task-local; `agent-experience` is for independently confirmed cross-session knowledge.

For the live predict-act-sense-compare-correct controller and its evaluation metrics, run `agent-kit loop --example` and read [Live step correction](docs/live-step-correction.md). Live mode requires host adapters and signed proof; offline mode is explicitly synthetic.

For a workflow's owned environment, graded results, change ledger and failure classification, run `agent-kit env validate <path>`, `agent-kit change status --ledger <path>`, `agent-kit classify <trace.json>` and `agent-kit report --env <path>`. Read [the learning loop contract](docs/learning-loop.md). The ledger records decisions; it does not execute writes or deploy an agent.

For opt-in live rollout evaluation, use `agent-kit live --example` or `agent-kit live ingest --state <path> --input <path|->`. Read [the live evaluation contract](docs/live-evaluation.md). The controller adapts sampling only; it never rewrites rubrics or release gates.
