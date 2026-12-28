"""Build a local test matrix from the mounted assets and engine-defined transitions."""
import argparse
from collections import defaultdict, deque
import json
from pathlib import Path
import re

from console import use_utf8_output
from move_guide import COMMANDS, catch_commands, parse_frames, read_asset, repair_move_frames
from move_names import skill_name


EDITIONS = ("ver1", "ver2", "ver3", "ntsd", "vanilla")
OBJECT = re.compile(r"\bid:\s*(-?\d+)\s+type:\s*(\d+)\s+file:\s*([^\s#]+)")
NAMES = {
    0: "standing", 1: "walking", 2: "running", 3: "attack", 4: "jump",
    5: "dash", 6: "rolling", 7: "defend", 8: "broken_defend", 9: "catching",
    10: "caught", 11: "injured", 12: "falling", 13: "ice", 14: "lying",
    15: "injured", 16: "burning", 17: "drinking", 18: "burning", 19: "burning",
    100: "run_jump", 301: "burning",
}
KEYS = {"F": "right", "U": "up", "D": "down", "a": "attack", "j": "jump", "d": "defend"}
BASIC = {
    0: ("standing", ()), 5: ("walking", ("right",)),
    9: ("running", ("right", "", "right")), 20: ("light_weapon", ("attack",)),
    45: ("throwing_weapon", ("right", "attack")), 60: ("punch", ("attack",)),
    65: ("punch", ("attack",)), 70: ("super_punch", ("attack",)),
    80: ("jump_attack", ("jump", "attack")), 85: ("run_attack", ("right", "", "right", "attack")),
    90: ("dash_attack", ("right", "", "right", "jump", "attack")),
    100: ("rolling", ("right", "", "right", "defend")), 110: ("defend", ("defend",)),
    112: ("broken_defend", ()), 120: ("catching", ("right",)),
    130: ("caught", ()), 180: ("falling", ()), 186: ("falling", ()),
    200: ("ice", ()), 203: ("burning", ()), 210: ("jump_start", ("jump",)),
    212: ("airborne", ("jump",)), 213: ("dash", ("right", "", "right", "jump")),
    214: ("dash", ("right", "", "right", "jump", "left")), 215: ("landing", ("jump",)),
    216: ("dash", ("right", "", "right", "jump")),
    217: ("dash", ("right", "", "right", "jump")),
    220: ("injured", ()), 222: ("injured", ()), 224: ("injured", ()),
    226: ("dizzy", ()), 230: ("lying", ()), 231: ("lying", ()),
}
BASIC_ACTIONS = (
    ("standing_attack", (0, 1, 2, 3, 4), (0, 1), "a", (60, 65)),
    ("super_punch", (0, 1, 2, 3, 4), (0, 1), "a", (70,)),
    ("run_attack", (9, 10, 11), (2,), "a", (85,)),
    ("jump_attack", (212,), (4,), "a", (80,)),
    ("dash_attack", (213,), (5,), "a", (90,)),
    ("standing_jump", (0, 1, 2, 3, 4), (0, 1), "j", (210,)),
    ("standing_defend", (0, 1, 2, 3, 4), (0, 1), "d", (110,)),
    ("run_roll", (9, 10, 11), (2,), "d", (102,)),
)


def transformed_id(state):
    if state == 9995:
        return 50
    if 4000 <= state < 5000:
        return state - 4000
    if 8000 <= state < 9000:
        return state - 8000
    return None


def next_frame(value):
    return 0 if abs(value) == 999 else abs(value)


def command_edges(frames):
    for source, frame in sorted(frames.items()):
        for command in COMMANDS:
            raw = frame.get(f"hit_{command}", 0)
            if raw:
                yield source, command, raw, "hit"
        for command, _, raw, _ in catch_commands(frame):
            yield source, command, raw, "cpoint"


def command_override(frame, command, mechanism):
    if mechanism == "cpoint":
        return frame.get("hit_j" if command == "j" else "hit_a", 0)
    return 0


def inputs(command, facing):
    forward = "right" if facing == "right" else "left"
    if command == "throw":
        return [forward, "attack"]
    sequence = [forward if key == "F" else KEYS[key] for key in command]
    return ["defend", *sequence] if len(command) > 1 else sequence


def describe_edge(source, command, raw, mechanism, facing):
    return {
        "source_frame": source, "command": command, "keys": inputs(command, facing),
        "raw_target": raw, "target_frame": next_frame(raw), "mechanism": mechanism,
    }


