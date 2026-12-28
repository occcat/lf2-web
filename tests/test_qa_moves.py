"""Cover the matrix's input, grapple and spawn semantics with synthetic frames."""
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
from move_guide import moves_for, parse_frames, repair_move_frames
from qa_moves import (
    EDITIONS,
    basic_cases_for,
    build_edition,
    build_matrix,
    command_edges,
    copy_routes,
    describe_path,
    expectation,
    helper_origins,
    inputs,
    paths,
    projectile_profiles,
    route_case,
)


class MoveMatrixTests(unittest.TestCase):
    def test_automatic_combo_path_and_hitbox_expectations(self):
        frames = parse_frames("""
            <frame> 0 standing
              state: 0 hit_Fa: 251
            <frame_end>
            <frame> 251 first
              state: 3 next: -252 wait: 2
              itr: kind: 0 w: 10 injury: 15 itr_end:
              opoint: kind: 1 oid: 201 action: 1 dvx: 10 facing: 30 opoint_end:
            <frame_end>
            <frame> 252 second
              state: 3 next: 251 dvx: 4 hit_j: 253
            <frame_end>
            <frame> 253 finish
              state: 3 next: 999 mp: 90
            <frame_end>
        """)
        reached = paths(frames, list(command_edges(frames)))
        path = describe_path(252, reached, "left")
        self.assertEqual(path["start_frame"], 0)
        self.assertEqual(path["steps"][0]["keys"], ["defend", "left", "attack"])
        self.assertEqual(path["steps"][0]["target_frame"], 251)
        self.assertEqual(inputs("ja", "right"), ["defend", "jump", "attack"])
        effect = expectation(frames, 251, {201: {"type": 3}})
        self.assertEqual(effect["end"], "loop")
        self.assertEqual(effect["frames"], [251, 252])
        self.assertEqual(effect["timing"], [[251, 3], [252, 2]])
        self.assertEqual(effect["damage"], [{"frame": 251, "injury": 15, "mechanism": "itr"}])
        self.assertEqual(effect["motion"], [{"frame": 252, "dvx": 4}])
        self.assertEqual(effect["spawns"][0]["count"], 3)
        self.assertEqual(effect["spawns"][0]["projectile_profile"], "201:1")

    def test_grapple_branches_and_recovery_appear_in_guide(self):
        frames = parse_frames("""
            <frame> 0 standing
              state: 0 hit_Fa: 240
            <frame_end>
            <frame> 120 catching
              state: 9
              cpoint: kind: 1 aaction: 122 taction: -123 cpoint_end:
            <frame_end>
            <frame> 121 catching
              state: 9 hit_a: 124
              cpoint: kind: 1 aaction: 126 taction: -126 cpoint_end:
            <frame_end>
            <frame> 122 grapple hit
            <frame_end>
            <frame> 123 grapple throw
            <frame_end>
            <frame> 124 header has priority
            <frame_end>
            <frame> 126 unreachable cpoint
            <frame_end>
            <frame> 240 healing
              state: 3 hit_d: 999 mp: -1080
            <frame_end>
        """)
        guide = {(m["input"], m["frame"]): m for m in moves_for("vanilla", 1, frames)}
        self.assertEqual(guide[("攻", 122)]["condition"], "抓住对手时")
        self.assertEqual(guide[("方向+攻", 123)]["condition"], "抓住对手时")
        self.assertNotIn(("攻 / 方向+攻", 126), guide)
        self.assertEqual(guide[("防+前+攻 → 防", 0)]["skill"], "收招")
        self.assertEqual(guide[("防+前+攻", 240)]["cost"], "回复 体力 10 · 气 80")

    def test_rudolf_copy_and_recopy_use_different_triggers(self):
        frames = parse_frames("""
            <frame> 0 standing
              state: 0 hit_ja: 295
            <frame_end>
            <frame> 120 catching
              state: 9 hit_ja: 235
              cpoint: kind: 1 vaction: 130 cpoint_end:
            <frame_end>
            <frame> 235 copy
              state: 9
              cpoint: kind: 1 throwvx: 8 throwinjury: -1 cpoint_end:
            <frame_end>
            <frame> 295 copy again
              state: 500 next: 298
            <frame_end>
            <frame> 298 copied
              state: 501
            <frame_end>
        """)
        reached = paths(frames, list(command_edges(frames)))
        first, later = copy_routes(frames, reached, {5: {}, 7: {}})
        self.assertEqual((first["mechanism"], first["trigger_frame"]), ("copy", 235))
        self.assertTrue(first["requires_grab_of_target"])
        self.assertEqual(first["path"]["start_frame"], 120)
        self.assertEqual((later["mechanism"], later["trigger_frame"]), ("recopy", 298))
        self.assertTrue(later["requires_recorded_target"])
        self.assertEqual(later["path"]["steps"][0]["target_frame"], 295)
        case = {"case_id": "move", "command": "ja", "expected": {"frames": [1]}}
        self.assertEqual(route_case(case, first)["expected"]["on_command"]["ground_frame"], 245)
        self.assertEqual(case["expected"], {"frames": [1]})

    def test_helpers_can_spawn_from_objects_or_stage(self):
        frames = parse_frames("""
            <frame> 5 spawn
              opoint: kind: 1 oid: 39 action: 123 opoint_end:
            <frame_end>
        """)
        stage = """
            <stage> id: 39
              id: 39 act: 200 hp: 100
              id: 39 act: 200 hp: 200
            <stage_end>
        """
        origins = helper_origins(lambda _: stage, {201: frames}, {39: {"direct": False}})
        self.assertEqual(origins[39], [
            {"kind": "spawn", "source_id": 201, "trigger_frame": 5, "target_frame": 123},
            {"kind": "stage", "stage_id": 39, "target_frame": 200},
        ])
        objects = {201: {"type": 3}, 39: {"type": 0}}
        case = {"expected": {"spawns": [{"oid": 201, "action": 5}]}}
        profiles = projectile_profiles({201: frames}, objects, [case])
        self.assertEqual(profiles["201:5"]["spawns"][0]["object_type"], 0)
        self.assertEqual(profiles["39:123"]["end"], "missing")

    def test_blink_sentinel_is_distinct_from_missing_frame(self):
        frames = parse_frames("""
            <frame> 250 disappear
              state: 15 next: 1280
            <frame_end>
            <frame> 360 missing link
              state: 15 next: 361
            <frame_end>
        """)
        hidden = expectation(frames, 250, {})
        self.assertEqual(hidden["end"], "invisibility")
        self.assertEqual(hidden["effects"], [{"frame": 250, "blink_time": -180, "recovery_frame": 0}])
        broken = expectation(frames, 360, {})
        self.assertEqual(broken["end"], "missing")
        self.assertEqual(broken["missing_frame"], 361)

    def test_repairs_only_known_missing_recovery_frames(self):
        frames = {360: {"next": 361}, 362: {"next": 0}}
        self.assertEqual(repair_move_frames("vanilla", 5, frames), [])
        self.assertEqual(repair_move_frames("kate", 5, {**frames, 361: {}}), [])
        self.assertEqual(repair_move_frames("kate", 5, {360: frames[360]}), [])
        self.assertEqual(repair_move_frames("kate", 5, frames), [
            {"kind": "next", "source_frame": 360, "missing_frame": 361,
             "replacement_frame": 362, "effective_next": 362},
        ])
        self.assertEqual(frames[360]["next"], 362)

        for cid, sources, missing in ((15, (124, 125), 297), (33, (128,), 260)):
            frames = {source: {"next": missing} for source in sources}
            self.assertFalse(repair_move_frames("ntsd", cid, {**frames, missing: {}}))
            changes = repair_move_frames("ntsd", cid, frames)
            self.assertEqual([change["source_frame"] for change in changes], list(sources))
            self.assertTrue(all(frames[source]["next"] == 999 for source in sources))

    def test_bandit_preparation_requires_live_transform_chain(self):
        frames = parse_frames("""
            <frame> 0 standing
              pic: 0 state: 0 centerx: 39 centery: 79 hit_ja: 350
              bdy: kind: 0 x: 21 y: 18 w: 43 h: 62 bdy_end:
            <frame_end>
            <frame> 351 transform
              state: 7 next: 352
            <frame_end>
            <frame> 352 transform
              state: 7 next: 320
            <frame_end>
            <frame> 320 transform
              state: 8053 next: 999
            <frame_end>
        """)
        self.assertFalse(repair_move_frames("kate", 30, frames))
        self.assertFalse(repair_move_frames("kate", 30, {0: frames[0], 351: frames[351]}, kate_bandit=True))
        self.assertEqual(repair_move_frames("kate", 30, frames, kate_bandit=True), [
            {"kind": "restore_preparation", "missing_frame": 350, "replacement_frame": 350},
        ])
        self.assertEqual(frames[350]["bdy"], frames[0]["bdy"])
        self.assertEqual(frames[350]["mp"], 25)
        self.assertEqual(frames[350]["wait"], 20)
        self.assertNotIn("hit_ja", frames[350])
        guide = {m["frame"]: m["input"] for m in moves_for("kate", 30, frames)}
        self.assertEqual(guide[350], "防+跳+攻")
        self.assertEqual(guide[351], "防+跳+攻 → 攻")
        self.assertFalse(repair_move_frames("kate", 30, frames, kate_bandit=True))

    def test_kate_grab_ignores_glued_attack_header(self):
        text = """
            <frame> 122 grapple hit
              state: 9
            <frame_end>
            <frame> 232 grapple throw
              state: 9
            <frame_end>
            <frame> 244 catching
              state: 9 hit_a:122
              cpoint: kind: 1 aaction: 122 taction: -232 cpoint_end:
            <frame_end>
        """
        for cid in (7, 51, 52):
            frames = parse_frames(text)
            self.assertEqual(repair_move_frames("kate", cid, frames)[0]["raw_target"], 122)
            self.assertIn(("方向+攻", 232), {(m["input"], m["frame"]) for m in moves_for("kate", cid, frames)})
        frames = parse_frames(text.replace("hit_a:122", "hit_a: 122"))
        self.assertFalse(repair_move_frames("kate", 7, frames))
        self.assertNotIn(("方向+攻", 232), {(m["input"], m["frame"]) for m in moves_for("kate", 7, frames)})

    def test_hidan_charge_repair_requires_matching_exit_inputs(self):
        frames = {
            292: {"hit_a": 294, "hit_d": 294, "hit_j": 294},
            293: {"hit_a": 294, "hit_d": 294, "hit_j": 29},
            294: {"next": 999},
        }
        for cid in (24, 56):
            self.assertFalse(repair_move_frames("ntsd", cid, {**frames, 29: {}}))
            self.assertFalse(repair_move_frames("ntsd", cid, {292: frames[292], 293: frames[293]}))
            for source, field in ((292, "hit_a"), (292, "hit_d"), (292, "hit_j"),
                                  (293, "hit_a"), (293, "hit_d")):
                mismatched = {**frames, source: {**frames[source], field: 0}}
                self.assertFalse(repair_move_frames("ntsd", cid, mismatched))
            actual = frames.copy()
            self.assertEqual(repair_move_frames("ntsd", cid, actual), [
                {"kind": "input", "source_frame": 293, "field": "hit_j",
                 "missing_frame": 29, "replacement_frame": 294},
            ])
            self.assertEqual(actual[293]["hit_j"], 294)
        self.assertFalse(repair_move_frames("vanilla", 24, frames))
        self.assertFalse(repair_move_frames("ntsd", 25, frames))
        self.assertEqual(frames[293]["hit_j"], 29)

    def test_matrix_tests_the_repaired_charge_frame_independently(self):
        data = {
            "data/data.txt": "<object> id: 24 type: 0 file: player.dat <object_end>",
            "player.dat": """
                <frame> 0 standing
                  state: 0 hit_Dj: 292
                <frame_end>
                <frame> 292 charge
                  state: 17 next: 293 hit_a: 294 hit_d: 294 hit_j: 294
                <frame_end>
                <frame> 293 charge
                  state: 17 next: 292 hit_a: 294 hit_d: 294 hit_j: 29
                <frame_end>
                <frame> 294 charge
                  state: 15 next: 999
                <frame_end>
            """,
        }
        with patch("qa_moves.read_asset", side_effect=lambda files, root, path, family: data.get(path, "")):
            edition = build_edition(Path("."), "ntsd", {"files": {}, "family": "ntsd"})
        jump = [case for case in edition["cases"] if case["command"] == "j"]
        self.assertEqual({(c["source_frame"], c["target_frame"], c["facing"]) for c in jump}, {
            (292, 294, "left"), (292, 294, "right"), (293, 294, "left"), (293, 294, "right"),
        })
        original, = edition["invalid_edges"]
        self.assertEqual((original["raw_target"], original["effective_target"]), (29, 294))

    def test_an_edition_without_moves_is_an_error(self):
        data = {
            "data/data.txt": "<object> id: 1 type: 0 file: one.dat <object_end>",
            "one.dat": "<frame> 0 standing\n state: 0 hit_Fa: 251\n<frame_end>\n<frame> 251 ball\n state: 3 next: 999\n<frame_end>",
        }
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "manifests").mkdir()
            for edition in EDITIONS:
                family = edition if edition in ("ntsd", "vanilla") else "kate"
                (root / "manifests" / f"{edition}.json").write_text(json.dumps({"files": {}, "family": family}), encoding="utf-8")
            with patch("qa_moves.read_asset", side_effect=lambda files, root, path, family: data.get(path, "")):
                self.assertTrue(all(plan["cases"] for plan in build_matrix(root).values()))
            # Bytes that nobody can read, like those of a compressed file to a tool from before there were any.
            with patch("qa_moves.read_asset", side_effect=lambda files, root, path, family:
                       "" if family == "ntsd" else data.get(path, "")), self.assertRaisesRegex(SystemExit, "^ntsd 没有读出任何招式"):
                build_matrix(root)

    def test_basic_cases_use_native_actions_without_overridden_inputs(self):
        frames = parse_frames("""
            <frame> 0 standing
              state: 0 hit_j: 212
            <frame_end>
            <frame> 60 punch
              state: 3 next: 999
            <frame_end>
            <frame> 65 punch
              state: 3 next: 999
            <frame_end>
            <frame> 70 punch
              state: 3 next: 999
            <frame_end>
            <frame> 80 jump attack
              state: 3 next: 999
            <frame_end>
            <frame> 110 defend
              state: 7 next: 999
            <frame_end>
            <frame> 210 jump
              state: 4 next: 212
            <frame_end>
            <frame> 212 airborne
              state: 4
            <frame_end>
        """)
        cases = [case for case in basic_cases_for(7, "vanilla", frames, {}, {"kind": "direct"})
                 if case["facing"] == "right"]
        self.assertEqual([case["target_frame"] for case in cases], [60, 70, 80, 110])
        self.assertEqual(set(cases[0]["target_alternatives"]), {60, 65})
        self.assertEqual(cases[1]["setup"]["can_hit_flag"], 1)
        self.assertFalse(cases[2]["setup"]["grounded"])
