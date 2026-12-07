import unittest

from verify_cube_rule_trace import FACES, apply_turn, verify_trace


class CubeRuleTraceTests(unittest.TestCase):
    def setUp(self):
        faces = {face: face * 9 for face in FACES}
        self.trace = []
        for move in ["R", "U", "U'", "R'"] * 25:
            faces = apply_turn(faces, move)
            self.trace.append({"move": move, "faces": faces})

    def test_complete_trace(self):
        self.assertEqual(verify_trace(self.trace), 100)

    def test_consistently_relabelled_centers(self):
        swap = str.maketrans("UD", "DU")
        for row in self.trace:
            row["faces"] = {face: cells.translate(swap) for face, cells in row["faces"].items()}
        with self.assertRaisesRegex(ValueError, "step 1 "):
            verify_trace(self.trace)

    def test_wrong_intermediate_observation_with_correct_endpoint(self):
        self.trace[49]["faces"] = self.trace[48]["faces"]
        with self.assertRaisesRegex(ValueError, "step 50 "):
            verify_trace(self.trace)

    def test_truncated_trace(self):
        with self.assertRaisesRegex(ValueError, "100"):
            verify_trace(self.trace[:-1])
