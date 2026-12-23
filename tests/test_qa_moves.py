"""Cover the matrix's input, grapple and spawn semantics with synthetic frames."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
from move_guide import moves_for, parse_frames
from qa_moves import (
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
