"""Check planning, scheduling and summarizing of the full sweep with synthetic data."""
from argparse import Namespace
import json
from pathlib import Path
import struct
import sys
import tempfile
import threading
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import qa_sweep
from move_guide import parse_frames


def object_file(kind, text, sheets=()):
    return {"type": kind, "file": "data/x.dat", "frames": parse_frames(text), "sheets": list(sheets)}


def options(output, **changes):
    values = dict(output=Path(output), steps=list(qa_sweep.STEPS), shards=2, seeds=[1, 2], sandbox_seeds=[1],
                  budget=100, stall=40, campaign_budget=500, wave_goal=3, repeats=1, verify=5)
    return Namespace(**{**values, **changes})


def audit(**changes):
    empty = {name: [] for name in (*qa_sweep.FINDING_KINDS, "residue")}
    return {"peak": 5, "live": 3, "saturatedTicks": 0, **empty, **changes}


def stage_row(cid, start, seed, status="section-goal", **changes):
    row = {"edition": "vanilla", "character": {"id": cid, "name": "N"}, "seed": seed, "start": start,
           "status": status, "ticks": 90, "stage": 1, "phase": 0, "completed": [start],
           "events": [{"tick": 30, "fromStage": start, "stage": start + 1}], "ms": 12, "audit": audit()}
    return {**row, **changes}


def member(seat, cid, **changes):
    """One line of the team report. `cid` is None for somebody who is not there."""
    if cid is None:
        return {"seat": seat, "slot": seat + 10, "id": None, "fused": False, **changes}
    scores = {"kills": 1, "attack": 300, "lost": 20, "mp": 50, "picked": 0}
    return {"seat": seat, "slot": seat + 10 if seat else 0, "id": cid, "hp": 500, "x": 100, "y": 0, "z": 400,
            "frame": 0, **scores, **changes}


def team_row(cid, allies, seed=1, **changes):
    row = {"allies": allies, "assisted": False, "down": 0, "boards": [], "events": [],
           "exitAt": 800, "heldBoard": 0,
           "team": [member(seat, fighter) for seat, fighter in enumerate((cid, *allies))]}
    return stage_row(cid, 0, seed, **{**row, **changes})


def section_end(stage, following, **changes):
    return {"tick": 30, "fromStage": stage, "stage": following, "down": 0, "standing": 1, "exit": 5, **changes}


