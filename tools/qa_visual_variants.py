"""Render every input variant, or replay selected cases in wider chronological strips."""
import argparse
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from console import use_utf8_output
from qa_visual_catalog import TOOLS, batch, read_json
from PIL import Image, ImageDraw, ImageFont


def variants(plan):
    cases = plan["cases"] + plan.get("basic_cases", [])
    for index, case in enumerate(cases):
        extra = case["expected"]["sustained"] or case["expected"]["end"] == "loop"
        for held in ([1, 42] if extra else [1]):
            yield {"index": index, "held": held, "seed": 1, "distance": 62}


def representative(shots):
    actions = [s for s in shots if s["phase"] == "action"]
    order = [s for phase in ("held", "impact") for s in shots if s["phase"] == phase]
    order += actions[len(actions)//2:len(actions)//2+1] + actions
    order += [s for s in shots if s["phase"] in ("first-tick", "released")] + shots
    return next((s for s in order if 32 <= s["x"] < 762 and 90 <= s["y"] < 545), order[0])


def sequence(shots):
    if len(shots) <= 6:
        return shots
    ids = {0, len(shots)-1}
    for phase in ("action", "impact", "held", "released"):
        index = next((i for i, s in enumerate(shots) if s["phase"] == phase), None)
        if index is not None:
            ids.add(index)
    while len(ids) < 6:
        ids.add(max(range(len(shots)), key=lambda i: min(abs(i - x) for x in ids)))
    return [shots[i] for i in sorted(ids)]


def render(worker, output, entries, timeline):
    width, height, cols, rows = (256, 177, 1, 8) if timeline else (144, 114, 10, 12)
    span = width * (6 if timeline else 1)
    limit = cols * rows
    font = ImageFont.load_default(size=11)
    for start in range(0, len(entries), limit):
        page = start // limit + 1
        subset = entries[start:start+limit]
        canvas = Image.new("RGB", (span * cols, (height + 15) * ((len(subset) + cols - 1) // cols)), "#161721")
        draw = ImageDraw.Draw(canvas)
        records = []
        for offset in range(0, len(subset), 12):
            with TemporaryDirectory(dir=output) as temp:
                raw = Path(temp) / "frames"
                replies = batch(worker, subset[offset:offset+12], raw)
                for sample in replies:
                    number = len(records)
                    cell_x, cell_y = (number % cols) * span, (number // cols) * (height + 15)
                    row = {k: v for k, v in sample.items() if k not in ("shots", "result")}
                    row.update(page=page, cell=number+1, damage=sample["result"].get("damage"), shots=[])
                    records.append(row)
                    if not sample["shots"]:
                        draw.text((cell_x, cell_y), f"{sample['index']} NO CAPTURE", fill="red", font=font)
                        continue
                    shots = sequence(sample["shots"]) if timeline else [representative(sample["shots"])]
                    for col, shot in enumerate(shots):
                        x = cell_x + col * width
                        with Image.open(raw / shot["path"]) as scene:
                            if timeline:
                                tile = scene.resize((width, height))
                            else:
                                left = shot["x"] - width // 2 + (-13 if shot["facing"] else 13)
                                left = max(0, min(scene.width - width, left))
                                top = max(0, min(scene.height - height, shot["y"] - 87))
                                tile = scene.crop((left, top, left + width, top + height))
                            canvas.paste(tile, (x, cell_y))
                        row["shots"].append({k: v for k, v in shot.items() if k != "path"})
                        held = "H" if sample["held"] > 1 else "t"
                        label = f"{sample['index']}{held} #{shot['fighter']}:{shot['frame']} {sample['facing'][0]}"
                        label += f" {shot['phase']} T{shot['tick']}" if timeline else " " + shot["phase"][:2]
                        draw.text((x+2, cell_y+height), label, font=font,
                                  fill="#fbdb8e" if held == "H" else "#c6dcf0")
        target = output / f"{page:03}"
        target.with_suffix(".json").write_text(json.dumps(records, ensure_ascii=False), encoding="utf-8")
        canvas.save(target.with_suffix(".png"), compress_level=1)
        print(page, start + len(records), flush=True)


def main():
    use_utf8_output()
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("build", type=Path)
    parser.add_argument("matrix", type=Path)
    parser.add_argument("edition")
    parser.add_argument("output", type=Path)
    parser.add_argument("--selection", type=Path, help="JSON list of index, held, seed and distance overrides")
    parser.add_argument("--timeline", action="store_true", help="Use full scenes, up to six per row")
    args = parser.parse_args()
    entries = read_json(args.selection) if args.selection else list(variants(read_json(args.matrix)[args.edition]))
    args.output.mkdir()
    worker = subprocess.Popen(
        ["node", TOOLS / "qa_visual.cjs", "--worker", args.build.resolve(), args.matrix.resolve(), args.edition],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, encoding="utf-8",
    )
    try:
        render(worker, args.output.resolve(), entries, args.timeline)
    finally:
        worker.stdin.close()
        worker.stdout.close()
        worker.wait()


if __name__ == "__main__":
    main()
