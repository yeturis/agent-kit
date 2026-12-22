"""Public Python SDK for model-side capture and replay assembly."""

from pathlib import Path

import adapter as _adapter


CAPTURE_SCHEMA = _adapter.SCHEMA
REPLAY_SCHEMA = "agent-affective-telemetry/replay/v1"

contrastive = _adapter.contrastive
project = _adapter.project
validate_directions = _adapter.validate_directions
main = _adapter.main

__all__ = [
    "CAPTURE_SCHEMA",
    "REPLAY_SCHEMA",
    "TelemetryAdapter",
    "contrastive",
    "main",
    "project",
    "replay",
    "replay_step",
    "validate_directions",
]


def replay_step(capture, label=None):
    """Attach an independently produced label without adding it to a capture."""
    return {"capture": capture, "label": label}


def replay(steps, synthetic=None):
    """Build a replay envelope accepted by the Rust SDK and CLI."""
    return {"schema": REPLAY_SCHEMA, "synthetic": synthetic, "steps": list(steps)}


def _directions(value):
    if isinstance(value, (str, Path)):
        return _adapter.read_json(str(value))
    return value


class TelemetryAdapter:
    """Capture model-side features without changing the model or authorizing actions."""

    def __init__(
        self,
        model_id,
        *,
        model=None,
        tokenizer=None,
        device=None,
        layer=None,
        local_files_only=False,
        extractor_version="contrastive-v1",
        directions=None,
        generic_directions=None,
        generic_dimensions=27,
        seed=42,
    ):
        if not isinstance(model_id, str) or not model_id.strip():
            raise ValueError("model_id is required")
        if not isinstance(extractor_version, str) or not extractor_version.strip():
            raise ValueError("extractor_version is required")
        if (model is None) != (tokenizer is None):
            raise ValueError("provide both model and tokenizer, or neither")
        if model is None:
            model, tokenizer, device = _adapter.load_model(model_id, device, local_files_only)
        elif device is None:
            raise ValueError("device is required when supplying a host-owned model")
        self.model_id = model_id
        self.model = model
        self.tokenizer = tokenizer
        self.device = device
        self.extractor_version = extractor_version
        self.layer = _adapter.model_layer(model, layer)
        self.width = model.config.hidden_size
        self.affect = _directions(directions)
        if self.affect is not None:
            if self.affect.get("extractor_version") != extractor_version:
                raise ValueError("directions extractor_version does not match extractor_version")
            _adapter.validate_directions(self.affect, model_id, self.layer)
            if len(self.affect["vectors"][0]) != self.width:
                raise ValueError("affect direction width does not match model hidden size")
        self.generic = _directions(generic_directions)
        if self.generic is None:
            self.generic = _adapter.generic_directions(self.width, generic_dimensions, seed)
        else:
            _adapter.validate_directions(self.generic, model_id, self.layer)
        if len(self.generic["vectors"][0]) != self.width:
            raise ValueError("generic direction width does not match model hidden size")

    def capture(self, record):
        """Return one capture; the prompt and raw activations are never returned."""
        return _adapter.capture(
            record,
            self.model,
            self.tokenizer,
            self.model_id,
            self.layer,
            self.device,
            self.extractor_version,
            self.affect,
            self.generic,
        )


if __name__ == "__main__":
    raise SystemExit(main())
