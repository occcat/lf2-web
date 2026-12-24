"""Render every manifest move to contact sheets and record its exact catalog entry."""

import argparse
from collections import Counter, defaultdict
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from console import use_utf8_output
from move_guide import COMMANDS, condition
from qa_visual_sheet import Image, ImageDraw, ImageFont


TOOLS = Path(__file__).resolve().parent
COMMAND_LABELS = {**COMMANDS, "throw": "方向+攻"}
BATCH_SIZE = 12
COLUMNS, ROWS = 7, 7
WIDTH, HEIGHT = 216, 184


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"))


def labels(segment):
    return set(segment.strip().split(" / "))


def candidate_score(c, move, prefix):
    route = c["route"]
    observed_prefix = [COMMAND_LABELS.get(step.get("command"))
                       for step in c.get("path", {}).get("steps", [])]
    prefix_matches = len(prefix) == len(observed_prefix) and all(
        label in expected for label, expected in zip(observed_prefix, prefix))
    context = condition(c.get("source_label", ""), c["source_frame"])
    contexts = set(move.get("condition", "").split("、")) | set(move.get("also", []))
    return (route["kind"] in ("direct", "helper"), prefix_matches, context in contexts,
            not c["expected"].get("on_command"), c["expected"]["end"] != "missing",
            -c["source_frame"])


def catalog(edition, manifest, plan):
    cases = plan["cases"] + plan.get("basic_cases", [])
    by_command = defaultdict(list)
    fusions = defaultdict(list)
    for index, c in enumerate(cases):
        if c["facing"] != "right":
            continue
        route = c["route"]
        if route.get("mechanism") == "fusion":
            fusions[route.get("source_id")].append(index)
        for target in [c["target_frame"], *map(int, c.get("target_alternatives", {}))]:
            by_command[c["character_id"], target, COMMAND_LABELS.get(c["command"])].append(index)
    for character in manifest["characters"]:
        actor = character["id"]
        for move_index, move in enumerate(character.get("moves", [])):
            row = {"edition": edition, "character_id": actor, "character": character["name"],
                   "move_index": move_index, **move}
            steps = [labels(step) for step in move["input"].split(" → ")]
            if "frame" in move:
                choices = [i for command in sorted(steps[-1])
                           for i in by_command[actor, move["frame"], command]]
            else:
                choices = fusions[actor] if move["skill"] == "冰火合体" else []
            if choices:
                index = max(choices, key=lambda i: candidate_score(cases[i], move, steps[:-1]))
                c = cases[index]
                row.update(case_index=index, case_id=c["case_id"], source_frame=c["source_frame"],
                           selected_input=COMMAND_LABELS.get(c["command"]), route=c["route"])
            else:
                row["status"] = "unmapped"
            yield row


def batch(worker, requested, output):
    worker.stdin.write(json.dumps({"entries": requested, "output": str(output)}) + "\n")
    worker.stdin.flush()
    for line in worker.stdout:
        if line.startswith("QA_VISUAL "):
            return json.loads(line[len("QA_VISUAL "):])
    raise RuntimeError(f"SDL worker ended with status {worker.wait()}")