def automatic(frames, start):
    frame_id = start
    chain = []
    seen = set()
    while frame_id in frames and frame_id not in seen:
        seen.add(frame_id)
        chain.append(frame_id)
        frame = frames[frame_id]
        advance = frame.get("next", 0)
        if transformed_id(frame["state"]) is not None or frame["state"] == 501:
            return chain, "transform"
        if advance in (999, -999):
            return chain, "recover"
        if abs(advance) == 1000:
            return chain, "remove"
        if abs(advance) // 100 in (11, 12):
            return chain, "invisibility"
        if not advance:
            return chain, "stop"
        frame_id = abs(advance)
    return chain, "loop" if frame_id in seen else "missing"


def paths(frames, edges):
    links = defaultdict(list)
    for source, command, raw, mechanism in edges:
        target = next_frame(raw)
        if target in frames and target != 0 and not command_override(frames[source], command, mechanism):
            links[source].append((target, (source, command, raw, mechanism)))
    for source, frame in frames.items():
        if transformed_id(frame["state"]) is not None or frame["state"] == 501:
            continue
        if next_id := next_frame(frame.get("next", 0)):
            if next_id in frames:
                links[source].append((next_id, None))
        for itr in frame.get("itr", []):
            if itr.get("kind") in (1, 3):
                target = itr.get("catchingact", 0)
                if target in frames and target != 0:
                    links[source].append((target, (source, "grab_contact", target, "itr")))
    reached = {}
    origins = [source for source in BASIC if source in frames]
    origins.extend(source for source, frame in sorted(frames.items())
                   if source not in BASIC and frame["state"] in (0, 1, 2) and source < 12)
    queue = deque((source, source, ()) for source in origins)
    while queue:
        source, origin, steps = queue.popleft()
        if source in reached:
            continue
        reached[source] = (origin, steps)
        for target, edge in links[source]:
            if target not in reached:
                queue.append((target, origin, (*steps, edge) if edge else steps))
    return reached


def describe_path(source, reached, facing):
    origin, edges = reached.get(source, (source, ()))
    name, initial_keys = BASIC.get(origin, (None, ()))
    if facing == "left":
        mirrored = {"right": "left", "left": "right"}
        initial_keys = tuple(mirrored.get(key, key) for key in initial_keys)
    steps = [
        describe_edge(*edge, facing) if edge[1] != "grab_contact"
        else dict(source_frame=edge[0], command=edge[1], keys=[], target_frame=edge[2], mechanism="itr")
        for edge in edges
    ]
    return {"start_frame": origin, "setup": name or "source_frame", "keys": initial_keys, "steps": steps}


def expectation(frames, target, objects):
    sequence, terminal = automatic(frames, target)
    result = {"frames": sequence, "end": terminal, "mp": frames[target].get("mp", 0),
              "hitboxes": [], "spawns": [], "motion": [], "grabs": [], "effects": [],
              "timing": [], "damage": [], "sustained": []}
    if terminal == "missing":
        result["missing_frame"] = abs(frames[sequence[-1]]["next"])
    if terminal == "invisibility":
        result["effects"].append({
            "frame": sequence[-1], "blink_time": 1100 - abs(frames[sequence[-1]]["next"]),
            "recovery_frame": 0,
        })
    for fid in sequence:
        frame = frames[fid]
        result["timing"].append([fid, frame["wait"] + 1])
        for hit in frame.get("itr", []):
            result["hitboxes"].append({"frame": fid, **hit})
            if hit.get("injury", 0) > 0:
                result["damage"].append({"frame": fid, "injury": hit["injury"], "mechanism": "itr"})
        for spawn in frame.get("opoint", []):
            oid = spawn.get("oid", 0)
            if spawn.get("kind") and oid > 0:
                facing = spawn.get("facing", 0)
                result["spawns"].append({
                    "frame": fid, **spawn, "object_type": objects.get(oid, {}).get("type"),
                    "count": facing // 10 if facing > 10 else 1,
                    "projectile_profile": f"{oid}:{spawn.get('action', 0)}",
                })
        delta = {key: frame[key] for key in ("dvx", "dvy", "dvz") if frame.get(key)}
        if delta:
            result["motion"].append({"frame": fid, **delta})
        for catch in frame.get("cpoint", []):
            if catch.get("kind"):
                result["grabs"].append({"frame": fid, **catch})
                for field in ("injury", "throwinjury"):
                    if catch.get("kind") == 1 and catch.get(field, 0) > 0:
                        result["damage"].append({"frame": fid, "injury": catch[field], "mechanism": field})
        state = frame["state"]
        target_id = transformed_id(state)
        if target_id is not None or state in (400, 401, 500, 501, 9996):
            result["effects"].append({"frame": fid, "state": state, "character_id": target_id})
        if frame.get("mp", 0) < 0:
            result["sustained"].append({
                "frame": fid, "mp_drain": -frame["mp"], "raw_exit": frame.get("hit_d", 0),
            })
    return result


