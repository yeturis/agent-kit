# Agent Affective Telemetry

An SDK-first, model-agnostic package for **shadow-mode** agent decision telemetry. The Rust SDK is the core: it validates captures and compares affect-derived shifts with ordinary host signals and a generic hidden-state control. The optional Python SDK reads model-side features. Neither SDK infers feelings, dispatches tools, changes a model, authorizes writes, or provides completion proof. The checked-in replay is synthetic; it demonstrates the mechanics, not an improvement in real agents.

## Run without a model

From the Agent Kit checkout:

```sh
cargo run --locked -p agent-affective-telemetry -- shadow --example
cargo run --locked -p agent-affective-telemetry -- schema
cargo run --locked -p agent-affective-telemetry -- capture plugin/affective-telemetry/examples/capture.json
cargo run --locked -p agent-affective-telemetry -- shadow plugin/affective-telemetry/examples/replay.json
```

The plugin is also a standalone Rust package: copy `plugin/affective-telemetry` elsewhere and run `cargo run -- shadow --example`. The root Agent Kit package is not a dependency. The root catalog exposes `agent-kit guide agent-affective-telemetry`; this is an in-progress bundled plugin, not a separate published repository or crates.io release.

## Rust SDK

Add the public Git dependency to a Rust host:

```toml
[dependencies]
agent-affective-telemetry = { git = "https://github.com/yeturis/agent-kit", package = "agent-affective-telemetry" }
```

Or run `cargo add agent-affective-telemetry --git https://github.com/yeturis/agent-kit`. The workspace member is a Rust library; `src/lib.rs` exposes the SDK and `src/main.rs` is only the optional CLI.

```rust
use agent_affective_telemetry::{Config, EXAMPLE, parse_replay, shadow};

fn main() -> Result<(), String> {
    let replay = parse_replay(EXAMPLE)?;
    let result = shadow(&replay, &Config::default())?;
    assert_eq!(result.gate, "not_evaluated_shadow_only");
    Ok(())
}
```

The SDK exports `Capture`, `Replay`, `ReplayStep`, `Label`, `Config`, `shadow`, and `parse_replay`. It requires Rust 1.85 or newer. The source package is public and installable from Git; this is not a claim that it is published on crates.io.

## Contract

`capture <path|->` accepts one JSON object and returns it after validation. `shadow <path|-> [--config <path>]` accepts an envelope (`schema`, optional `synthetic`, `steps`), an array of replay steps, or NDJSON where each line is one replay step. The standalone `schema.json` describes the replay envelope and capture/label types; the runtime enforces additional cross-field invariants. The `agent_affective_telemetry` Rust crate exports `Capture`, `Replay`, `Config`, `shadow`, and `parse_replay`.

A capture records `schema`, `run_id`, `step_id`, `action_id`, `model_id`, `extractor_version`, `capture_position`, and `state`. `state` is `available`, `unavailable`, or `invalid`. Unavailable/invalid captures must include a reason and no feature values; an available capture must provide `affect` or `generic`. Feature names are unique, and values are finite and between -1 and 1. `host_confidence` is optional and separate from a failure probability; `tool_error` is an optional host-reported boolean. Prompts, raw activations, targets, and tool payloads are not part of the contract and must not be added to it.

An offline label is separate: `verdict` (`success`, `failure`, `unknown`, `unobservable`), `eligible`, `first_confirmed_failure`, `severe`, and optional `failure_id`. Every eligible failure needs a `failure_id` and exactly one `first_confirmed_failure` marker per run and ID. For early-detection evaluation, label related preceding steps with that same `failure_id`; do not assume a suggestion near an unrelated failure is useful. Labels are never passed to the capture command or model adapter.

The decision is `observe`, `suggest_check`, or `suggest_review`, accompanied by a reason and optional score. The score is a bounded feature shift, **not** failure probability. Shift is root-mean-square change across matching feature names divided by two (the maximum range); it requires consecutive captures in the same run with identical model, extractor, and capture position. An unavailable capture or changed extractor resets that baseline. The plugin does not bridge missing captures.

The five arms are:

| Arm | Signal |
|---|---|
| `baseline` | No suggestions; no action. |
| `ordinary` | Host-reported tool error or confidence at or below `confidence_threshold`. |
| `generic` | Ordinary signals plus generic hidden-state shift. |
| `affect` | Ordinary signals plus affect-derived shift. |
| `shuffled` | Ordinary signals plus affect vectors shuffled within the same run, model, extractor, position, and compatible feature names. |

Default thresholds are 0.35 for either feature shift, 0.65 for review, 0.3 for host confidence, and three preceding steps for early detection. Thresholds are configurable; tune only on validation data, never on held-out results. When ordinary and feature evidence coexist, a stronger feature suggestion takes precedence, but an ordinary check remains if the feature is below threshold or unavailable. `false_suggestions` counts suggestions on eligible `success` steps that are not labeled as leading to a known failure within the horizon. Unknown and unobservable steps remain separate; they are never counted as success.

