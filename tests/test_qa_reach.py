"""Check with synthetic data which moves count as reached by keys, and that they are reported apart."""
from collections import Counter
import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
from qa_reach import annotate, describe, start_of
from qa_report import write_report

STANDING = {"grounded": True, "grabbed": None}


def case(command="Fa", source=0, target=240, mechanism="hit", setup=STANDING, route=None, **changes):
    expected = {"frames": [target, target + 1], "timing": [[target, 3]], "effects": [], "end": "recover",
                "sustained": False}
    row = {"case_id": f"{source}:{command}:{target}", "character_id": 7, "source_frame": source,
           "target_frame": target, "mechanism": mechanism, "command": command, "setup": dict(setup),
           "route": route or {"kind": "direct"}, "expected": expected}
    return {**row, **changes}


def reached(poses, steps=(), moves=()):
    names = ("file", "frame", "command", "damage")
    return {"poses": [{"pose": list(pose)} for pose in poses],
            "steps": [{"pose": list(pose), "to": list(to)} for pose, to in steps],
            "moves": [dict(zip(names, move)) for move in moves]}


def start(row, data, edges=()):
    annotate({"cases": [row], "basic_cases": [], "invalid_edges": list(edges)}, data)
    return row["start"]


POSED = {reason: {"kind": "posed", "reason": reason} for reason in ("form", "pose", "command", "unchecked")}
GROUND, AIR = (7, 0, 0, 0), (7, 0, 0, 1)


class ReachTests(unittest.TestCase):
    def test_a_pose_is_not_enough_without_the_command(self):
        self.assertEqual(start(case(), reached([])), POSED["pose"])
        self.assertEqual(start(case(), reached([GROUND])), POSED["command"])
        self.assertEqual(start(case(), reached([GROUND], moves=[(7, 0, "D^A", 40)])), POSED["command"])
        self.assertEqual(start(case(), reached([GROUND], moves=[(7, 0, "D<A", 40), (7, 0, "D>A", 0)])),
                         {"kind": "keys", "damage": 40})

    def test_what_followed_counts_when_nobody_tried_the_command(self):
        followed = reached([GROUND], [(GROUND, (7, 240))])
        self.assertEqual(start(case(), followed), {"kind": "keys", "damage": None})
        brief = case()
        brief["expected"]["timing"] = [[240, 1]]
        self.assertEqual(start(brief, reached([GROUND], [(GROUND, (7, 241))]))["kind"], "keys")
        self.assertEqual(start(case(), reached([GROUND], [(GROUND, (7, 241))])), POSED["command"])
        # The same number in the frames of somebody else is another pose.
        self.assertEqual(start(case(), reached([GROUND], [(GROUND, (51, 240))])), POSED["command"])

    def test_holding_somebody_is_a_pose_of_its_own(self):
        throw = case("throw", 121, 232, "cpoint", {**STANDING, "grabbed": 1})
        alone = reached([(7, 121, 0, 0)], moves=[(7, 121, "throw", 30)])
        self.assertEqual(start(throw, alone), POSED["pose"])
        holding = reached([(7, 121, 1, 0)], moves=[(7, 121, "throw", 30)])
        self.assertEqual(start(throw, holding), {"kind": "keys", "damage": 30})

    def test_an_own_command_that_overrides_the_hold_is_looked_up_by_its_name(self):
        throw = case("throw", 125, 128, "cpoint", {**STANDING, "grabbed": 1})
        throw["expected"]["on_command"] = {"kind": "hit_overrides_cpoint"}
        self.assertEqual(start(throw, reached([(7, 125, 1, 0)], moves=[(7, 125, "A", 5)]))["kind"], "keys")

    def test_transformations_have_to_be_seen(self):
        copied = case(route={"kind": "transform", "mechanism": "copy", "source_id": 5})
        works = [(7, 0, "D>A", 0)]
        self.assertEqual(start(dict(copied), reached([GROUND], moves=works)), POSED["form"])
        turned = [((5, 298, 0, 0), (7, 0))]
        self.assertEqual(start(dict(copied), reached([GROUND], turned, works))["kind"], "keys")
        becomes = case("ja", 298, 301)
        becomes["expected"]["effects"] = [{"frame": 301, "character_id": 51}]
        turning = [((7, 298, 0, 0), (51, 0))]
        self.assertEqual(start(becomes, reached([(7, 298, 0, 0)], turning))["kind"], "keys")

    def test_a_case_moves_to_the_frame_and_height_it_was_seen_at(self):
        row = case(source=9, source_frames=[9, 10, 11])
        found = reached([(7, 9, 0, 0), (7, 11, 0, 1)], moves=[(7, 11, "D>A", 0)])
        self.assertEqual(start(row, found)["kind"], "keys")
        self.assertEqual((row["source_frame"], row["posed_frame"], row["setup"]["grounded"]), (11, 9, False))
        kept = case()
        start(kept, reached([GROUND, AIR], moves=[(7, 0, "D>A", 0)]))
        self.assertEqual((kept["source_frame"], kept["setup"]), (0, STANDING))
        self.assertNotIn("posed_frame", kept)

    def test_rejected_inputs_only_need_the_pose(self):
        edges = [{"character_id": 7, "source_frame": frame} for frame in (0, 5)]
        start(case(), reached([GROUND]), edges)
        self.assertEqual([edge["start"]["kind"] for edge in edges], ["keys", "posed"])

    def test_unconfirmed_poses_are_listed_once(self):
        plan = {"cases": [case(), case("ja", target=250), case("a", 60, 65)], "basic_cases": [],
                "invalid_edges": []}
        self.assertEqual(start_of(plan["cases"][0]), POSED["unchecked"])
        annotate(plan, reached([GROUND]))
        self.assertEqual(describe(plan), ["姿势到过，这一招没有打出来：7:0（Fa→240、ja→250）",
                                          "没见过这个姿势：7:60（a→65）"])


