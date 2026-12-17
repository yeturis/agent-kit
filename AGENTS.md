# Agent Kit

Use `agent-kit list` to enumerate every plugin, `agent-kit catalog` for the complete machine-readable registry, `agent-kit plan <goal>` to choose an ordered workflow, `agent-kit guide <plugin>` to read one plugin's objective and contract, and `agent-kit show <plugin>` for its repository. Install only the plugins the task needs. Do not treat a plugin recommendation as authorization to write, deploy, or publish.

The kit is a collection of independent Rust plugins, not a runtime that silently enables them all. Follow each guide's prerequisites and failure behavior. Prefer deterministic evidence and explicit handoffs over model self-report.

For interruptions and task switching, start with `agent-kit guide agent-task-state`. Its buffer is provisional and task-local; `agent-experience` is for independently confirmed cross-session knowledge.

For the live predict-act-sense-compare-correct controller and its evaluation metrics, run `agent-kit loop --example` and read [Live step correction](docs/live-step-correction.md). Live mode requires host adapters and signed proof; offline mode is explicitly synthetic.
