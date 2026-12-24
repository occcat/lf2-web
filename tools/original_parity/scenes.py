#!/usr/bin/env python3
"""Turn the move matrix of tools/qa_moves.py into scenes for the original and the port.

    python3 tools/qa_moves.py dist matrix.json
    python3 tools/original_parity/scenes.py matrix.json <output dir>

Writes <edition>.scenes: one scene per line, tab separated:

    name  ticks  spawns  pokes  keys
    spawns  slot,id,x,y,z,frame,facing,team;...    (facing 0 = right, 1 = left)
    pokes   slot,field,value;...                   (fields as in the drivers)
            0,seed,<n>                             (refill the random table, as a battle does)
    keys    tick,slot,mask;...                     (held until the next entry of that slot)

A move is a character and the frame a command leads to. Each one starts on that frame at four fixed
placements: the opponent 50, 150 and 350 to the right, and the first of them mirrored.
"""

import json
import sys
from pathlib import Path

TICKS = 200
PLACEMENTS = {"near": (50, 0), "mid": (150, 0), "far": (350, 0), "left": (50, 1)}
OPPONENT = 1
X, Z = 1200, 400


def moves(plan):
    """One representative case per character and target frame, the plainest setup first."""
    chosen = {}
    for case in plan["cases"] + plan["basic_cases"]:
        setup = case["setup"]
        key = (case["character_id"], case["target_frame"])
        rank = (setup.get("grabbed") or 0, not setup.get("grounded", True))
        if key[1] is not None and 0 <= key[1] < 400 and (key not in chosen or rank < chosen[key][0]):
            chosen[key] = (rank, case)
    return [(c, f, rank, case) for (c, f), (rank, case) in sorted(chosen.items())]


def scene(character, frame, rank, placement):
    grabbed, airborne = rank
    distance, facing = PLACEMENTS[placement]
    side = -1 if facing else 1
    y = -60 if airborne else 0
    pokes = ""
    opponent_frame, opponent_x = 0, X + side * distance
    if grabbed == 1:
        # The state right after a catch: 0x0042e100 links both fighters and starts the 300-tick hold.
        opponent_frame, opponent_x = 130, X + side * 40
        pokes = "0,catching,1;1,caught_by,0;0,hold,300"
    spawns = [
        (0, character, X, y, Z, frame, facing, 1),
        (1, OPPONENT, opponent_x, 0, Z, opponent_frame, 1 - facing, 2),
    ]
    return [
        f"{character}:{frame}:{placement}",
        str(TICKS),
        ";".join(",".join(map(str, s)) for s in spawns),
        pokes,
        "",
    ]


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    matrix, out = json.loads(Path(sys.argv[1]).read_text()), Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    for edition, plan in matrix.items():
        lines, names = [], {}
        listed = moves(plan)
        for character, frame, rank, case in listed:
            if rank[0] == 2:
                continue  # the character is the one being held; covered from the holder's side
            names[f"{character}:{frame}"] = case.get("skill") or case["case_id"].split(":")[2]
            lines += ["\t".join(scene(character, frame, rank, p)) for p in PLACEMENTS]
        (out / f"{edition}.scenes").write_text("\n".join(lines) + "\n")
        (out / f"{edition}.moves.json").write_text(json.dumps(names, ensure_ascii=False, indent=0))
        print(f"{edition}: {len(names)} moves, {len(lines)} scenes")


if __name__ == "__main__":
    main()