class ReportTests(unittest.TestCase):
    def test_posed_cases_are_counted_apart(self):
        cases = [case("a", 0, 60), case("j", 5, 70), case("d", 9, 80), case("Ua", 0, 90)]
        starts = [{"kind": "keys", "damage": 0}, POSED["pose"], POSED["command"], {"kind": "keys", "damage": 20}]
        for row, begin in zip(cases, starts):
            row["start"] = begin
        edge = {"character_id": 7, "source_frame": 5, "start": POSED["pose"]}
        plan = {"characters": [{"direct": cases}], "cases": cases, "basic_cases": [], "invalid_edges": [edge]}
        flags = {1: ["wrong-target"], 3: ["no-damage"]}
        first = [{"index": i, "held": 1, "repeat": repeat, "flags": flags.get(i, []), "damage": 0 if i > 1 else 20}
                 for i in range(4) for repeat in range(5)]
        place = {"held": 1, "distance": 25, "playerY": 0, "targetY": 0, "targetZ": 0, "matched": True}
        extra = [{**place, "index": i, "case_id": cases[i]["case_id"], "repeat": repeat, **changes}
                 for i, changes in ((2, {}), (3, {"targetY": -100})) for repeat in range(5)]
        confirm = [{"check": "reject", "index": 0, "repeat": repeat, "observed": repeat > 0} for repeat in range(5)]
        with tempfile.TemporaryDirectory() as temp:
            for name, rows in (("", first), (".extra", extra), (".confirm", confirm)):
                text = "".join(json.dumps(row) + "\n" for row in rows)
                (Path(temp) / f"vanilla{name}.jsonl").write_text(text, encoding="utf-8")
            report = write_report([("vanilla", plan)], Path(temp))["vanilla"]
            lines = (Path(temp) / "cases.csv").read_text(encoding="utf-8-sig").splitlines()
        keys, posed = report["starts"]["keys"], report["starts"]["posed"]
        self.assertEqual((keys["cases"], keys["runs"], keys["damaged"], keys["errors"]), (2, 10, 1, Counter()))
        self.assertEqual((posed["cases"], posed["damaged"], posed["five_hits"], posed["invalid"]), (2, 1, 1, 1))
        self.assertEqual(posed["errors"], {"wrong-target": 5, "unsafe-input": 1})
        self.assertEqual((keys["lifted"], posed["lifted"]), ([cases[3]["case_id"]], []))
        self.assertEqual(report["only_placed_damage"], [cases[0]["case_id"]])
        self.assertEqual(report["reasons"], {"pose": 1, "command": 1})
        self.assertIn("按键走得到,,0,", lines[1])
        self.assertIn("摆位，未确认可达,没见过这个姿势,,", lines[2].replace('"', ""))


if __name__ == "__main__":
    unittest.main()
