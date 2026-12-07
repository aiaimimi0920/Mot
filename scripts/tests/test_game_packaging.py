import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from build_desktop_release import copy_game


class GamePackagingTests(unittest.TestCase):
    def setUp(self):
        root = Path(__file__).resolve().parents[2] / "build"
        root.mkdir(exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=root)
        self.root = Path(self.temp.name)
        self.demo = self.root / "Demo"
        (self.demo / "scenes").mkdir(parents=True)
        (self.demo / "scenes/cube.tscn").write_text("fixture", encoding="utf-8")
        self.original = ('config/name="G2A V0.0.1 Companion Demo"\n'
                         'run/main_scene="res://scenes/main.tscn"\n')
        (self.demo / "project.godot").write_text(self.original, encoding="utf-8")

    def tearDown(self):
        self.temp.cleanup()

    def test_game_entry_is_changed_without_mutating_source(self):
        copy_game(self.demo, self.root / "Cube", "cube", "G2A Cube")
        packaged = (self.root / "Cube/project.godot").read_text(encoding="utf-8")
        self.assertIn('run/main_scene="res://scenes/cube.tscn"', packaged)
        self.assertIn('config/name="G2A Cube"', packaged)
        self.assertEqual((self.demo / "project.godot").read_text(encoding="utf-8"), self.original)
        self.assertEqual((self.root / "Cube/scenes/cube.tscn").read_text(encoding="utf-8"), "fixture")

    def test_missing_scene_or_ambiguous_entry_is_rejected_before_copying(self):
        with self.assertRaises(ValueError):
            copy_game(self.demo, self.root / "Missing", "missing", "Missing")
        self.assertFalse((self.root / "Missing").exists())
        for text in ("", self.original + self.original):
            (self.demo / "project.godot").write_text(text, encoding="utf-8")
            with self.assertRaises(ValueError):
                copy_game(self.demo, self.root / "Invalid", "cube", "G2A Cube")
            self.assertFalse((self.root / "Invalid").exists())


if __name__ == "__main__":
    unittest.main()
