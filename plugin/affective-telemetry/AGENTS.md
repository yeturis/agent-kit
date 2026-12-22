# Agent Affective Telemetry instructions

This plugin is SDK-first and shadow-only. The Rust SDK owns versioned capture validation and paired replay; the optional Python SDK reads model-side features. Neither SDK dispatches tools, authorizes writes, changes a model, or provides completion proof.

## Start without a model

From the Agent Kit checkout:

```sh
cargo run --locked -p agent-affective-telemetry -- shadow --example
cargo run --locked -p agent-affective-telemetry -- capture plugin/affective-telemetry/examples/capture.json
cargo run --locked -p agent-affective-telemetry -- schema
```

For a host-owned Rust project, use `agent-affective-telemetry = { git = "https://github.com/yeturis/agent-kit", package = "agent-affective-telemetry" }`. The library exports `Capture`, `Replay`, `Config`, `shadow`, and `parse_replay`.

## Optional Python SDK

Install from the checkout with `python -m pip install -e plugin/affective-telemetry`. Add `[model]` only for PyTorch and Transformers. The import is `agent_affective_telemetry`; use `TelemetryAdapter(model_id, ...)` and call `capture(record)`. The CLI entry point is `agent-affective-telemetry-adapter`.

The adapter emits generic features by default. Affect features remain absent unless the host supplies directions for the exact model, layer, and extractor version. Do not label generic features as affect.

## Host integration

- Capture before routing or dispatch and retain a stable run ID, step ID, action ID, model ID, extractor version, and capture position.
- Keep raw activations, prompts, tool payloads, and secrets out of captures. The Python adapter does not return the prompt.
- Assemble replay records separately: `{"capture": capture, "label": independently_produced_label}`. Labels are never passed to the model adapter.
- Use `observe` as the default. If a host opts in to suggestions, apply its existing policy and independent checks; never let a suggestion authorize a write, retry, model switch, or terminal `done`.
- Report unavailable, invalid, unknown, and unobservable data separately. Do not present synthetic replay as a real-model result.

The public SDKs are available from GitHub source; no PyPI or crates.io publication is implied. The real-model pilot is not required to use the offline SDK.
