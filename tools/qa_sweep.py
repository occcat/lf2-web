"""Sweep every character of every edition through the headless QA tools and summarize the findings.

Example: python tools/qa_sweep.py dist runs/sweep --editions vanilla,ver3 --jobs 4
"""
import argparse
from collections import Counter, defaultdict
from concurrent.futures import FIRST_COMPLETED, ThreadPoolExecutor, wait
from dataclasses import dataclass, field
import json
import os
from pathlib import Path
import re
import struct
import subprocess
import sys
import time

from console import use_utf8_output
from move_guide import parse_frames, read_asset, read_unpacked, repair_move_frames
from qa_moves import EDITIONS, OBJECT, build_edition
from qa_reach import KINDS, REASONS, annotate, is_posed, read_reached
from qa_report import write_report


TOOLS = Path(__file__).resolve().parent
STEPS = ("data", "sandbox", "anomaly", "stage", "alone", "team", "campaign", "survival", "repeat", "extras")
SURVIVAL_START = 50
ENEMY_TEAM = 5
# Stage results that ended without reaching a goal or losing the fighter.
STUCK = ("tick-budget", "stalled")
# Fighters that usually survive long enough to show the later sections and the ending.
CAMPAIGN_FIGHTERS = {
    "vanilla": (52, 51), "ver1": (51, 60), "ver2": (52, 60), "ver3": (52, 60), "ntsd": (50, 9),
}
# A player and the computers on their side: one friend, two who can fuse, fighters who transform or
# clone themselves, a weak player who falls before strong friends do, and a strong one with weak friends.
TEAMS = {
    "vanilla": ((11, 1), (7, 8, 2), (10, 6, 5, 4), (30, 52, 51, 50), (52, 30, 31)),
    "ver1": ((7, 1), (3, 8, 2), (10, 6, 5, 4), (30, 51, 60, 55), (51, 30, 31)),
    "ver2": ((7, 52), (3, 8, 2), (10, 6, 5, 4), (30, 51, 60, 55), (52, 30, 31)),
    "ver3": ((7, 52), (3, 8, 2), (10, 6, 5, 4), (30, 51, 60, 55), (52, 30, 31)),
    "ntsd": ((2, 11), (16, 1, 3), (7, 14, 12, 5), (30, 50, 9, 38), (50, 30, 31)),
}
# Out of reach within the budget of a run, even for somebody who is healed all the time.
SCORE_LIMIT = 100_000_000
SHEET = re.compile(r"(?<!\S)file\S*\s+(\S+)\s+w:\s*(\d+)\s+h:\s*(\d+)\s+row:\s*(\d+)\s+col:\s*(\d+)")
STAGE_ID = re.compile(r"<stage>\s*id:\s*(\d+)")
STAGE_SPAWN = re.compile(r"\bid:\s*(\d+)[^\n]*?\bact:\s*(\d+)")
FIGHTER, LIGHT, HEAVY, ATTACK, THROWN, CRIMINAL, DRINK = range(7)
ITEM_TYPES = (LIGHT, HEAVY, THROWN, DRINK)
FINDING_KINDS = ("missing", "unmapped", "parked", "frozen", "looping", "values")


# --- Static data check -------------------------------------------------------------------------

def frame_references(frame, kind):
    """Yield (field, target frame) for every jump the engine takes without checking its target.

    Fighter inputs are left out because the engine refuses undefined ones, and qa_confirm.cjs covers them.
    On attack objects hit_a, hit_j and hit_Fa are a drain, a depth speed and a chase mode, not frames.
    """
    yield "next", frame.get("next", 0)
    if kind == ATTACK:
        yield "hit_d", frame.get("hit_d", 0)
    if kind != FIGHTER:
        return
    for catch in frame.get("cpoint", []):
        if catch.get("kind") == 1:
            for name in ("aaction", "jaction", "taction"):
                yield f"cpoint.{name}", catch.get(name, 0)
    for hit in frame.get("itr", []):
        if hit.get("kind") in (1, 3):
            yield "itr.catchingact", hit.get("catchingact", 0)


def dangling(value, frames):
    """Return the undefined target of a jump, or None for sentinels and valid frames."""
    target = abs(value)
    if target in (0, 999) or target >= 400 or target in frames:
        return None
    return target


def sheet_for(sheets, pic):
    for sheet in sheets:
        if sheet["start"] <= pic < sheet["start"] + sheet["row"] * sheet["col"]:
            return sheet
    return None


def check_stages(text, objects):
    """Report stage entries that put a fighter or a criminal straight into an undefined frame.

    Weapons are left out: they drop from the sky in a frame of their own and ignore `act`.
    """
    for section in text.split("<stage>")[1:]:
        if not (number := STAGE_ID.match("<stage>" + section)):
            continue
        for phase, body in enumerate(section.split("<phase>")[1:]):
            for spawn in STAGE_SPAWN.finditer(body):
                oid, action = map(int, spawn.groups())
                obj = objects.get(oid)
                if obj and obj["type"] in (FIGHTER, CRIMINAL) and action not in obj["frames"]:
                    yield {"id": oid, "type": obj["type"], "file": obj["file"], "issue": "undefined-stage-spawn",
                           "stage": int(number[1]), "phase": phase, "field": "act", "target_id": oid, "target": action}


def bitmap_size(raw):
    if len(raw) < 26 or raw[:2] != b"BM":
        return None
    width, height = struct.unpack_from("<ii", raw, 18)
    return width, abs(height)