class DataCheckTests(unittest.TestCase):
    SHEET = {"start": 0, "path": "sprite/a.bmp", "w": 10, "h": 10, "row": 2, "col": 2}

    def issues(self, objects, oid):
        return [(i["issue"], i["frame"], i["field"], i["target"])
                for i in qa_sweep.check_object(oid, objects[oid], objects)]

    def test_reports_unguarded_jumps_and_spawns_only(self):
        fighter = object_file(qa_sweep.FIGHTER, """
            <frame> 0 standing
              pic: 0 state: 0 next: 999 hit_a: 77
              opoint: kind: 1 oid: 200 action: 5 opoint_end:
            <frame_end>
            <frame> 1 punch
              pic: 999 state: 3 next: -8
              cpoint: kind: 1 aaction: 9 taction: -1 cpoint_end:
              itr: kind: 1 catchingact: 6 6 itr_end:
            <frame_end>
            <frame> 2 gone
              pic: 4 state: 3 next: 1000
            <frame_end>
        """, [self.SHEET])
        ball = object_file(qa_sweep.ATTACK, """
            <frame> 0 fly
              pic: 0 state: 3000 next: 0 hit_a: 50 hit_j: 49 hit_Fa: 7 hit_d: 20
            <frame_end>
        """, [self.SHEET])
        objects = {1: fighter, 200: ball}
        self.assertEqual(self.issues(objects, 1), [
            ("undefined-spawn", 0, "opoint.action", 5),
            ("undefined-frame", 1, "next", 8),
            ("undefined-frame", 1, "cpoint.aaction", 9),
            ("undefined-frame", 1, "itr.catchingact", 6),
            ("unmapped-pic", 2, "pic", 4),
        ])
        # Only the frame reached when its energy runs out is a jump on an attack object.
        self.assertEqual(self.issues(objects, 200), [("undefined-frame", 0, "hit_d", 20)])

    def test_unknown_spawned_object_is_reported(self):
        lonely = object_file(qa_sweep.CRIMINAL, """
            <frame> 0 a
              pic: 0 next: 0
              opoint: kind: 1 oid: 7 action: 0 opoint_end:
            <frame_end>
        """, [self.SHEET])
        self.assertEqual(self.issues({3: lonely}, 3), [("unknown-object", 0, "opoint.oid", 7)])

    def test_stage_fighters_must_appear_in_a_defined_frame(self):
        objects = {4: {"type": 0, "file": "henry.dat", "frames": {0: {}, 9: {}}},
                   150: {"type": 2, "file": "stone.dat", "frames": {0: {}}},
                   300: {"type": 5, "file": "criminal.dat", "frames": {2: {}}}}
        text = """<stage> id: 21
<phase> bound: 900
 id: 4 hp: 50 act: 9
 id: 4 hp: 50
<phase_end>
<phase> bound: 900
 id: 150 act: 70
 id: 300 hp: 9 act: 3 y: 0
 id: 4 hp: 1200 act: 247 join: 3000 <boss>
<phase_end>
<stage_end>
"""
        found = [(i["id"], i["stage"], i["phase"], i["target"]) for i in qa_sweep.check_stages(text, objects)]
        self.assertEqual(found, [(300, 21, 1, 3), (4, 21, 1, 247)])

    def test_sheets_are_checked_against_the_real_bitmap(self):
        obj = object_file(qa_sweep.ATTACK, """
            <frame> 0 a
              pic: 1 next: 0
            <frame_end>
            <frame> 1 b
              pic: 3 next: 0
            <frame_end>
        """, [self.SHEET])
        check = lambda size: [(i["issue"], i.get("pics")) for i in qa_sweep.check_sheet(5, obj, self.SHEET, size)]
        self.assertEqual(check((21, 21)), [])
        self.assertEqual(check((21, 12)), [("cell-outside-bitmap", [3])])
        self.assertEqual(check(None), [("missing-bitmap", None)])

    def test_bitmap_and_sheet_headers(self):
        header = b"BM" + bytes(16) + struct.pack("<ii", 21, -40)
        self.assertEqual(qa_sweep.bitmap_size(header), (21, 40))
        self.assertIsNone(qa_sweep.bitmap_size(b"PNG"))
        self.assertEqual(
            qa_sweep.parse_sheets("file(0-3): Sprite\\A.bmp  w: 10  h: 10  row: 2  col: 2"), [self.SHEET])

    def test_sheets_are_numbered_by_the_cells_before_them(self):
        ranges = ("0-3", "9-12", "7", "0-3")
        text = "\n".join(f"file({r}): a.bmp w: 9 h: 9 row: 2 col: {1 if r == '7' else 2}" for r in ranges)
        self.assertEqual([sheet["start"] for sheet in qa_sweep.parse_sheets(text)], [0, 4, 8, 10])