def crop(path, shot, width, height):
    with Image.open(path) as original:
        left = max(0, min(shot["x"] - width // 2, original.width - width))
        top = max(0, min(shot["y"] - 2 * height // 3, original.height - height))
        return original.crop((left, top, left + width, top + height))


def preview(raw, row, sample):
    card = Image.new("RGB", (WIDTH, HEIGHT), "#13191f")
    draw = ImageDraw.Draw(card)
    font = ImageFont.load_default(size=12)
    shots = sample["shots"] if sample else []
    form = next((s for s in shots if s["phase"] == "form"), None)
    ready = next((s for s in shots if s["phase"] == "ready"), None)
    end = next((s for s in shots if s["phase"] == "recovery"), None)
    actions = [s for s in shots if s["phase"] in ("action", "impact")]
    target = next((s for s in actions if s["frame"] == row.get("frame")), None)
    impact = next((s for s in actions if s["phase"] == "impact"), None)
    if "frame" not in row:
        primary = form or ready
    else:
        primary = impact or target or (actions[0] if actions else ready)
    if primary:
        card.paste(crop(raw / primary["path"], primary, WIDTH, 108))
        for i, shot in enumerate((target if target is not primary else ready, end)):
            if shot:
                card.paste(crop(raw / shot["path"], shot, 152, 90).resize((108, 56)), (i * 108, 108))
    label = f'{row["character"]} #{row["move_index"]}   F{row.get("frame", "-")}'
    fill = "#e4edf1" if primary else "#f4b0ad"
    draw.text((3, HEIGHT - 16), label, font=font, fill=fill)
    selected = [{"phase": s["phase"], "tick": s["tick"], "fighter": s["fighter"], "frame": s["frame"]}
                for s in (primary, target, end) if s]
    return card, selected


def paint_page(output, edition, number, cards):
    header = 24
    page = Image.new("RGB", (COLUMNS * WIDTH, header + ((len(cards) + COLUMNS - 1) // COLUMNS) * HEIGHT),
                     "#10151b")
    ImageDraw.Draw(page).text((5, 5), f"{edition}  /  {number:02}", font=ImageFont.load_default(size=14),
                              fill="white")
    for i, card in enumerate(cards):
        page.paste(card, ((i % COLUMNS) * WIDTH, header + (i // COLUMNS) * HEIGHT))
    name = f"page-{number:02}.png"
    page.save(output / name)
    return name


def annotate(row, sample, focus):
    if not sample:
        return
    result = sample["result"]
    if sample["flags"] and result.get("error"):
        row["status"] = "fixture-error"
    elif row.get("frame") is None:
        row["status"] = "form" if any(s["phase"] == "form" for s in sample["shots"]) else "form-missed"
    elif row["frame"] in result.get("entries", []) or row["frame"] in result.get("frames", []):
        row["status"] = "reached"
    else:
        row["status"] = "different-frame"
    row.update(flags=sample["flags"], key_frames=focus, result=result, held=sample["held"],
               distance=sample["distance"], seed=sample["seed"], opts=sample["opts"])


def capture_all(build, matrix, edition, output, rows):
    output.mkdir()
    worker = subprocess.Popen(
        ["node", TOOLS / "qa_visual.cjs", "--worker", build, matrix, edition],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, encoding="utf-8",
    )
    cards = []
    page = 1
    try:
        for start in range(0, len(rows), BATCH_SIZE):
            pending = rows[start:start + BATCH_SIZE]
            selected = [{"index": row["case_index"]} for row in pending if "case_index" in row]
            with TemporaryDirectory(dir=output) as temp:
                raw = Path(temp) / "frames"
                results = iter(batch(worker, selected, raw) if selected else [])
                for row in pending:
                    sample = next(results) if "case_index" in row else None
                    card, focus = preview(raw, row, sample)
                    annotate(row, sample, focus)
                    slot = len(cards)
                    row.update(page=f"page-{page:02}.png", row=slot // COLUMNS + 1, column=slot % COLUMNS + 1)
                    cards.append(card)
                    if len(cards) == COLUMNS * ROWS:
                        print(paint_page(output, edition, page, cards), flush=True)
                        cards.clear()
                        page += 1
        if cards:
            print(paint_page(output, edition, page, cards), flush=True)
    finally:
        worker.stdin.close()
        worker.stdout.close()
        worker.wait()
    (output / "index.json").write_text(json.dumps(rows, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(json.dumps({"edition": edition, "total": len(rows), "status": Counter(r["status"] for r in rows)}))


def main():
    use_utf8_output()
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("build", type=Path)
    parser.add_argument("matrix", type=Path)
    parser.add_argument("edition")
    parser.add_argument("output", type=Path)
    parser.add_argument("--plan-only", action="store_true")
    args = parser.parse_args()
    manifest = read_json(args.build / "dist/manifests" / (args.edition + ".json"))
    plan = read_json(args.matrix)[args.edition]
    rows = list(catalog(args.edition, manifest, plan))
    if args.plan_only:
        args.output.write_text(json.dumps(rows, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    else:
        capture_all(args.build.resolve(), args.matrix.resolve(), args.edition, args.output.resolve(), rows)


if __name__ == "__main__":
    main()
