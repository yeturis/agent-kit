import unittest
from types import SimpleNamespace
from unittest.mock import patch

import adapter
import agent_affective_telemetry as sdk


class AdapterTests(unittest.TestCase):
    def test_project_is_cosine_bounded_and_named(self):
        result = adapter.project([3, 4], {"names": ["x", "y"], "vectors": [[1, 0], [0, 1]]})
        self.assertEqual(result["names"], ["x", "y"])
        self.assertAlmostEqual(result["values"][0], 0.6)
        self.assertAlmostEqual(result["values"][1], 0.8)

    def test_directions_validate_model_layer_and_dimensions(self):
        directions = {"model_id": "model", "layer": 2, "names": ["a"], "vectors": [[1, 0]]}
        adapter.validate_directions(directions, "model", 2)
        with self.assertRaisesRegex(ValueError, "model_id"):
            adapter.validate_directions(directions, "other", 2)
        with self.assertRaisesRegex(ValueError, "width"):
            adapter.project([1], directions)

    def test_fit_contrasts_against_neutral_and_rejects_degenerate_categories(self):
        result = adapter.contrastive(["a", "b"], [[[2, 0], [4, 0]], [[0, 2], [0, 4]]], [[1, 1]])
        self.assertEqual(result["vectors"], [[2, -1], [-1, 2]])
        with self.assertRaisesRegex(ValueError, "differ"):
            adapter.contrastive(["a", "b"], [[[1, 1]], [[1, 1]]])

    def test_invalid_direction_values_and_duplicate_names_fail(self):
        with self.assertRaisesRegex(ValueError, "finite"):
            adapter.validate_directions({"names": ["a"], "vectors": [[float("nan")]]})
        with self.assertRaisesRegex(ValueError, "unique"):
            adapter.validate_directions({"names": ["a", "a"], "vectors": [[1], [2]]})

    def test_sdk_captures_with_host_model_without_returning_prompt(self):
        model = SimpleNamespace(config=SimpleNamespace(num_hidden_layers=3, hidden_size=2))
        generic = {"model_id": "model", "layer": 1, "names": ["g"], "vectors": [[1, 0]]}
        affect = {"model_id": "model", "layer": 1, "extractor_version": "contrastive-v1", "names": ["a"], "vectors": [[0, 1]]}
        with patch.object(adapter, "hidden", return_value=[3, 4]):
            instance = sdk.TelemetryAdapter("model", model=model, tokenizer=object(), device="cpu", layer=1, directions=affect, generic_directions=generic)
            capture = instance.capture({"run_id": "r", "step_id": "s", "action_id": "a", "prompt": "private"})
        self.assertEqual(capture["schema"], sdk.CAPTURE_SCHEMA)
        self.assertAlmostEqual(capture["generic"]["values"][0], 0.6)
        self.assertAlmostEqual(capture["affect"]["values"][0], 0.8)
        self.assertNotIn("prompt", capture)

    def test_sdk_replay_keeps_labels_separate(self):
        capture = {"schema": sdk.CAPTURE_SCHEMA}
        label = {"verdict": "unknown"}
        result = sdk.replay([sdk.replay_step(capture, label)], synthetic=True)
        self.assertEqual(result["schema"], sdk.REPLAY_SCHEMA)
        self.assertEqual(result["steps"][0]["capture"], capture)
        self.assertEqual(result["steps"][0]["label"], label)
        self.assertNotIn("label", capture)


if __name__ == "__main__":
    unittest.main()