class PlanTests(unittest.TestCase):
    def test_chapters_ignore_survival_and_count_sections(self):
        text = "<stage> id: 0 #1-1\n<stage> id: 1\n<stage>\n id: 10\n<stage> id: 50"
        sections = qa_sweep.stage_sections(text)
        self.assertEqual(sections, [0, 1, 10, 50])
        self.assertEqual(qa_sweep.chapters(sections), {0: 2, 10: 1})

    def test_everyone_starts_at_the_beginning_and_later_starts_rotate(self):
        starts = list(qa_sweep.stage_starts([1, 2, 3], 0, [10, 20], [7, 8]))
        self.assertEqual([(cid, start) for cid, start, seeds in starts if seeds == [7, 8]], [(1, 0), (2, 0), (3, 0)])
        self.assertEqual([row for row in starts if row[1]], [(1, 10, [7]), (2, 20, [7]), (3, 10, [8])])
        self.assertEqual(list(qa_sweep.stage_starts([1], 0, [], [7])), [(1, 0, [7])])

    def test_plan_covers_every_character_in_every_step(self):
        cast = [1, 2, 52]
        with tempfile.TemporaryDirectory() as temp:
            tasks = qa_sweep.plan_tasks(options(temp), "vanilla", cast, [0, 1, 10, 50])
        by_step = {step: [t for t in tasks if t.step == step] for step in qa_sweep.STEPS}
        self.assertEqual(sorted(cid for t in by_step["anomaly"] for cid in t.characters), cast)
        self.assertEqual({(t.characters[0], t.commands[0][7]) for t in by_step["stage"]},
                         {(cid, start) for cid in cast for start in ("0", "10")})
        # Nobody helps here, so everyone plays every big stage once, and the seeds take turns.
        self.assertEqual([(t.characters, t.commands[0][7], t.commands[0][9]) for t in by_step["alone"]],
                         [((1,), "0,10", "1"), ((2,), "0,10", "2"), ((52,), "0,10", "1")])
        self.assertFalse(any("--assisted" in t.commands[0] for t in by_step["alone"]))
        self.assertEqual([t.characters for t in by_step["survival"]], [(52,)])
        self.assertEqual([t.name for t in by_step["repeat"]], ["vanilla.repeat-1", "vanilla.repeat-team"])
        self.assertEqual(len({t.name for t in tasks}), len(tasks))
        # The follow-up scripts read the first pass, so they must stay in one ordered task.
        self.assertEqual([Path(c[1]).name for c in by_step["sandbox"][0].commands],
                         ["qa_skills.cjs", "qa_confirm.cjs", "qa_geometry.cjs"])

    def test_partner_moves_of_ntsd_fail_on_their_own(self):
        with tempfile.TemporaryDirectory() as temp:
            tasks = {t.name: t for t in qa_sweep.plan_tasks(options(temp, steps=["sandbox"]), "ntsd", [2], [0])}
        self.assertEqual(set(tasks), {"ntsd.sandbox", "ntsd.partners"})
        self.assertEqual(len(tasks["ntsd.partners"].commands), 1)
        self.assertNotIn(tasks["ntsd.partners"].outputs[0], tasks["ntsd.sandbox"].outputs)

    def test_teams_play_alone_and_with_help(self):
        with tempfile.TemporaryDirectory() as temp:
            tasks = {t.name: t.commands[0] for t in qa_sweep.plan_tasks(
                options(temp, steps=["team", "repeat"]), "vanilla", [7, 8], [0, 1, 10, 20, 50])}
        team = "vanilla.team-7+8+2"
        self.assertEqual(set(tasks), {f"{team}-0", f"{team}-10", f"{team}-0-assisted",
                                      "vanilla.repeat-7", "vanilla.repeat-team"})
        for name, command in tasks.items():
            self.assertEqual("--assisted" in command, name in (f"{team}-0-assisted", "vanilla.repeat-7"), name)
            self.assertEqual("--allies" in command, "team" in name, name)
        alone = tasks[f"{team}-0"]
        self.assertEqual(alone[alone.index("--allies") + 1], "8,2")
        self.assertNotIn("--stop-after", alone)

    def test_every_edition_has_teams_of_two_to_four(self):
        self.assertEqual(set(qa_sweep.TEAMS), set(qa_sweep.EDITIONS))
        for edition, teams in qa_sweep.TEAMS.items():
            self.assertEqual({len(team) for team in teams}, {2, 3, 4}, edition)
            self.assertEqual(len({team[0] for team in teams}), len(teams), edition)

    def test_steps_can_be_limited(self):
        with tempfile.TemporaryDirectory() as temp:
            tasks = qa_sweep.plan_tasks(options(temp, steps=["anomaly"]), "ntsd", [2], [0])
        self.assertEqual({t.step for t in tasks}, {"anomaly"})