def parse_sheets(text):
    """Number each sheet by the cells before it. Like the game, ignore the range in `file(0-69):`."""
    sheets, start = [], 0
    for path, *numbers in SHEET.findall(text):
        w, h, row, col = map(int, numbers)
        sheets.append({"start": start, "path": path.replace("\\", "/").lower(), "w": w, "h": h, "row": row, "col": col})
        start += row * col
    return sheets


def check_object(oid, obj, objects):
    """List every frame that points at undefined data. `objects` maps ids to parsed files."""
    frames, sheets = obj["frames"], obj["sheets"]
    for fid, frame in sorted(frames.items()):
        where = {"id": oid, "type": obj["type"], "file": obj["file"], "frame": fid}
        for name, value in frame_references(frame, obj["type"]):
            if (target := dangling(value, frames)) is not None:
                yield {**where, "issue": "undefined-frame", "field": name, "target_id": oid, "target": target}
        for spawn in frame.get("opoint", []):
            child = objects.get(spawn.get("oid", 0))
            if spawn.get("kind", 0) <= 0 or spawn.get("oid", 0) <= 0:
                continue
            action = spawn.get("action", 0)
            if child is None:
                yield {**where, "issue": "unknown-object", "field": "opoint.oid", "target": spawn["oid"]}
            elif action not in child["frames"]:
                yield {**where, "issue": "undefined-spawn", "field": "opoint.action",
                       "target_id": spawn["oid"], "target": action}
        pic = frame.get("pic", 0)
        if pic != 999 and sheet_for(sheets, pic) is None:
            yield {**where, "issue": "unmapped-pic", "field": "pic", "target": pic}


