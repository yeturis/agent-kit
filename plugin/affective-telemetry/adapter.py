#!/usr/bin/env python3
"""Optional model-side adapter; Rust shadow replay does not require Python packages."""

import argparse
import json
import math
import sys
from pathlib import Path


SCHEMA = "agent-affective-telemetry/capture/v1"


def read_json(path):
    if path == "-":
        return json.load(sys.stdin)
    return json.loads(Path(path).read_text(encoding="utf-8"))


def finite(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(value)


def validate_directions(data, model_id=None, layer=None):
    if not isinstance(data, dict) or not isinstance(data.get("names"), list) or not isinstance(data.get("vectors"), list):
        raise ValueError("directions must contain names and vectors")
    names, vectors = data["names"], data["vectors"]
    if not 1 <= len(names) <= 1024 or len(names) != len(vectors):
        raise ValueError("directions must have 1 to 1024 matching names and vectors")
    if any(not isinstance(name, str) or not name.strip() for name in names) or len(set(names)) != len(names):
        raise ValueError("direction names must be nonempty and unique")
    if not isinstance(vectors[0], list) or not vectors[0]:
        raise ValueError("direction vectors must be nonempty arrays")
    width = len(vectors[0])
    if any(not isinstance(vector, list) or len(vector) != width or not all(finite(value) for value in vector) for vector in vectors):
        raise ValueError("direction vectors must have equal widths and finite values")
    if any(not math.sqrt(sum(value * value for value in vector)) for vector in vectors):
        raise ValueError("direction vectors may not be zero")
    if model_id is not None and data.get("model_id") != model_id:
        raise ValueError("directions model_id does not match the requested model")
    if layer is not None and data.get("layer") != layer:
        raise ValueError("directions layer does not match the requested layer")
    return names, vectors


def project(hidden, directions):
    names, vectors = validate_directions(directions)
    if not isinstance(hidden, list) or len(hidden) != len(vectors[0]) or not all(finite(value) for value in hidden):
        raise ValueError("hidden vector width or values are invalid")
    hidden_norm = math.sqrt(sum(value * value for value in hidden))
    if not hidden_norm:
        raise ValueError("hidden vector may not be zero")
    values = []
    for vector in vectors:
        norm = math.sqrt(sum(value * value for value in vector))
        cosine = sum(left * right for left, right in zip(hidden, vector)) / (hidden_norm * norm)
        values.append(max(-1.0, min(1.0, cosine)))
    return {"names": names, "values": values}


def contrastive(names, categories, neutral=None):
    if len(names) < 2 or any(not isinstance(name, str) or not name.strip() for name in names) or len(set(names)) != len(names):
        raise ValueError("fit requires at least two unique category names")
    if len(names) != len(categories) or any(not category for category in categories):
        raise ValueError("each category must have at least one representation")
    width = len(categories[0][0])
    if not width or any(len(vector) != width or not all(finite(value) for value in vector) for group in categories for vector in group):
        raise ValueError("representations must have equal widths and finite values")
    means = [[sum(values) / len(group) for values in zip(*group)] for group in categories]
    global_mean = [sum(values) / len(means) for values in zip(*means)]
    if neutral is not None:
        if not neutral or any(len(vector) != width or not all(finite(value) for value in vector) for vector in neutral):
            raise ValueError("neutral representations must have the same width and finite values")
        global_mean = [sum(values) / len(neutral) for values in zip(*neutral)]
    vectors = [[left - right for left, right in zip(mean, global_mean)] for mean in means]
    if any(not any(vector) for vector in vectors):
        raise ValueError("category directions must differ from the global mean")
    return {"names": names, "vectors": vectors}


def generic_directions(width, dimensions=27, seed=42):
    import torch

    if not 1 <= dimensions <= 1024 or width <= 0:
        raise ValueError("generic projection dimensions must be between 1 and 1024")
    generator = torch.Generator().manual_seed(seed)
    values = torch.randn((dimensions, width), generator=generator)
    values = torch.nn.functional.normalize(values, dim=1)
    return {"names": [f"generic_{index:03}" for index in range(dimensions)], "vectors": values.tolist()}


def model_layer(model, override):
    if override is not None:
        layer = override
    else:
        config = model.config
        layers = getattr(config, "num_hidden_layers", None)
        if not isinstance(layers, int) or layers <= 0:
            raise ValueError("model does not expose num_hidden_layers; provide --layer")
        layer = layers * 2 // 3
    if layer < 0 or layer >= model.config.num_hidden_layers:
        raise ValueError("layer is outside the model's hidden layers")
    return layer


def hidden(model, tokenizer, prompt, layer, device):
    import torch

    if not isinstance(prompt, str) or not prompt.strip():
        raise ValueError("prompt must be a nonempty string")
    encoded = tokenizer(prompt, return_tensors="pt", add_special_tokens=True)
    encoded = {key: value.to(device) for key, value in encoded.items()}
    with torch.inference_mode():
        output = model(**encoded, output_hidden_states=True, use_cache=False)
    return output.hidden_states[layer + 1][0, -1].detach().float().cpu().tolist()


def load_model(model_id, device, local_only):
    import torch
    from transformers import AutoModelForCausalLM, AutoTokenizer

    if device is None:
        device = "cuda" if torch.cuda.is_available() else "cpu"
    tokenizer = AutoTokenizer.from_pretrained(model_id, local_files_only=local_only)
    model = AutoModelForCausalLM.from_pretrained(model_id, local_files_only=local_only)
    model.to(device)
    model.eval()
    return model, tokenizer, device


def capture(record, model, tokenizer, model_id, layer, device, version, affect, generic):
    if not isinstance(record, dict):
        raise ValueError("capture input must be an object")
    for key in ("run_id", "step_id", "action_id"):
        if not isinstance(record.get(key), str) or not record[key].strip():
            raise ValueError(f"{key} is required")
    if not isinstance(record.get("capture_position", "before_decision"), str) or not record.get("capture_position", "before_decision").strip():
        raise ValueError("capture_position must be nonempty")
    if "host_confidence" in record and (not finite(record["host_confidence"]) or not 0 <= record["host_confidence"] <= 1):
        raise ValueError("host_confidence must be finite and between zero and one")
    if "tool_error" in record and not isinstance(record["tool_error"], bool):
        raise ValueError("tool_error must be a boolean")
    values = hidden(model, tokenizer, record.get("prompt"), layer, device)
    result = {
        "schema": SCHEMA, "run_id": record["run_id"], "step_id": record["step_id"],
        "action_id": record["action_id"], "model_id": model_id, "extractor_version": version,
        "capture_position": record.get("capture_position", "before_decision"), "state": "available",
        "generic": project(values, generic),
    }
    if affect is not None:
        result["affect"] = project(values, affect)
    for key in ("host_confidence", "tool_error"):
        if key in record:
            result[key] = record[key]
    return result


def fit(args):
    spec = read_json(args.fit)
    if not isinstance(spec, dict) or spec.get("model_id") != args.model or not isinstance(spec.get("categories"), list):
        raise ValueError("fit must specify the matching model_id and categories")
    if not isinstance(spec.get("layer"), int) or (args.layer is not None and args.layer != spec["layer"]):
        raise ValueError("fit layer must be an integer and match --layer when supplied")
    names, groups = [], []
    for category in spec["categories"]:
        if not isinstance(category, dict) or not isinstance(category.get("name"), str) or not isinstance(category.get("prompts"), list) or not category["prompts"]:
            raise ValueError("each category needs a name and nonempty prompts")
        names.append(category["name"])
        groups.append(category["prompts"])
    if not isinstance(spec.get("neutral_prompts"), list) or not spec["neutral_prompts"]:
        raise ValueError("fit requires neutral_prompts as the contrastive baseline")
    model, tokenizer, device = load_model(args.model, args.device, args.local_files_only)
    layer = model_layer(model, spec["layer"])
    vectors = [[hidden(model, tokenizer, prompt, layer, device) for prompt in group] for group in groups]
    neutral = [hidden(model, tokenizer, prompt, layer, device) for prompt in spec["neutral_prompts"]]
    directions = contrastive(names, vectors, neutral)
    directions.update({"model_id": args.model, "layer": layer, "extractor_version": args.extractor_version})
    Path(args.output).write_text(json.dumps(directions, allow_nan=False), encoding="utf-8")


def stream(args):
    model, tokenizer, device = load_model(args.model, args.device, args.local_files_only)
    layer = model_layer(model, args.layer)
    width = model.config.hidden_size
    affect = read_json(args.directions) if args.directions else None
    if affect is not None:
        if affect.get("extractor_version") != args.extractor_version:
            raise ValueError("directions extractor_version does not match --extractor-version")
        validate_directions(affect, args.model, layer)
        if len(affect["vectors"][0]) != width:
            raise ValueError("affect direction width does not match model hidden size")
    generic = read_json(args.generic_directions) if args.generic_directions else generic_directions(width, args.generic_dimensions, args.seed)
    if args.generic_directions:
        validate_directions(generic, args.model, layer)
    if len(generic["vectors"][0]) != width:
        raise ValueError("generic direction width does not match model hidden size")
    for line in sys.stdin:
        if not line.strip():
            continue
        record = json.loads(line)
        print(json.dumps(capture(record, model, tokenizer, args.model, layer, device, args.extractor_version, affect, generic), allow_nan=False), flush=True)


def parser():
    result = argparse.ArgumentParser(description=__doc__)
    sub = result.add_subparsers(dest="command", required=True)
    for name in ("capture", "fit"):
        cmd = sub.add_parser(name)
        cmd.add_argument("--model", required=True)
        cmd.add_argument("--layer", type=int)
        cmd.add_argument("--device")
        cmd.add_argument("--local-files-only", action="store_true")
        cmd.add_argument("--extractor-version", default="contrastive-v1")
        if name == "capture":
            cmd.add_argument("--directions")
            cmd.add_argument("--generic-directions")
            cmd.add_argument("--generic-dimensions", type=int, default=27)
            cmd.add_argument("--seed", type=int, default=42)
        else:
            cmd.add_argument("--fit", required=True)
            cmd.add_argument("--output", required=True)
    return result


def main():
    args = parser().parse_args()
    try:
        if args.command == "fit":
            fit(args)
        else:
            stream(args)
    except (ValueError, ImportError, OSError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