def helper_origins(read, all_frames, characters):
    helpers = {cid for cid, char in characters.items() if not char["direct"]}
    origins = defaultdict(list)
    for cid, frames in all_frames.items():
        for fid, frame in frames.items():
            for opoint in frame.get("opoint", ()):
                oid = opoint.get("oid")
                if oid in helpers and oid != cid and opoint.get("kind"):
                    origins[oid].append({"kind": "spawn", "source_id": cid, "trigger_frame": fid,
                                         "target_frame": opoint.get("action", 0)})
    stage = None
    seen = set()
    for line in read("data/stage.dat").splitlines():
        code = line.partition("#")[0]
        match = re.search(r"\bid:\s*(-?\d+)", code)
        if not match:
            continue
        entry_id = int(match[1])
        if "<stage>" in code:
            stage = entry_id
        elif entry_id in helpers:
            action = re.search(r"\bact:\s*(-?\d+)", code)
            frame = int(action[1]) if action else 0
            key = (stage, entry_id, frame)
            if key not in seen:
                seen.add(key)
                origins[entry_id].append({"kind": "stage", "stage_id": stage, "target_frame": frame})
    return origins


def copy_routes(frames, reached, characters):
    for source, frame in frames.items():
        catch = frame.get("cpoint", [{}])[0]
        first_copy = (catch.get("kind") == 1 and catch.get("throwinjury") == -1
                      and catch.get("throwvx") not in (None, 0, -842150451))
        if not first_copy and frame["state"] != 501:
            continue
        for target in characters:
            if target != 5:
                yield {
                    "kind": "transform", "mechanism": "copy" if first_copy else "recopy",
                    "source_id": 5, "target_id": target, "trigger_frame": source,
                    "source_state": frame["state"], "path": describe_path(source, reached, "right"),
                    "requires_grab_of_target": first_copy, "requires_recorded_target": not first_copy,
                }


def route_case(case, route):
    attached = {**case, "route": route}
    attached["case_id"] = ":".join(map(str, (
        case["case_id"], route["mechanism"], route.get("source_id", ""), route.get("trigger_frame", ""),
    )))
    if route["mechanism"] in ("copy", "recopy") and case["command"] == "ja":
        attached["expected"] = {**case["expected"], "on_command": {
            "kind": "copy_revert", "character_id": route["source_id"], "ground_frame": 245,
            "requires_ground": True,
        }}
    return attached


def projectile_profiles(all_frames, objects, cases):
    pending = deque((spawn["oid"], spawn.get("action", 0))
                    for case in cases for spawn in case["expected"]["spawns"])
    profiles = {}
    while pending:
        oid, action = pending.popleft()
        key = f"{oid}:{action}"
        if key in profiles:
            continue
        frames = all_frames.get(oid, {})
        if action not in frames:
            profiles[key] = {"end": "missing", "frames": []}
            continue
        profile = expectation(frames, action, objects)
        profiles[key] = profile
        pending.extend((spawn["oid"], spawn.get("action", 0)) for spawn in profile["spawns"])
    return profiles


