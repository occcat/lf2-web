import importlib.util
from pathlib import Path
import unittest

PATH = Path(__file__).resolve().parents[1] / "tools" / "original_parity" / "scenes.py"
SPEC = importlib.util.spec_from_file_location("original_parity_scenes", PATH)
scenes = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(scenes)


def case(character, frame, **setup):
    return {"character_id": character, "target_frame": frame, "setup": setup, "case_id": f"x:{character}:move"}


class ScenesTest(unittest.TestCase):
    def test_each_move_is_listed_once_in_its_plainest_setup(self):
        plan = {
            "cases": [case(1, 240, grounded=False), case(1, 240, grounded=True), case(1, 122, grabbed=1)],
            "basic_cases": [case(0, 60, grounded=True), case(1, 999), case(1, None)],
        }
        listed = [(character, frame, rank) for character, frame, rank, _ in scenes.moves(plan)]
        self.assertEqual(listed, [(0, 60, (0, False)), (1, 122, (1, False)), (1, 240, (0, False))])

    def test_a_scene_places_both_fighters_face_to_face(self):
        name, ticks, spawns, pokes, keys = scenes.scene(7, 251, (0, False), "left")
        self.assertEqual((name, ticks, pokes, keys), ("7:251:left", "200", "", ""))
        self.assertEqual(spawns, "0,7,1200,0,400,251,1,1;1,1,1150,0,400,0,0,2")

    def test_a_catch_links_the_fighters(self):
        *_, spawns, pokes, _ = scenes.scene(7, 122, (1, False), "near")
        self.assertEqual(spawns, "0,7,1200,0,400,122,0,1;1,1,1240,0,400,130,1,2")
        self.assertEqual(pokes, "0,catching,1;1,caught_by,0;0,hold,300")


if __name__ == "__main__":
    unittest.main()