def check_sheet(oid, obj, sheet, size):
    """Report a sheet whose bitmap is absent or too small for the cells that frames really use."""
    where = {"id": oid, "type": obj["type"], "file": obj["file"], "sheet": sheet["path"]}
    if size is None:
        yield {**where, "issue": "missing-bitmap"}
        return
    used = {frame["pic"] - sheet["start"] for frame in obj["frames"].values()
            if sheet_for(obj["sheets"], frame.get("pic", 0)) is sheet and "pic" in frame}
    outside = sorted(cell + sheet["start"] for cell in used
                     if (cell % sheet["row"]) * (sheet["w"] + 1) + sheet["w"] > size[0]
                     or (cell // sheet["row"]) * (sheet["h"] + 1) + sheet["h"] > size[1])
    if outside:
        yield {**where, "issue": "cell-outside-bitmap", "bitmap": list(size), "pics": outside}


def check_data(root, edition, manifest):
    """Static companion of the runtime audit: every dangling reference in the edition's files."""
    files, family = manifest["files"], manifest["family"]
    objects = {}
    text = read_asset(files, root, "data/data.txt", family).partition("<object_end>")[0]
    for number, ftype, path in OBJECT.findall(text):
        body = read_asset(files, root, path, family)
        frames = parse_frames(body)
        if int(ftype) == FIGHTER:
            repair_move_frames(family, int(number), frames, kate_bandit=edition in ("ver2", "ver3"))
        objects[int(number)] = {"type": int(ftype), "file": path.replace("\\", "/"), "frames": frames,
                                "sheets": parse_sheets(body.partition("<bmp_end>")[0])}
    issues = []
    sizes = {}
    for oid, obj in objects.items():
        issues.extend(check_object(oid, obj, objects))
        for sheet in obj["sheets"]:
            path = sheet["path"]
            if path not in sizes:
                entry = files.get(path)
                sizes[path] = bitmap_size(read_unpacked(root, entry["url"])) if entry else None
            issues.extend(check_sheet(oid, obj, sheet, sizes[path]))
    issues.extend(check_stages(read_asset(files, root, "data/stage.dat", family), objects))
    return issues


# --- Planning ----------------------------------------------------------------------------------

@dataclass
class Task:
    """Commands that run in order in one worker. A failing command ends its own task only."""
    name: str
    edition: str
    step: str
    commands: list
    outputs: list = field(default_factory=list)
    characters: tuple = ()
    stdout: Path | None = None


def stage_sections(text):
    return sorted({int(number) for number in STAGE_ID.findall(text)})


def chapters(sections):
    """Group section ids into big stages: {first section: number of sections}."""
    groups = Counter(section // 10 for section in sections if section // 10 != SURVIVAL_START // 10)
    return {min(s for s in sections if s // 10 == big): count for big, count in sorted(groups.items())}


def chunks(items, count):
    """Split items into at most `count` interleaved, non-empty groups."""
    count = max(1, min(count, len(items)))
    return [items[i::count] for i in range(count)]


def stage_starts(characters, first, others, seeds):
    """List (character, start, seeds). Everyone attempts the first big stage with every seed.

    The later ones, where full object pools make each tick far slower, rotate through the roster
    with one seed per character, and the seeds rotate too.
    """
    for i, cid in enumerate(characters):
        yield cid, first, seeds
        if others:
            lap, place = divmod(i, len(others))
            yield cid, others[place], [seeds[lap % len(seeds)]]


def numbers(values):
    return ",".join(map(str, values))


def plan_tasks(options, edition, characters, sections):
    """Build the independent tasks of one edition. Everything is written below `options.output`."""
    out = options.output
    matrix = out / f"{edition}.matrix.json"
    big = chapters(sections)
    first, *others = big
    node = ["node"]
    tasks = []

    def add(step, name, commands, outputs, chars=(), stdout=None):
        if step in options.steps:
            tasks.append(Task(f"{edition}.{name}", edition, step, commands, outputs, tuple(chars), stdout))

    base = out / edition
    first_pass, confirm, extra = (Path(f"{base}{suffix}") for suffix in (".jsonl", ".confirm.jsonl", ".extra.jsonl"))
    sandbox = [
        [*node, TOOLS / "qa_skills.cjs", matrix, edition, first_pass],
        [*node, TOOLS / "qa_confirm.cjs", matrix, edition, first_pass, confirm],
        [*node, TOOLS / "qa_geometry.cjs", matrix, edition, first_pass, extra],
    ]
    outputs = [first_pass, confirm, extra]
    add("sandbox", "sandbox", sandbox, outputs, characters)
    if edition == "ntsd":
        # On its own, because a move that hurts more than expected fails it and must not hide the rest.
        partners = out / "ntsd.partners.jsonl"
        add("sandbox", "partners", [[*node, TOOLS / "qa_partners.cjs", matrix, partners]], [partners])

    for number, group in enumerate(chunks(characters, options.shards)):
        target = out / f"{edition}.anomaly-{number}.jsonl"
        add("anomaly", f"anomaly-{number}", [[
            *node, TOOLS / "qa_anomaly.cjs", matrix, edition, target, "--characters", numbers(group),
            "--seeds", numbers(options.sandbox_seeds), "--verify", str(options.verify),
        ]], [target], group)

    def stage_task(step, name, cid, start, seeds, budget, *flags, assisted=True):
        target = out / f"{edition}.{name}.stage.jsonl"
        command = [*node, TOOLS / "qa_stage.cjs", "--edition", edition, "--fighters", str(cid),
                   "--start", str(start), "--seeds", numbers(seeds), "--budget", str(budget),
                   *(["--assisted"] if assisted else []), "--audit", *map(str, flags)]
        add(step, name, [command], [target], [cid], target)

    stall = ("--stall", options.stall)
    for cid, start, seeds in stage_starts(characters, first, others, options.seeds):
        stage_task("stage", f"stage-{cid}-{start}", cid, start, seeds, options.budget,
                   "--stop-after", big[start], *stall)
    # The closest to a real match. Healing keeps fights going that nobody would win, and what stands
    # still among those is hard to tell from what is broken.
    for i, cid in enumerate(characters):
        stage_task("alone", f"alone-{cid}", cid, numbers(big), [options.seeds[i % len(options.seeds)]],
                   options.budget, *stall, assisted=False)
    # Without help, so that the player can fall and leave the rest to the computers.
    teams = [team for team in TEAMS.get(edition, ()) if team[0] in characters]
    for place, (cid, *allies) in enumerate(teams):
        name = "+".join(map(str, (cid, *allies)))
        # Computers and the friends they make on the way fight slowly once the player has fallen.
        flags = ("--allies", numbers(allies), "--stall", 2 * options.stall)
        stage_task("team", f"team-{name}-{first}", cid, first, options.seeds, options.campaign_budget, *flags,
                   assisted=False)
        if others:
            start = others[place % len(others)]
            stage_task("team", f"team-{name}-{start}", cid, start, options.seeds, options.campaign_budget, *flags,
                       assisted=False)
        # The player never falls here, so the computers have to come back in every section.
        stage_task("team", f"team-{name}-{first}-assisted", cid, first, options.seeds[:1],
                   options.campaign_budget, *flags)
    strong = [cid for cid in CAMPAIGN_FIGHTERS.get(edition, ()) if cid in characters]
    for cid in strong:
        stage_task("campaign", f"campaign-{cid}", cid, first, options.seeds[:1], options.campaign_budget, *stall)
    if SURVIVAL_START in sections:
        for cid in strong[:1]:
            stage_task("survival", f"survival-{cid}", cid, SURVIVAL_START, options.seeds[:1],
                       options.campaign_budget, "--difficulty", 2, "--wave-goal", options.wave_goal)
    # The same match in a second process must end in the same state, wherever it is in the batch.
    for cid in characters[::max(1, len(characters) // max(1, options.repeats))][:options.repeats]:
        stage_task("repeat", f"repeat-{cid}", cid, first, options.seeds[-1:], options.budget,
                   "--stop-after", big[first], *stall)
    for cid, *allies in teams[:1] if options.repeats else ():
        stage_task("repeat", "repeat-team", cid, first, options.seeds[-1:], options.campaign_budget,
                   "--allies", numbers(allies), "--stall", 2 * options.stall, assisted=False)
    if edition == "ver3" and "extras" in options.steps:
        target = out / "ver3.music.jsonl"
        add("extras", "music", [[*node, TOOLS / "qa_stage_music.cjs"]], [target], stdout=target)
    return tasks


# --- Running -----------------------------------------------------------------------------------

def run_task(task, output, timeout):
    """Run one task. The marker file is written last, so an interrupted task is repeated on resume."""
    marker = output / "tasks" / f"{task.name}.json"
    marker.parent.mkdir(parents=True, exist_ok=True)
    if marker.is_file():
        previous = json.loads(marker.read_text(encoding="utf-8"))
        if previous["code"] == 0:
            return {**previous, "resumed": True}
    for path in task.outputs:
        path.unlink(missing_ok=True)
    started = time.monotonic()
    code, reason = 0, ""
    with (marker.parent / f"{task.name}.log").open("w", encoding="utf-8") as log:
        for command in task.commands:
            log.write("+ " + " ".join(map(str, command)) + "\n")
            log.flush()
            stdout = task.stdout.open("a", encoding="utf-8") if task.stdout else log
            try:
                code = subprocess.run(list(map(str, command)), stdout=stdout, stderr=log,
                                      timeout=timeout, check=False).returncode
            except subprocess.TimeoutExpired:
                code, reason = -1, "timeout"
            except OSError as error:
                code, reason = -1, str(error)
            finally:
                if task.stdout:
                    stdout.close()
            if code:
                break
    result = {"name": task.name, "edition": task.edition, "step": task.step, "code": code, "reason": reason,
              "characters": list(task.characters), "seconds": round(time.monotonic() - started, 1)}
    marker.write_text(json.dumps(result, ensure_ascii=False), encoding="utf-8")
    return result


def run_all(tasks, jobs, runner, report=lambda *_: None):
    """Run every task with at most `jobs` workers. One failure never stops the others."""
    results = []
    with ThreadPoolExecutor(max_workers=jobs) as pool:
        pending = {pool.submit(runner, task): task for task in tasks}
        while pending:
            done, _ = wait(pending, return_when=FIRST_COMPLETED)
            for future in done:
                task = pending.pop(future)
                try:
                    result = future.result()
                except Exception as error:  # noqa: BLE001 - the sweep must outlive a broken task
                    result = {"name": task.name, "edition": task.edition, "step": task.step, "code": -1,
                              "reason": repr(error), "characters": list(task.characters), "seconds": 0}
                results.append(result)
                report(result, len(results), len(tasks))
    return results


# --- Summary -----------------------------------------------------------------------------------

def read_rows(path):
    """Read JSON lines, tolerating a last line cut short by a timeout."""
    if not path.is_file():
        return
    with path.open(encoding="utf-8") as stream:
        for line in stream:
            try:
                yield json.loads(line)
            except json.JSONDecodeError:
                continue


def merge_finding(table, kind, item, source):
    """Fold one audit entry into a table keyed by kind, object and frame (or field)."""
    key = (kind, item["id"], item.get("frame", item.get("field")))
    entry = table.setdefault(key, {
        "kind": kind, "id": item["id"], "frame": item.get("frame"), "field": item.get("field"),
        "type": item.get("type"), "detail": item.get("pic", item.get("state", item.get("extreme"))),
        "objects": 0, "ticks": 0, "shadowTicks": 0, "longest": 0, "runs": 0, "posed": 0,
        "origins": Counter(), "sources": [], "characters": set(),
    })
    for name in ("objects", "ticks", "shadowTicks"):
        entry[name] += item.get(name, 0)
    entry["longest"] = max(entry["longest"], item.get("longest", item.get("ticks", 0)))
    if kind == "values" and abs(item["extreme"]) > abs(entry["detail"]):
        entry["detail"] = item["extreme"]
    entry["runs"] += 1
    entry["posed"] += source.get("posed", False)
    entry["origins"].update(item.get("origins", {}))
    entry["characters"].add(source["character"])
    # A start that a match gets to is the better example.
    entry["sources"] = sorted([*entry["sources"], source], key=lambda s: s.get("posed", False))[:5]


def collect_report(table, report, source):
    for kind in FINDING_KINDS:
        for item in report.get(kind, []):
            merge_finding(table, kind, item, source)


def stage_outcome(row, goal):
    """Condense one stage run. `goal` is the number of sections that were asked for."""
    events = row["events"]
    stuck = row["status"] in STUCK
    longest = 0
    previous = 0
    for tick in [event["tick"] for event in events] + [row["ticks"]]:
        longest = max(longest, tick - previous)
        previous = tick
    return {
        "character": row["character"]["id"], "seed": row["seed"], "start": row["start"],
        "status": row["status"], "ticks": row["ticks"], "stage": row.get("stage"), "phase": row.get("phase"),
        "transitions": len(events), "sections": len(row["completed"]), "goal": goal,
        "longest_phase": longest, "motionless": not events and row["ticks"] > 0,
        "peak": row.get("audit", {}).get("peak"), "live": row.get("audit", {}).get("live"),
        "enemies": row.get("enemySample", []) if stuck else [],
        # Enemies without hp keep the phase open while they can still be recruited or refilled.
        "fallen": [f for f in row.get("audit", {}).get("cast", []) if stuck and f["team"] == ENEMY_TEAM
                   and f["hp"] <= 0 and (f["join"] > 0 or f["reserve"] >= 2)],
        # The way out is open, but the player has not walked past the right bound.
        "waiting": row.get("player") if stuck and row.get("go") else None,
        # Some bounds of Kate's third edition lie beyond the background, where nobody can get.
        "bound": min(row["playerBound"], row["arenaWidth"]) if "playerBound" in row else None,
    }


def board_problems(row):
    """List what is wrong with the score boards of one run with computers."""
    boards, problems = row["boards"], []
    for board in boards:
        for fighter in board["rows"]:
            place = f"{board['stage']} 小节后 {fighter['seat']} 号座位"
            if fighter["id"] is None:
                # Whoever is part of a fused fighter has no line of their own, as in the original.
                if not fighter["fused"]:
                    problems.append(f"{place}没有成绩")
                continue
            scores = {name: fighter[name] for name in ("kills", "attack", "lost", "mp", "picked")}
            # Moves that give HP or MP back can bring those two below zero.
            if min(scores["kills"], scores["attack"], scores["picked"]) < 0 or \
                    max(map(abs, scores.values())) > SCORE_LIMIT:
                problems.append(f"{place}数值异常 {scores}")
    chapters_left = [event["fromStage"] for event in row["events"]
                     if event["fromStage"] // 10 != event["stage"] // 10]
    if row["status"] == "cleared":
        chapters_left.append(row["stage"])
    shown = [board["stage"] for board in boards if board["cleared"]]
    if missing := [stage for stage in chapters_left if stage not in shown]:
        problems.append(f"{numbers(missing)} 小节后没有战绩榜")
    if row["status"] == "defeat" and (not boards or boards[-1]["cleared"]):
        problems.append("战败后没有战绩榜")
    return problems


def team_outcome(row):
    """Condense one run with computers. A section counts as carried if it ended without the player."""
    if not row.get("team"):
        return {"carried": 0, "alone": 0, "lost_allies": 0, "exit": 0, "chapters": 0, "boards": 0,
                "board_problems": [], "down": 0, "exit_at": 0, "held": 0, "team": [], "standing": []}
    ends = [event for event in row["events"] if event["fromStage"] != event["stage"]]
    carried = [event["down"] for event in ends if event["down"]]
    seats = {fighter["slot"]: fighter["seat"] for fighter in row["team"]}
    standing = [{"id": fighter["id"], "seat": seats.get(fighter["slot"]), "hp": fighter["hp"]}
                for fighter in row.get("audit", {}).get("cast", [])
                if fighter["team"] != ENEMY_TEAM and fighter["hp"] > 0]
    return {
        "carried": len(carried), "alone": max(carried, default=0),
        "lost_allies": sum(event["standing"] < len(row["allies"]) for event in ends),
        "exit": max((event["exit"] for event in ends), default=0),
        "chapters": sum(board["cleared"] for board in row["boards"]), "boards": len(row["boards"]),
        "board_problems": board_problems(row), "down": row["down"], "exit_at": row["exitAt"],
        # Somebody who joins after everybody has fallen fights on behind the score board, and nothing but
        # their end, or F4, takes it away. The original does the same.
        "held": row["heldBoard"], "team": row["team"], "standing": standing,
    }


def comparable(row):
    """Drop what depends on the machine or on earlier matches, so that two runs of one match can be compared.

    `hash` covers what earlier matches left in empty object slots, `liveHash` does not.
    """
    kept = {name: value for name, value in row.items() if name != "ms"}
    if audit := row.get("audit"):
        kept["audit"] = {name: value for name, value in audit.items() if name != "hash"}
    return kept


def describe_enemies(run):
    """Name what keeps a stuck phase open: a player who has not left yet, or enemies that stand, then
    fallen ones waiting to be recruited.

    Kate's editions time their scenes with characters that come on with 0 hp.
    """
    bound = run.get("bound")
    if player := run.get("waiting"):
        inside = [f"{'电脑' if f['seat'] else '玩家'} {f['id']}（x {f['x']}，帧 {f['frame']}）"
                  for f in run.get("team", []) if f["id"] is not None and f["hp"] > 0 and f["x"] < run["exit_at"]]
        if inside:
            return f"已清完，没走出右边（出口 {run['exit_at']}）：" + "，".join(inside)
        return f"已清完，玩家没走出右边（x {player['x']}，边界 {bound}，帧 {player['frame']}）"

    def place(enemy):
        away = bound is not None and "x" in enemy and not 0 <= enemy["x"] <= bound
        return f" 在场外 x {enemy['x']}" if away else ""

    living = [f"{e['id']}@{e['frame']} hp{e['hp']}{place(e)}" for e in run["enemies"]
              if e["hp"] > 0 or e.get("maxHp") == 0]
    fallen = [f"{e['id']}@{e['frame']} 倒地待加入" for e in run["fallen"]]
    return "，".join(living + fallen) or "无"


def posed_cases(output, edition):
    """Map the cases of the move matrix to whether they start from a pose no key led to."""
    path = output / f"{edition}.matrix.json"
    if not path.is_file():
        return {}
    plan = json.loads(path.read_text(encoding="utf-8"))[edition]
    return {case["case_id"]: is_posed(case) for case in (*plan["cases"], *plan["basic_cases"])}


def summarize_edition(output, edition, characters, big, tasks):
    findings, coverage = {}, {cid: {"sandbox": False, "anomaly": 0, "stages": []} for cid in characters}
    stages, alone, teams, traps, diverged, peak = [], [], [], [], [], {"sandbox": 0, "stage": 0}
    sandbox_runs = verified = compared = 0
    posed = posed_cases(output, edition)

    for path in sorted(output.glob(f"{edition}.anomaly-*.jsonl")):
        for row in read_rows(path):
            if "summary" in row:
                for cid, total in row["summary"].items():
                    coverage[int(cid)]["anomaly"] += total["runs"]
                    sandbox_runs += total["runs"]
                    verified += total["verified"]
                    peak["sandbox"] = max(peak["sandbox"], total["peak"])
                continue
            source = {name: row[name] for name in ("character", "case_id", "seed", "held")}
            source["posed"] = posed.get(row["case_id"], True)
            if "trap" in row:
                traps.append({**source, "error": row["trap"]})
            elif "diverged" in row:
                diverged.append(source)
            elif "report" in row:
                collect_report(findings, row["report"], source)

    first_runs = {}
    # Repeated matches go last, once every match they are compared with is known.
    paths = output.glob(f"{edition}.*.stage.jsonl")
    for path in sorted(paths, key=lambda p: (".repeat-" in p.name, p.name)):
        repeated = ".repeat-" in path.name
        for row in read_rows(path):
            if "status" not in row:
                continue
            allies = row.get("allies", [])
            key = (row["character"]["id"], row["start"], row["seed"], *allies)
            if repeated:
                compared += key in first_runs
                if key in first_runs and first_runs[key] != comparable(row):
                    diverged.append({"character": key[0], "start": key[1], "seed": key[2],
                                     **({"allies": allies} if allies else {})})
                continue
            if ".stage-" in path.name or (allies and not row["assisted"]):
                first_runs[key] = comparable(row)
            by_itself = not allies and not row.get("assisted", True)
            source = {"character": key[0], "start": key[1], "seed": key[2], **({"allies": allies} if allies else {}),
                      **({"assisted": False} if by_itself else {})}
            if row["status"] == "trap":
                traps.append({**source, "error": row["error"]})
            goal = 1 if row["start"] == SURVIVAL_START else big.get(row["start"], 0)
            outcome = {**stage_outcome(row, goal), "run": path.name.split(".")[1].partition("-")[0]}
            if allies:
                teams.append({**outcome, "allies": allies, "assisted": row["assisted"], **team_outcome(row)})
            elif by_itself:
                alone.append(outcome)
            else:
                stages.append(outcome)
                coverage[key[0]]["stages"].append(outcome)
            if audit := row.get("audit"):
                peak["stage"] = max(peak["stage"], audit["peak"])
                collect_report(findings, audit, source)

    finished = {task["name"]: task["code"] == 0 for task in tasks}
    for entry in coverage.values():
        entry["sandbox"] = finished.get(f"{edition}.sandbox", False)
    ordered = sorted(findings.values(), key=lambda f: (FINDING_KINDS.index(f["kind"]), -f["ticks"]))
    return {
        "characters": len(characters), "sandbox_runs": sandbox_runs, "stage_runs": len(stages),
        "stage_status": Counter(run["status"] for run in stages), "peak": peak,
        "determinism": {"sandbox": verified, "stage": compared, "diverged": diverged},
        "motionless": [run for run in stages if run["motionless"]], "traps": traps, "stages": stages,
        "alone": alone, "teams": teams,
        "findings": [{**f, "characters": sorted(f["characters"])} for f in ordered],
        "coverage": coverage,
    }


def cell(value):
    return str(value).replace("|", "\\|").replace("\n", " ")


def table(header, rows):
    lines = ["| " + " | ".join(header) + " |", "| " + " | ".join("---" for _ in header) + " |"]
    lines += ["| " + " | ".join(map(cell, row)) + " |" for row in rows]
    return "\n".join(lines)


def statuses(runs):
    return "，".join(f"{k} {v}" for k, v in sorted(Counter(run["status"] for run in runs).items())) or "无"


def render_teams(runs, name):
    """Tables about the runs with computers on the side of the player."""
    groups = defaultdict(list)
    for run in runs:
        groups[(run["character"], *run["allies"]), run["start"], run["assisted"]].append(run)

    def label(team):
        return " + ".join(map(name, team))

    rows = [(label(team), start, "是" if assisted else "否", len(group),
             " ".join(str(run["sections"]) for run in group), " ".join(str(run["chapters"]) for run in group),
             sum(run["carried"] for run in group), max(run["alone"] for run in group),
             sum(run["lost_allies"] for run in group), max(run["exit"] for run in group),
             " ".join(str(run["held"]) for run in group if run["held"]) or 0,
             " ".join(f"{status}×{count}" for status, count in Counter(run["status"] for run in group).items()))
            for (team, start, assisted), group in groups.items()]
    lines = ["带电脑队友的闯关，第一名是玩家：", "", table(
        ("队伍", "起点", "辅助", "局数", "各局通过小关", "各局战绩榜（过关）", "玩家倒下后由同伴打完", "其中最久（帧）",
         "有电脑倒下的小关", "出口最久没走完（帧）", "战绩榜后面还在打（帧）", "结果"), rows), ""]
    def standing(run):
        seated = [f"{'电脑' if f['seat'] else '玩家'} {f['id']} hp{f['hp']}"
                  for f in run["standing"] if f["seat"] is not None]
        joined = len(run["standing"]) - len(seated)
        return "，".join(seated + ([f"途中加入 {joined} 人"] if joined else [])) or "无"

    if stuck := [run for run in runs if run["status"] in (*STUCK, "ending-stalled", "left-battle")]:
        lines += [table(("停住的队伍", "起点", "种子", "位置", "玩家倒下（帧）", "还站着的己方", "剩余敌人"),
                        [(label((run["character"], *run["allies"])), run["start"], run["seed"],
                          f"{run['stage']}:{run['phase']}", run["down"], standing(run), describe_enemies(run))
                         for run in stuck]), ""]
    if odd := [(label((run["character"], *run["allies"])), run["start"], run["seed"], problem)
               for run in runs for problem in run["board_problems"]]:
        lines += [table(("战绩榜有问题的队伍", "起点", "种子", "问题"), odd), ""]
    return lines


def render_skills(skills):
    """What the move matrix showed, apart for poses a match gets to and poses it may never see."""
    starts = skills["starts"]
    lines = [f"- 招式矩阵 {skills['skills']} 例、基础动作 {skills['basic']} 例，按起手分开统计："
             f"“{KINDS['posed']}”的用例把角色直接摆在某一帧，没有证据表明对局里会出现，结果只作参考。", ""]
    lines += [table(
        ("起手", "用例", "首轮局数", "执行异常", "首轮有伤害", "补测站位候选", "五次都命中",
         "其中只在有人被摆到空中时", "配套对象验证通过", "待核对的伤害候选", "无效输入"),
        [(KINDS[kind], row["cases"], row["runs"], sum(row["errors"].values()), row["damaged"], row["candidates"],
          row["five_hits"], len(row["lifted"]), row["partner_hits"], len(row["unconfirmed"]), row["invalid"])
         for kind, row in starts.items()]), ""]
    if skills["reasons"]:
        lines.append("- 未确认的原因：" + "，".join(
            f"{REASONS[reason]} {count} 例" for reason, count in sorted(skills["reasons"].items())) + "。")
    lines.append(f"- 摆位时有伤害、按键打出来却没伤到人的 {len(skills['only_placed_damage'])} 例，"
                 "编号见 skills.json 的 `only_placed_damage`。")
    return lines


def render_markdown(summary, names):
    """Write the readable report. `names` maps edition and id to a display name."""
    failed = [task for task in summary["tasks"] if task["code"]]
    lines = ["# 全角色普查汇总", "", f"任务 {len(summary['tasks'])} 个，失败 {len(failed)} 个。", ""]
    if failed:
        lines += [table(("任务", "退出码", "原因"), [(t["name"], t["code"], t["reason"]) for t in failed]), ""]
    for edition, result in summary["editions"].items():
        def name(cid, edition=edition):
            return f"{names.get(edition, {}).get(cid, '')} ({cid})".strip()

        determinism = result["determinism"]
        lines += [f"## {edition}", ""]
        if skills := summary.get("skills", {}).get(edition):
            lines += render_skills(skills)
        lines += [
            f"- 角色 {result['characters']} 个，沙包审计 {result['sandbox_runs']} 局，闯关 {result['stage_runs']} 局。",
            f"- 闯关结果：{statuses(result['stages'])}。",
            f"- 不回血闯关 {len(result['alone'])} 局，共通过 {sum(run['sections'] for run in result['alone'])} 小关："
            f"{statuses(result['alone'])}。",
            f"- 对象池峰值：沙包 {result['peak']['sandbox']}，闯关 {result['peak']['stage']}（上限 400）。",
            f"- 重复运行核对：沙包 {determinism['sandbox']} 局，闯关 {determinism['stage']} 局，"
            f"不一致 {len(determinism['diverged'])} 局。",
            f"- 执行中断 {len(result['traps'])} 局，其中摆位 {sum(t.get('posed', False) for t in result['traps'])} 局，"
            f"预算内没有任何阶段迁移 {len(result['motionless'])} 局。", "",
        ]
        if result["findings"]:
            lines += [table(
                ("类型", "对象", "帧或字段", "细节", "对象数", "累计帧", "带影子帧", "最长", "局数", "其中摆位", "来源",
                 "首个用例"),
                [(f["kind"], f["id"], f["frame"] if f["frame"] is not None else f["field"], f["detail"],
                  f["objects"], f["ticks"], f["shadowTicks"], f["longest"], f["runs"], f["posed"],
                  " ".join(f"{k}×{v}" for k, v in Counter(f["origins"]).most_common(4)),
                  json.dumps(f["sources"][0], ensure_ascii=False)) for f in result["findings"]]), ""]
        for title, runs in (("停住的角色", result["stages"]), ("不回血也停住的角色", result["alone"])):
            if stuck := [run for run in runs if run["status"] in STUCK]:
                lines += [table((title, "起点", "种子", "位置", "该阶段帧数", "剩余敌人"),
                                [(name(run["character"]), run["start"], run["seed"], f"{run['stage']}:{run['phase']}",
                                  run["longest_phase"], describe_enemies(run)) for run in stuck]), ""]
        if result["teams"]:
            lines += render_teams(result["teams"], name)
        rows = []
        for cid, entry in result["coverage"].items():
            runs = entry["stages"]
            best = Counter()
            for run in runs:
                best[run["start"]] = max(best[run["start"]], run["sections"])
            rows.append((name(cid), "是" if entry["sandbox"] else "否", entry["anomaly"], len(runs),
                         " ".join(f"{start}:{done}" for start, done in sorted(best.items())),
                         " ".join(f"{k}×{v}" for k, v in Counter(r["status"] for r in runs).items())))
        lines += [table(("角色", "招式矩阵", "审计局数", "闯关局数", "起点:通过小关", "结果"), rows), ""]
    if summary.get("data"):
        lines += ["## 数据静态检查", ""]
        for edition, issues in summary["data"].items():
            counts = Counter(issue["issue"] for issue in issues)
            lines.append(f"- {edition}：" + ("，".join(f"{k} {v}" for k, v in sorted(counts.items())) or "无"))
        lines.append("")
    return "\n".join(lines)


# --- Command line ------------------------------------------------------------------------------

def integers(text):
    try:
        values = [int(item) for item in text.split(",")]
    except ValueError as error:
        raise argparse.ArgumentTypeError(f"需要逗号分隔的整数：{text}") from error
    return values


def choices(allowed):
    def parse(text):
        values = text.split(",")
        if unknown := [value for value in values if value not in allowed]:
            raise argparse.ArgumentTypeError(f"未知取值 {','.join(unknown)}，可选 {','.join(allowed)}")
        return values
    return parse


def positive(text):
    value = int(text)
    if value < 1:
        raise argparse.ArgumentTypeError("需要正整数")
    return value


def read_options(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("dist", type=Path, help="local asset build with cas/ and manifests/")
    parser.add_argument("output", type=Path, help="result directory; rerun with the same one to resume")
    parser.add_argument("--editions", type=choices(EDITIONS), default=list(EDITIONS))
    parser.add_argument("--steps", type=choices(STEPS), default=list(STEPS))
    parser.add_argument("--characters", type=integers, help="only these ids, where the edition has them")
    parser.add_argument("--reached", type=Path, help="the --out directory of `lf2-visual run`, which tells the "
                        "poses a match gets to from the rest; without it every case counts as unconfirmed")
    parser.add_argument("--jobs", type=positive, default=min(4, os.cpu_count() or 1))
    parser.add_argument("--shards", type=positive, default=4, help="anomaly processes per edition")
    parser.add_argument("--seeds", type=integers, default=[1, 2], help="stage seeds")
    parser.add_argument("--sandbox-seeds", type=integers, default=[1])
    parser.add_argument("--budget", type=positive, default=30000, help="ticks per big-stage run")
    parser.add_argument("--stall", type=positive, default=10000,
                        help="give up a stage run after this many ticks in one phase")
    parser.add_argument("--campaign-budget", type=positive, default=250000)
    parser.add_argument("--wave-goal", type=positive, default=100)
    parser.add_argument("--repeats", type=int, default=3, help="stage runs per edition repeated for determinism")
    parser.add_argument("--verify", type=int, default=20, help="repeat every n-th sandbox run, 0 to disable")
    parser.add_argument("--timeout", type=positive, default=7200, help="seconds per command")
    parser.add_argument("--summary-only", action="store_true", help="rebuild the report from existing results")
    options = parser.parse_args(argv)
    # Linked asset directories are common in extra worktrees; the asset reader wants the real one.
    options.dist = (options.dist / "manifests").resolve().parent
    options.output = options.output.resolve()
    return options


def select_characters(manifest, wanted):
    ids = [character["id"] for character in manifest["characters"]]
    return [cid for cid in ids if wanted is None or cid in wanted]


def write_matrix(options, edition, manifest):
    """Resolve the moves of one edition. Separate files keep every worker from parsing all editions."""
    path = options.output / f"{edition}.matrix.json"
    if path.is_file():
        # Finished tasks ran with this matrix, and a comparison may move a case to another frame.
        if options.reached and '"start"' not in path.read_text(encoding="utf-8"):
            raise SystemExit(f"{path} 没有核对过按键能否走到，请换一个输出目录再加 --reached")
        return
    plan = build_edition(options.dist, edition, manifest)
    if options.reached:
        annotate(plan, read_reached(options.reached, edition))
    partial = path.with_suffix(".tmp")
    partial.write_text(json.dumps({edition: plan}, ensure_ascii=False), encoding="utf-8")
    partial.replace(path)


def write_json(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False, indent=1), encoding="utf-8")


def main(argv=None):
    use_utf8_output()
    options = read_options(argv)
    options.output.mkdir(parents=True, exist_ok=True)
    manifests, characters, sections = {}, {}, {}
    for edition in options.editions:
        manifest = json.loads((options.dist / "manifests" / f"{edition}.json").read_text(encoding="utf-8"))
        manifests[edition] = manifest
        characters[edition] = select_characters(manifest, options.characters)
        sections[edition] = stage_sections(
            read_asset(manifest["files"], options.dist, "data/stage.dat", manifest["family"]))

    if not options.summary_only:
        for edition in options.editions:
            write_matrix(options, edition, manifests[edition])
    tasks = [task for edition in options.editions if characters[edition]
             for task in plan_tasks(options, edition, characters[edition], sections[edition])]
    if options.summary_only:
        markers = (options.output / "tasks" / f"{task.name}.json" for task in tasks)
        results = [json.loads(path.read_text(encoding="utf-8")) for path in markers if path.is_file()]
    else:
        def progress(result, done, total):
            state = "ok" if result["code"] == 0 else f"failed ({result['code']}) {result['reason']}"
            print(f"[{done}/{total}] {result['name']} {state} {result['seconds']}s", flush=True)

        results = run_all(tasks, options.jobs, lambda task: run_task(task, options.output, options.timeout), progress)

    finished = {result["edition"] for result in results if result["name"].endswith(".sandbox") and result["code"] == 0}
    if not (options.output / "ntsd.partners.jsonl").is_file():
        finished.discard("ntsd")
    plans = ((edition, json.loads((options.output / f"{edition}.matrix.json").read_text(encoding="utf-8"))[edition])
             for edition in options.editions if edition in finished)
    summary = {
        "skills": write_report(plans, options.output) if finished else {},
        "tasks": sorted(results, key=lambda result: result["name"]),
        "editions": {edition: summarize_edition(options.output, edition, characters[edition],
                                                chapters(sections[edition]), results)
                     for edition in options.editions},
        "data": {edition: check_data(options.dist, edition, manifests[edition])
                 for edition in options.editions} if "data" in options.steps else {},
    }
    write_json(options.output / "summary.json", summary)
    names = {edition: {c["id"]: c["name"] for c in manifest["characters"]}
             for edition, manifest in manifests.items()}
    (options.output / "summary.md").write_text(render_markdown(summary, names), encoding="utf-8")
    print(options.output / "summary.md")
    broken = [result for result in results if result["code"]]
    traps = [trap for result in summary["editions"].values() for trap in result["traps"]]
    return 1 if broken or traps else 0


if __name__ == "__main__":
    sys.exit(main())