Reports include early, detected, and missed independently confirmed failures, eligible/known/unknown/unobservable denominators, severe failures observed in replay, and per-arm suggestions, false suggestions, false suggestions per 100 eligible steps, early recall, and availability. Rates are null when the denominator is zero. The gate is always `not_evaluated_shadow_only`: replay cannot establish cost, latency, intervention outcomes, or safety regressions. Do not report a point estimate as a production improvement; use repeated, disjoint task/failure-type splits and capture intervention cost separately before considering a live policy.

## Optional Python SDK and model adapter

The Rust CLI and SDK do not depend on Python. The Python package can be installed without model dependencies for pure helpers and replay assembly:

```sh
python -m pip install -e plugin/affective-telemetry
```

To install the public package from Git, use:

```sh
python -m pip install "agent-affective-telemetry @ git+https://github.com/yeturis/agent-kit.git#subdirectory=plugin/affective-telemetry"
```

For actual model capture, install the optional model dependencies in an isolated environment:

```sh
python -m venv .venv
python -m pip install -e "plugin/affective-telemetry[model]"
python plugin/affective-telemetry/adapter.py capture --model Qwen/Qwen3-8B --local-files-only
```

Use the environment's Python executable for the install and commands on Windows (`.venv\Scripts\python.exe`). The CLI entry point after installation is `agent-affective-telemetry-adapter`; `python -m agent_affective_telemetry` also runs it. The adapter reads one JSON request per stdin line, for example:

```json
{"run_id":"pilot","step_id":"s1","action_id":"a1","prompt":"Review the tool failure and decide what to do.","capture_position":"before_decision","host_confidence":0.4}
```

The same request is checked in at `examples/capture-request.json`. The adapter emits a capture, never the prompt. By default it uses a deterministic 27-dimensional generic projection of the hidden state (seed 42); it does **not** invent affect features. Without `--directions`, `affect` stays absent and the affect arm reports unavailable. The generic control can instead receive host-trained PCA directions via `--generic-directions`. The default extraction layer is `floor(num_hidden_layers * 2 / 3)` (24 for Qwen3-8B, 26 for Qwen3-14B); `--layer` overrides it. The implementation is not an exact reproduction of Emotion2Skill.

The Python SDK can use a host-owned model and tokenizer, or load a model when neither is supplied:

```python
from agent_affective_telemetry import TelemetryAdapter, replay, replay_step

adapter = TelemetryAdapter("Qwen/Qwen3-8B", local_files_only=True)
capture = adapter.capture({
    "run_id": "pilot",
    "step_id": "s1",
    "action_id": "a1",
    "prompt": "Review the tool failure and decide what to do.",
})
record = replay_step(capture)
envelope = replay([record], synthetic=False)
```

For a host-owned model, pass `model=`, `tokenizer=`, and `device=` to `TelemetryAdapter`. Pass `directions=` for affect features; the file or dictionary must identify the exact model, layer, and extractor version. The Python package is public source, not a claim of PyPI publication.

Fit a simple contrastive extractor using separate category prompts and neutral prompts:

```sh
python plugin/affective-telemetry/adapter.py fit --model Qwen/Qwen3-8B --fit plugin/affective-telemetry/examples/fit.json --output directions.json
python plugin/affective-telemetry/adapter.py capture --model Qwen/Qwen3-8B --directions directions.json --extractor-version contrastive-v1
```

The two-category fit fixture only demonstrates the format; it is not calibrated training data. Fit with multiple diverse prompts per category and neutral examples separate from evaluation tasks. The helper subtracts the neutral mean from each category mean, then projects a normalized hidden state onto normalized directions (cosine). It does not perform the paper's neutral-PCA denoising or learned encoder; use independently validated directions if you need those methods. The direction file must identify the exact model, layer, and extractor version. It is not transferable across model revisions without revalidation. `--local-files-only` avoids model downloads; omit it only when the host explicitly wants Hugging Face downloads.

## Research protocol and release gate

The plugin implements the shadow mechanism; it does not claim a real-model result. The proposed experiment compares baseline, ordinary, generic/PCA, affect, and shuffled arms on 100 paired tasks (including 30 independently labeled severe-risk failures) across three seeds, then checks whether that sample gives adequate confidence. Keep task/failure-type disjoint train, validation, and held-out splits; pin model and extractor revisions, prompts, tool policies, skill libraries, and budgets; disable skill evolution initially.

Proposed gate, not implemented as an automatic release decision: affect must improve early detection by at least 10 percentage points over generic features, with no more than 10 false suggestions per 100 eligible steps and no increase in severe failures or safety bypasses. Tune only on validation; report held-out uncertainty and intervention cost/latency. A shadow replay can establish the first two metrics, not the safety or cost outcome of an intervention. If affect cannot beat generic features, retain the negative result and keep it experimental.

Prior art: [Emotion2Skill v1](https://arxiv.org/html/2608.09248v1) and [v3](https://arxiv.org/html/2608.09248v3), [Anthropic emotion concepts](https://transformer-circuits.pub/2026/emotions/), [E-STEER](https://arxiv.org/html/2604.00005v1), [ICML emotion circuits](https://proceedings.mlr.press/v306/wang26ky.html), and [Glover's somatic-marker analogue](https://arxiv.org/html/2605.08611v1). These are references, not a claim that the plugin reproduces their results or that model signals are reliable evidence.