class RunTests(unittest.TestCase):
    def task(self, name, code, **changes):
        # `sys.executable` of a virtual environment on Windows only starts the interpreter. A timeout ends
        # that launcher, and the interpreter keeps the log open for a moment longer.
        return qa_sweep.Task(name, "vanilla", "stage", [[sys._base_executable, "-c", code]], **changes)

    def test_failures_do_not_stop_the_rest_and_workers_are_limited(self):
        lock = threading.Lock()
        active, peak = 0, 0

        def runner(task):
            nonlocal active, peak
            with lock:
                active += 1
                peak = max(peak, active)
            try:
                if task.name == "bad":
                    raise RuntimeError("boom")
                return {"name": task.name, "code": 0}
            finally:
                with lock:
                    active -= 1

        tasks = [self.task(name, "") for name in ("a", "bad", "b", "c")]
        results = {r["name"]: r for r in qa_sweep.run_all(tasks, 2, runner)}
        self.assertEqual({name: r["code"] for name, r in results.items()}, {"a": 0, "bad": -1, "b": 0, "c": 0})
        self.assertIn("boom", results["bad"]["reason"])
        self.assertLessEqual(peak, 2)

    def test_output_is_utf8_and_finished_tasks_are_resumed(self):
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            target = out / "row.jsonl"
            code = "import sys; sys.stdout.buffer.write('凯特\\n'.encode('utf-8'))"
            task = self.task("ok", code, outputs=[target], stdout=target)
            first = qa_sweep.run_task(task, out, 60)
            self.assertEqual(first["code"], 0)
            self.assertEqual(target.read_text(encoding="utf-8").strip(), "凯特")
            self.assertTrue(qa_sweep.run_task(task, out, 60)["resumed"])
            self.assertEqual(target.read_text(encoding="utf-8").strip(), "凯特")

    def test_failed_task_is_retried_without_stale_output(self):
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            target = out / "row.jsonl"
            task = self.task("bad", "print('partial'); raise SystemExit(3)", outputs=[target], stdout=target)
            for _ in range(2):
                self.assertEqual(qa_sweep.run_task(task, out, 60)["code"], 3)
                self.assertEqual(target.read_text(encoding="utf-8").split(), ["partial"])

    def test_timeout_is_recorded(self):
        with tempfile.TemporaryDirectory() as temp:
            result = qa_sweep.run_task(self.task("slow", "import time; time.sleep(30)"), Path(temp), 0.2)
        self.assertEqual((result["code"], result["reason"]), (-1, "timeout"))


