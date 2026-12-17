# Agent Kit

An agent needs to know which plugin to use when it says "done", when it might escalate a risky action, and when it should stop replaying a changed workflow. Agent Kit is the catalog for those decisions. It does not replace the plugins or make policy decisions itself.

```text
agent-kit list -> discover plugins
agent-kit recommend "proof done" -> choose a plugin
agent-kit install agent-proof-of-done --into plugins/agent-proof-of-done
```

## Rust CLI

```sh
cargo run --locked -- list
cargo run --locked -- show agent-proof-of-done
cargo run --locked -- recommend "confidence escalation"
cargo run --locked -- install agent-proof-of-done --dry-run
cargo run --locked -- install agent-proof-of-done --into plugins/agent-proof-of-done
cargo run --locked -- contracts
cargo run --locked -- roadmap
cargo run --locked -- guide agent-proof-of-done
cargo run --locked -- plan ship-safely
cargo run --locked -- flow flow.json
cargo test --locked
```

Output is JSON for agents and automation. `install` clones explicitly selected plugins; it does not fetch anything during `list`, `show`, or `recommend`. The destination must not already exist.

## Agent game plans

Use `guide <plugin>` to get its objective, when to use it, inputs, outputs, failure behavior, prerequisites, and next plugins. Use `plan <goal>` for an ordered workflow such as `ship-safely`, `improve-evals`, or `control-cost`. `AGENTS.md` provides the same entry point for hosts that read repository instructions. The kit does not silently enable every plugin.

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

## Shared contracts

The catalog names the contracts each plugin uses: `tool-effect`, `verification-receipt`, `outcome-label`, `trace`, `policy-decision`, `session`, and `run-step`. These are documented interfaces, not a claim that the kits already share a compiled Rust crate. Agent Proof of Done now includes an outcome comparator: capture a prediction before action, compare it to an independent read after action, and emit a correction signal. Confirmed outcomes can feed the escalation gate; verified runs can feed workflow replay.

The registry is bundled in the binary and validated in CI. `roadmap` lists ideas being built and their owning plugin before a separate repository exists. New standalone plugins are added to the main catalog when a public repository and stable interface exist. No model or hosted service is required to discover plugins.

Agent Golden Eval is published and installable from the catalog.

## Cross-plugin flow

`flow` verifies a host-signed Agent Proof of Done report, forwards conclusive outcome labels to Agent Escalation Gate, and admits a replay suite only when proof is confirmed. Configure executable paths explicitly:

```json
{"proof_binary":"agent-proof-of-done","report":"proof.json","escalation":{"binary":"agent-escalation-gate","state":"escalation.json"},"replay":{"binary":"agent-workflow-replay","suite":"suite.json"}}
```

`AGENT_PROOF_KEY` must be available to the host and proof binary. The flow never retries a write or feeds unconfirmed outcomes to replay.

[MIT license](LICENSE).