def basic_cases_for(cid, edition, frames, objects, route):
    for role, sources, states, command, candidates in BASIC_ACTIONS:
        available = [fid for fid in sources if fid in frames and frames[fid]["state"] in states
                     and not frames[fid].get("hit_" + command)]
        targets = [fid for fid in candidates if fid in frames]
        if not available or not targets:
            continue
        source = available[0]
        state = frames[source]["state"]
        options = {fid: expectation(frames, fid, objects) for fid in targets}
        for facing in ("right", "left"):
            path = describe_path(source, {source: (source, ())}, facing)
            yield {
                "character_id": cid, "route": route, "facing": facing,
                "case_id": f"{edition}:{cid}:{role}:{facing}",
                "source_frame": source, "source_frames": available,
                "command": command, "keys": inputs(command, facing),
                "target_frame": targets[0], "mechanism": "engine", "source_state": state,
                "path": path, "setup": {
                    "state": NAMES[state], "grounded": state not in (4, 5), "grabbed": 0,
                    "can_hit_flag": int(role == "super_punch"), "moving": role == "dash_attack",
                },
                "expected": options[targets[0]], "target_alternatives": options,
            }
    if route["kind"] == "helper":
        frames_of_origin = {entry["target_frame"] for entry in route["origins"]}
        for source in sorted(frames_of_origin & frames.keys()):
            yield {
                "character_id": cid, "route": route, "facing": "right",
                "case_id": f"{edition}:{cid}:origin:{source}",
                "source_frame": source, "source_frames": [source], "command": "automatic", "keys": [],
                "target_frame": source, "mechanism": "engine", "source_state": frames[source]["state"],
                "path": {"start_frame": source, "setup": "origin", "keys": [], "steps": []},
                "setup": {"state": "origin", "grounded": frames[source]["state"] not in (4, 5), "grabbed": 0},
                "expected": expectation(frames, source, objects),
            }