class SummaryTests(unittest.TestCase):
    def write(self, path, rows):
        path.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")

    def summarize(self, out):
        tasks = [{"name": "vanilla.sandbox", "code": 0}]
        return qa_sweep.summarize_edition(out, "vanilla", [1, 2], {0: 2, 10: 1}, tasks)

    def test_findings_are_merged_across_sandbox_and_stage(self):
        stone = {"id": 150, "frame": 100, "type": 2, "objects": 2, "ticks": 50, "shadowTicks": 40,
                 "longest": 30, "firstTick": 4, "origins": {"spawn:313:172": 2}}
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            case = {"edition": "vanilla", "character": 1, "index": 0, "case_id": "c", "seed": 1, "held": 1}
            corpse = {"team": 5, "hp": 0, "join": 0, "reserve": 0, "frame": 240}
            totals = {"runs": 4, "verified": 1, "peak": 9}
            self.write(out / "vanilla.anomaly-0.jsonl", [
                {**case, "report": audit(missing=[stone])},
                {**case, "trap": "unreachable"},
                {**case, "diverged": [{}, {}]},
                {"edition": "vanilla", "summary": {"1": totals}},
            ])
            self.write(out / "vanilla.stage-2-0.stage.jsonl", [
                {"edition": "vanilla", "sections": {}},
                stage_row(2, 0, 1, audit=audit(peak=77, missing=[{**stone, "longest": 60}])),
                stage_row(2, 0, 2, status="stalled", events=[], completed=[],
                          enemySample=[{"id": 30, "hp": 5, "frame": 7}],
                          audit=audit(cast=[{**corpse, "id": 33, "join": 100}, {**corpse, "id": 34},
                                            {**corpse, "id": 35, "join": 100, "team": 1}])),
            ])
            result = self.summarize(out)
            markdown = qa_sweep.render_markdown(
                {"tasks": [{"name": "t", "code": 1, "reason": "x|y"}], "editions": {"vanilla": result},
                 "data": {"vanilla": [{"issue": "unmapped-pic"}]}}, {"vanilla": {1: "Deep"}})
        finding, = result["findings"]
        self.assertEqual((finding["objects"], finding["longest"], finding["runs"]), (4, 60, 2))
        self.assertEqual(finding["characters"], [1, 2])
        self.assertEqual(result["peak"], {"sandbox": 9, "stage": 77})
        self.assertEqual(len(result["traps"]), 1)
        self.assertEqual(len(result["determinism"]["diverged"]), 1)
        self.assertEqual([run["seed"] for run in result["motionless"]], [2])
        self.assertEqual(result["motionless"][0]["enemies"], [{"id": 30, "hp": 5, "frame": 7}])
        self.assertEqual([enemy["id"] for enemy in result["motionless"][0]["fallen"]], [33])
        self.assertTrue(result["coverage"][1]["sandbox"])
        json.dumps(result)
        for text in ("Deep (1)", "spawn:313:172×4", "x\\|y", "unmapped-pic 1",
                     "30@7 hp5，33@240 倒地待加入"):
            self.assertIn(text, markdown)

    def test_findings_from_unconfirmed_poses_are_counted_apart(self):
        starts = {"seen": {"kind": "keys", "damage": 0}, "placed": {"kind": "posed", "reason": "pose"}}
        plan = {"cases": [{"case_id": name, "start": start} for name, start in starts.items()], "basic_cases": []}
        ghost = {"id": 9, "frame": 3, "type": 3, "objects": 1, "ticks": 4}
        run = {"edition": "vanilla", "character": 1, "index": 0, "seed": 1, "held": 1}
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            (out / "vanilla.matrix.json").write_text(json.dumps({"vanilla": plan}), encoding="utf-8")
            self.write(out / "vanilla.anomaly-0.jsonl", [
                *({**run, "case_id": name, "report": audit(frozen=[ghost])} for name in ("placed", "placed", "seen")),
                {**run, "case_id": "placed", "trap": "unreachable"},
            ])
            self.write(out / "vanilla.stage-1-0.stage.jsonl", [stage_row(1, 0, 1, audit=audit(frozen=[ghost]))])
            result = self.summarize(out)
        finding, = result["findings"]
        self.assertEqual((finding["runs"], finding["posed"]), (4, 2))
        self.assertEqual(finding["sources"][0]["case_id"], "seen", "a match gets to this one")
        self.assertIn("执行中断 1 局，其中摆位 1 局",
                      qa_sweep.render_markdown({"tasks": [], "editions": {"vanilla": result}}, {}))

    def test_moves_are_shown_by_how_they_start(self):
        row = {"cases": 3, "runs": 15, "errors": {}, "damaged": 2, "candidates": 1, "five_hits": 1, "lifted": [],
               "partner_hits": 0, "unconfirmed": [], "invalid": 0}
        lines = qa_sweep.render_skills({
            "skills": 4, "basic": 1, "starts": {"keys": row, "posed": {**row, "cases": 2, "errors": {"trap": 7}}},
            "reasons": {"form": 2}, "only_placed_damage": ["x"]})
        text = "\n".join(lines)
        for part in ("| 按键走得到 | 3 | 15 | 0 |", "| 摆位，未确认可达 | 2 | 15 | 7 |", "没见过这个变身 2 例",
                     "没伤到人的 1 例"):
            self.assertIn(part, text)

    def test_stuck_runs_say_what_they_wait_for(self):
        def describe(**row):
            return qa_sweep.describe_enemies(qa_sweep.stage_outcome(
                stage_row(1, 0, 1, status="stalled", playerBound=2000, arenaWidth=1500, **row), 1))

        player = {"x": 700, "frame": 319}
        beam = {"id": 55, "hp": 0, "maxHp": 0, "frame": 341}
        self.assertEqual(describe(go=True, player=player, enemySample=[]),
                         "已清完，玩家没走出右边（x 700，边界 1500，帧 319）")
        self.assertEqual(describe(go=False, player=player, enemySample=[{**beam, "x": 1600}, {**beam, "x": 90}]),
                         "55@341 hp0 在场外 x 1600，55@341 hp0")
        self.assertEqual(describe(go=False, player=player, enemySample=[]), "无")

    def test_repeated_stage_ignores_wall_clock_only(self):
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            self.write(out / "vanilla.stage-1-0.stage.jsonl", [stage_row(1, 0, 1), stage_row(1, 0, 2)])
            self.write(out / "vanilla.repeat-1.stage.jsonl", [stage_row(1, 0, 1, ms=99), stage_row(1, 0, 2, ticks=91)])
            result = self.summarize(out)
        self.assertEqual(result["determinism"]["stage"], 2)
        self.assertEqual(result["determinism"]["diverged"], [{"character": 1, "start": 0, "seed": 2}])
        self.assertEqual(result["stage_runs"], 2)

    def test_repeated_stage_ignores_leftovers_of_earlier_matches_only(self):
        def row(seed, state, live, repeated=False):
            hashes = {"hash": f"{state}-{'repeat' if repeated else 'first'}", "liveHash": live}
            return stage_row(1, 0, seed, audit=audit(**hashes))

        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            self.write(out / "vanilla.stage-1-0.stage.jsonl", [row(1, "a", "same"), row(2, "b", "one")])
            self.write(out / "vanilla.repeat-1.stage.jsonl", [row(1, "a", "same", True), row(2, "b", "two", True)])
            result = self.summarize(out)
        self.assertEqual(result["determinism"]["stage"], 2)
        self.assertEqual(result["determinism"]["diverged"], [{"character": 1, "start": 0, "seed": 2}])

    def test_runs_without_help_are_summarized_apart(self):
        turning = {"id": 12, "frame": 311, "type": 0, "state": 15, "objects": 1, "ticks": 4200, "shadowTicks": 4200,
                   "longest": 6199, "firstTick": 5000, "origins": {"frame:320": 1}}
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            self.write(out / "vanilla.stage-1-0.stage.jsonl", [stage_row(1, 0, 1, assisted=True)])
            self.write(out / "vanilla.alone-1.stage.jsonl", [
                stage_row(1, 0, 1, status="defeat", assisted=False),
                stage_row(1, 10, 1, status="stalled", assisted=False, audit=audit(looping=[turning]),
                          enemySample=[{"id": 12, "hp": 5, "frame": 320}])])
            self.write(out / "vanilla.repeat-1.stage.jsonl", [stage_row(1, 0, 1, assisted=True)])
            result = self.summarize(out)
            markdown = qa_sweep.render_markdown({"tasks": [], "editions": {"vanilla": result}}, {})
        self.assertEqual((result["stage_runs"], len(result["alone"])), (1, 2))
        self.assertEqual(len(result["coverage"][1]["stages"]), 1)
        self.assertEqual((result["determinism"]["stage"], result["determinism"]["diverged"]), (1, []))
        finding, = result["findings"]
        self.assertEqual((finding["kind"], finding["detail"], finding["longest"]), ("looping", 15, 6199))
        self.assertEqual(finding["sources"], [{"character": 1, "start": 10, "seed": 1, "assisted": False}])
        for text in ("不回血闯关 2 局，共通过 2 小关：defeat 1，stalled 1。", "| 不回血也停住的角色 |", "12@320 hp5"):
            self.assertIn(text, markdown)

    def test_teams_are_summarized_apart_from_the_characters(self):
        carried = section_end(4, 10, down=400)
        fused = member(1, None, fused=True)
        board = {"tick": 80, "stage": 4, "cleared": True, "rows": [member(0, 1), fused]}
        lost = {"tick": 90, "stage": 10, "cleared": False, "rows": [member(0, 1, hp=0), member(1, 2, hp=0)]}
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            self.write(out / "vanilla.stage-1-0.stage.jsonl", [stage_row(1, 0, 1)])
            rows = [
                team_row(1, [2], 1, status="defeat", completed=[3, 4], boards=[board, lost], heldBoard=44,
                         events=[section_end(3, 4, standing=0, exit=70), carried]),
                team_row(1, [2], 2, status="stalled", go=True, playerBound=0, arenaWidth=900,
                         player={"x": 850, "frame": 0}, team=[member(0, 1, x=850), member(1, 2, x=300, frame=7)],
                         audit=audit(cast=[{"slot": 0, "id": 1, "team": 1, "hp": 0},
                                           {"slot": 11, "id": 2, "team": 1, "hp": 9, "join": 0, "reserve": 0},
                                           {"slot": 30, "id": 7, "team": 1, "hp": 8, "join": 0, "reserve": 0},
                                           {"slot": 31, "id": 5, "team": 5, "hp": 7, "join": 0, "reserve": 0}])),
            ]
            self.write(out / "vanilla.team-1+2-0.stage.jsonl", rows)
            self.write(out / "vanilla.repeat-team.stage.jsonl", [{**rows[1], "ticks": 91}])
            result = self.summarize(out)
            markdown = qa_sweep.render_markdown({"tasks": [], "editions": {"vanilla": result}},
                                                {"vanilla": {1: "Deep", 2: "John"}})
        self.assertEqual((result["stage_runs"], len(result["coverage"][1]["stages"])), (1, 1))
        self.assertEqual(result["determinism"]["diverged"], [{"character": 1, "start": 0, "seed": 2, "allies": [2]}])
        first, second = result["teams"]
        self.assertEqual((first["carried"], first["alone"], first["lost_allies"], first["exit"], first["chapters"],
                          first["boards"], first["board_problems"]), (1, 400, 1, 70, 1, 2, []))
        self.assertEqual(second["status"], "stalled")
        for text in ("| Deep (1) + John (2) | 0 | 否 | 2 | 2 1 | 1 0 | 1 | 400 | 1 | 70 | 44 | defeat×1 stalled×1 |",
                     "| 电脑 2 hp9，途中加入 1 人 | 已清完，没走出右边（出口 800）：电脑 2（x 300，帧 7） |"):
            self.assertIn(text, markdown)

    def test_score_boards_are_checked(self):
        def problems(status, rows=None, cleared=True, **row):
            boards = [] if rows is None else [{"tick": 1, "stage": 4, "cleared": cleared, "rows": rows}]
            return qa_sweep.board_problems(team_row(1, [2], status=status, boards=boards, **row))

        good = [member(0, 1), member(1, 2, lost=-3, mp=-9)]
        chapter = {"events": [section_end(4, 10)]}
        self.assertEqual(problems("stalled", good, **chapter), [])
        self.assertEqual(problems("cleared", good, stage=4), [])
        self.assertEqual(problems("defeat", good, cleared=False), [])
        self.assertEqual(problems("stalled", **chapter), ["4 小节后没有战绩榜"])
        self.assertEqual(problems("cleared", stage=4), ["4 小节后没有战绩榜"])
        self.assertEqual(problems("defeat", good, **chapter), ["战败后没有战绩榜"])
        self.assertEqual(problems("stalled", [member(0, 1), member(1, None)]), ["4 小节后 1 号座位没有成绩"])
        odd, = problems("stalled", [member(0, 1, attack=-1), member(1, 2)])
        self.assertIn("4 小节后 0 号座位数值异常", odd)

    def test_truncated_line_is_skipped(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "rows.jsonl"
            path.write_text('{"a": 1}\n{"a": ', encoding="utf-8")
            self.assertEqual(list(qa_sweep.read_rows(path)), [{"a": 1}])
        self.assertEqual(list(qa_sweep.read_rows(path)), [])


class OptionTests(unittest.TestCase):
    def test_linked_assets_resolve_to_the_real_build(self):
        with tempfile.TemporaryDirectory() as temp:
            real, link = Path(temp) / "real", Path(temp) / "link"
            (real / "manifests").mkdir(parents=True)
            link.mkdir()
            try:
                (link / "manifests").symlink_to(real / "manifests", target_is_directory=True)
            except OSError:
                self.skipTest("symbolic links are not available")
            parsed = qa_sweep.read_options([str(link), str(Path(temp) / "out"), "--editions", "ntsd,vanilla"])
            self.assertEqual(parsed.dist, real.resolve())
            self.assertEqual(parsed.editions, ["ntsd", "vanilla"])

    def test_results_of_an_unchecked_matrix_are_not_mixed_with_checked_ones(self):
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            matrix = out / "ver1.matrix.json"
            matrix.write_text('{"ver1": {"cases": [{"case_id": "a"}]}}', encoding="utf-8")
            chosen = Namespace(output=out, dist=out, reached=None)
            qa_sweep.write_matrix(chosen, "ver1", {})
            chosen.reached = out
            with self.assertRaises(SystemExit):
                qa_sweep.write_matrix(chosen, "ver1", {})
            matrix.write_text('{"ver1": {"cases": [{"case_id": "a", "start": {"kind": "keys"}}]}}', encoding="utf-8")
            qa_sweep.write_matrix(chosen, "ver1", {})

    def test_character_filter_keeps_roster_order(self):
        manifest = {"characters": [{"id": 9}, {"id": 1}, {"id": 5}]}
        self.assertEqual(qa_sweep.select_characters(manifest, None), [9, 1, 5])
        self.assertEqual(qa_sweep.select_characters(manifest, [1, 9, 77]), [9, 1])


if __name__ == "__main__":
    unittest.main()
