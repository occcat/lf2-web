"""Tell which cases of the move matrix start from a pose that a match gets to by keys alone.

The sweep places fighters in the first frame of a move by hand. What such a run shows says nothing
about the game if no match ever gets there, so every case is compared with the poses, transformations
and commands `lf2-visual run` got to from ordinary openings. Cases without such evidence are marked
as posed and reported on their own.

Example: python tools/qa_reach.py matrix.json target/visual checked.json
"""
import argparse
from collections import Counter, defaultdict
import json
from pathlib import Path

from console import use_utf8_output

# The names lf2-visual gives to the commands of the matrix. A direction counts either way.
COMMANDS = {
    "hit": {"a": ["A"], "d": ["D"], "j": ["J"], "Fa": ["D>A", "D<A"], "Ua": ["D^A"], "Da": ["DvA"],
            "Fj": ["D>J", "D<J"], "Uj": ["D^J"], "Dj": ["DvJ"], "ja": ["DJA"]},
    "cpoint": {"a": ["cpoint A"], "j": ["cpoint J"], "throw": ["throw", "throw back"]},
}
KINDS = {"keys": "按键走得到", "posed": "摆位，未确认可达"}
REASONS = {"form": "没见过这个变身", "pose": "没见过这个姿势", "command": "姿势到过，这一招没有打出来",
           "unchecked": "没有核对"}
IDLE = {0, 212}


class Reached:
    """What `reached.json` of one edition holds, by the pose of a fighter."""

    def __init__(self, data):
        self.heights = defaultdict(set)
        self.follows = defaultdict(set)
        self.forms = set()
        for row in data["poses"]:
            file, frame, hold, airborne = row["pose"]
            self.heights[file, frame, hold].add(bool(airborne))
        for row in data["steps"]:
            file, frame, hold, _ = row["pose"]
            to_file, to_frame = row["to"]
            if to_file != file:
                self.forms.add((file, to_file))
            self.follows[file, frame, hold].add(to_frame if to_file == file else (to_file, to_frame))
        self.moves = {(row["file"], row["frame"], row["command"]): row for row in data["moves"]}

    def has_form(self, case):
        route = case["route"]
        return "source_id" not in route or (route["source_id"], case["character_id"]) in self.forms

    def find(self, case, frame):
        """Return why `frame` is no start for the case, or None and the damage seen there."""
        file, hold = case["character_id"], case["setup"].get("grabbed") or 0
        if (file, frame, hold) not in self.heights:
            return "pose", None
        overridden = case["expected"].get("on_command", {}).get("kind") == "hit_overrides_cpoint"
        names = COMMANDS.get("hit" if overridden else case["mechanism"], {}).get(
            "a" if overridden and case["command"] == "throw" else case["command"], ())
        moves = [self.moves[key] for name in names if (key := (file, frame, name)) in self.moves]
        if moves:
            return None, max(move["damage"] for move in moves)
        # Computers and the basic actions are not among the commands, but show what followed.
        follows = self.follows[file, frame, hold]
        becomes = {effect.get("character_id") for effect in case["expected"]["effects"]} - {None}
        if case["command"] == "automatic" or first_frames(case) & follows or any(
                isinstance(to, tuple) and to[0] in becomes for to in follows):
            return None, None
        return "command", None


def first_frames(case):
    """Frames that can be seen right after the command of a case worked."""
    expectations = (case.get("target_alternatives") or {case["target_frame"]: case["expected"]}).items()
    frames = set()
    for target, expected in expectations:
        frames.update(IDLE if int(target) == 0 else [int(target)])
        # A frame without a wait is over in the tick a key leads to it.
        if expected["timing"] and expected["timing"][0][1] == 1:
            frames.update(expected["frames"][1:2] or (IDLE if expected["end"] == "recover" else ()))
    return frames


def check_case(case, reached):
    """Add `start` to a case, and move it to the frame and height it was reached at."""
    if not reached.has_form(case):
        case["start"] = {"kind": "posed", "reason": "form"}
        return
    reasons = []
    own = case["source_frame"]
    for frame in sorted(case.get("source_frames", [own]), key=lambda f: f != own):
        reason, damage = reached.find(case, frame)
        if reason is None:
            break
        reasons.append(reason)
    else:
        case["start"] = {"kind": "posed", "reason": "command" if "command" in reasons else "pose"}
        return
    case["start"] = {"kind": "keys", "damage": damage}
    if frame != own:
        case.update(source_frame=frame, posed_frame=own)
    heights = reached.heights[case["character_id"], frame, case["setup"].get("grabbed") or 0]
    airborne = case["setup"].get("grounded") is False
    if airborne not in heights:
        case["setup"] = {**case["setup"], "grounded": airborne}


def annotate(plan, data):
    """Mark every case and rejected input of one edition with how a match gets to its start."""
    reached = Reached(data)
    for case in (*plan["cases"], *plan["basic_cases"]):
        check_case(case, reached)
    seen = {(file, frame) for file, frame, _ in reached.heights}
    for edge in plan["invalid_edges"]:
        found = (edge["character_id"], edge["source_frame"]) in seen
        edge["start"] = {"kind": "keys", "damage": None} if found else {"kind": "posed", "reason": "pose"}
    return plan


def start_of(case):
    return case.get("start", {"kind": "posed", "reason": "unchecked"})


def is_posed(case):
    return start_of(case)["kind"] == "posed"


def read_reached(root, edition):
    return json.loads((root / edition / "reached.json").read_text(encoding="utf-8"))


def describe(plan):
    """List the poses no key led to, once each, with the commands that start there."""
    poses = defaultdict(set)
    for case in (*plan["cases"], *plan["basic_cases"]):
        if is_posed(case):
            route = case["route"]
            form = f"{route['source_id']}→" if "source_id" in route else ""
            hold = {1: " 抓着人", 2: " 被抓"}.get(case["setup"].get("grabbed"), "")
            key = (start_of(case)["reason"], form if start_of(case)["reason"] == "form" else "",
                   case["character_id"], case["source_frame"], hold)
            poses[key].add(f"{case['command']}→{case['target_frame']}")
    return [f"{REASONS[reason]}：{form}{file}:{frame}{hold}（{'、'.join(sorted(commands))}）"
            for (reason, form, file, frame, hold), commands in sorted(poses.items())]


def main():
    use_utf8_output()
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("matrix", type=Path)
    parser.add_argument("reached", type=Path, help="the --out directory of `lf2-visual run`")
    parser.add_argument("output", type=Path)
    parser.add_argument("--list", action="store_true", help="print the poses no key led to")
    args = parser.parse_args()
    plans = json.loads(args.matrix.read_text(encoding="utf-8"))
    for edition, plan in plans.items():
        annotate(plan, read_reached(args.reached, edition))
        cases = (*plan["cases"], *plan["basic_cases"])
        reasons = Counter(start_of(case)["reason"] for case in cases if is_posed(case))
        print(f"{edition}：{len(cases)} 例，{KINDS['keys']} {len(cases) - reasons.total()} 例，"
              f"{KINDS['posed']} {reasons.total()} 例"
              + "".join(f"，{REASONS[reason]} {count}" for reason, count in reasons.most_common()))
        if args.list:
            print(*(f"  {line}" for line in describe(plan)), sep="\n")
    args.output.write_text(json.dumps(plans, ensure_ascii=False), encoding="utf-8")


if __name__ == "__main__":
    main()