def build_edition(root, edition, manifest):
    family = manifest["family"]
    files = manifest["files"]

    def read(path):
        return read_asset(files, root, path, family)

    objects = {}
    for number, ftype, path in OBJECT.findall(read("data/data.txt").partition("<object_end>")[0]):
        objects[int(number)] = {"type": int(ftype), "file": path}
    characters = {}
    all_frames = {}
    issues = []
    repairs = []
    for cid, obj in objects.items():
        data = read(obj["file"])
        frames = parse_frames(data)
        all_frames[cid] = frames
        if obj["type"] != 0:
            continue
        invalid = [
            {"character_id": cid, **describe_edge(source, command, raw, mechanism, "right")}
            for source, command, raw, mechanism in command_edges(frames) if next_frame(raw) not in frames
        ]
        applied = repair_move_frames(family, cid, frames, kate_bandit=edition in ("ver2", "ver3"))
        repairs.extend({"character_id": cid, **change} for change in applied)
        redirects = {(change["source_frame"], change["field"]): change["replacement_frame"]
                     for change in applied if change["kind"] == "input"}
        for entry in invalid:
            replacement = redirects.get((entry["source_frame"], "hit_" + entry["command"]))
            if entry["target_frame"] in frames or replacement is not None:
                entry["repaired"] = True
                entry["effective_target"] = replacement if replacement is not None else entry["target_frame"]
        issues.extend(invalid)
        name = re.search(r"\bname:[ \t]*([^\r\n]+)", data)
        direct = cid > 0 and bool(frames) and (cid < 30 or frames.get(0, {}).get("next") != 1000)
        if family == "ntsd" and cid in (33, 39, 55):
            direct = False
        characters[cid] = {"id": cid, "name": name[1].strip() if name else f"ID_{cid}",
                           "direct": direct}

    helpers = helper_origins(read, all_frames, characters)

    transformations = []
    cases = []
    basic_cases = []
    by_character = defaultdict(list)
    basic_by_character = {}
    repaired_inputs = {(change["character_id"], change["source_frame"], change["field"])
                       for change in repairs if change["kind"] == "input"}
    for cid, char in characters.items():
        frames = all_frames[cid]
        edges = list(command_edges(frames))
        reached = paths(frames, edges)
        for fid, frame in frames.items():
            dst = transformed_id(frame["state"])
            if dst is None:
                continue
            if dst not in characters or dst == cid:
                continue
            ancestry = {"kind": "transform", "mechanism": "state", "source_id": cid,
                        "target_id": dst, "trigger_frame": fid, "source_state": frame["state"],
                        "path": describe_path(fid, reached, "right"),
                        "source_direct": char["direct"], "source_origins": helpers.get(cid, []),
                        "input_path_known": fid in reached}
            if frame["state"] == 9995:
                ancestry.update(max_hp=177, unless_unlocked=True)
            transformations.append(ancestry)
        groups = defaultdict(list)
        for source, command, raw, mechanism in edges:
            if next_frame(raw) not in frames:
                continue
            frame = frames[source]
            name = frame["label"]
            if source < 12 and name.lower().startswith(("stand", "walk", "run")):
                name = NAMES.get(frame["state"], name)
            override = command_override(frame, command, mechanism)
            # Exercise the actual repaired frame even when an adjacent one already used the same input.
            specific = source if (cid, source, "hit_" + command) in repaired_inputs else None
            groups[(frame["state"], name, command, raw, mechanism, override, specific)].append(source)
        for (state, _, command, raw, mechanism, override, _), sources in groups.items():
            source = min(sources, key=lambda fid: (fid not in reached, len(reached.get(fid, (0, ()))[1]), fid))
            target = next_frame(raw)
            frame = frames[target]
            expected = expectation(frames, target, objects)
            if override:
                expected["on_command"] = {"kind": "hit_overrides_cpoint", "raw_target": override,
                                          "target_frame": next_frame(override)}
            for facing in ("right", "left"):
                case = {"character_id": cid, "route": {"kind": "direct"}, "facing": facing,
                        "case_id": f"{edition}:{cid}:{source}:{command}:{mechanism}:{facing}",
                        **describe_edge(source, command, raw, mechanism, facing),
                        "source_frames": sources, "source_state": state,
                        "source_label": frames[source]["label"],
                        "skill": skill_name(family, cid, target, frame["label"]),
                        "setup": {
                            "state": NAMES.get(state, "special"),
                            "grounded": state not in (4, 5, 12, 100) and source not in (80, 90, 212, 213, 214),
                            "grabbed": frames[source].get("cpoint", [{}])[0].get("kind", 0),
                            "source_wait": frames[source]["wait"],
                        },
                        "path": describe_path(source, reached, facing), "expected": expected}
                by_character[cid].append(case)
                if command == "throw" and not override and any(
                        grab.get("throwvz") not in (None, 0, -842150451) for grab in expected["grabs"]):
                    for direction in ("up", "down"):
                        by_character[cid].append({
                            **case, "keys": [direction, "attack"], "throw_direction": direction,
                            "case_id": case["case_id"] + ":" + direction,
                        })
    if family != "ntsd":
        first, result = (3, 55) if family == "kate" else (7, 51)
        for source, partner in ((first, 8), (8, first)):
            if {source, partner, result} <= characters.keys():
                transformations.append({
                    "kind": "transform", "mechanism": "fusion", "source_id": source,
                    "target_id": result, "partner_id": partner, "trigger_frame": 9,
                    "target_frame": 290, "source_state": 2, "max_hp": 176,
                    "unless_unlocked": True,
                })
        if 5 in characters:
            frames = all_frames[5]
            transformations.extend(copy_routes(frames, paths(frames, list(command_edges(frames))), characters))
    for cid, char in characters.items():
        if char["direct"]:
            route = {"kind": "direct"}
            cases.extend(by_character[cid])
        else:
            route = {"kind": "helper", "mechanism": "helper", "target_id": cid,
                     "origins": helpers.get(cid, []), "requires_control_fixture": True}
            cases.extend(route_case(case, route) for case in by_character[cid])
        initial = list(basic_cases_for(cid, edition, all_frames[cid], objects, route))
        basic_by_character[cid] = [case for case in initial if case["command"] != "automatic"]
        basic_cases.extend(initial)
    for route in transformations:
        cases.extend(route_case(case, route) for case in by_character[route["target_id"]])
        basic_cases.extend(route_case(case, route) for case in basic_by_character[route["target_id"]])
    return {
        "characters": list(characters.values()),
        "cases": cases, "transformations": transformations, "invalid_edges": issues,
        "helper_origins": dict(helpers),
        "projectile_expectations": projectile_profiles(all_frames, objects, (*cases, *basic_cases)),
        "basic_cases": basic_cases,
        "frame_repairs": repairs,
    }


def build_matrix(root):
    matrix = {
        edition: build_edition(root, edition, json.loads(
            (root / "manifests" / (edition + ".json")).read_text(encoding="utf-8")))
        for edition in EDITIONS
    }
    # The scenes and audits made from an empty matrix would look as if all had passed.
    if empty := [edition for edition, plan in matrix.items() if not plan["cases"]]:
        raise SystemExit(f"{'、'.join(empty)} 没有读出任何招式，没有写出结果。请确认 {root} 是完整的资源目录，并且与当前代码是同一时期的格式。")
    return matrix


def main():
    use_utf8_output()
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dist", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    matrix = build_matrix(args.dist)
    temp = args.output.with_name(args.output.name + ".tmp")
    temp.write_text(json.dumps(matrix, ensure_ascii=False), encoding="utf-8")
    temp.replace(args.output)
    for edition, plan in matrix.items():
        print(edition, len(plan["characters"]), len(plan["cases"]), len(plan["basic_cases"]),
              len(plan["transformations"]), len(plan["frame_repairs"]))


if __name__ == "__main__":
    main()
