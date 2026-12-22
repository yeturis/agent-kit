import unittest

import adapter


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


if __name__ == "__main__":
    unittest.main()
