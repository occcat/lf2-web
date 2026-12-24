"""Make a contact sheet from a capture directory, keeping the source BMPs intact."""

import argparse
import json
from pathlib import Path

from console import use_utf8_output
from PIL import Image, ImageDraw, ImageFont


def capture_rows(data, fighters, timeline):
    rows = []
    for sample in data["samples"]:
        if fighters and sample.get("character") not in fighters:
            continue
        shots = sample["shots"]
        if not shots:
            rows.append((sample, None))
        elif timeline:
            rows.extend((sample, shot) for shot in shots)
        else:
            animation = [s for s in shots if s["phase"] in {"action", "impact", "released"}]
            rows.append((sample, animation[len(animation) // 2] if animation else shots[0]))
    return rows


def draw_page(directory, rows, heading, columns, width, height, full):
    header = 25
    card = height + 24
    sheet = Image.new("RGB", (columns * width, header + ((len(rows) + columns - 1) // columns) * card),
                      "#10151b")
    draw = ImageDraw.Draw(sheet)
    font = ImageFont.load_default(size=12)
    draw.text((5, 5), heading, font=font, fill="white")
    for i, (sample, shot) in enumerate(rows):
        column, row = i % columns, i // columns
        x, y = column * width, header + row * card
        route = sample["route"].get("mechanism", sample["route"]["kind"])
        phase = "no capture"
        if shot:
            with Image.open(directory / shot["path"]) as original:
                if full:
                    picture = original.resize((width, height))
                else:
                    left = max(0, min(shot["x"] - width // 2, original.width - width))
                    top = max(0, min(shot["y"] - 2 * height // 3, original.height - height))
                    picture = original.crop((left, top, left + width, top + height))
                sheet.paste(picture, (x, y))
            phase = f'{shot["phase"]} F{shot["frame"]} T{shot["tick"]}'
        label = f'{sample["index"]} {sample.get("character", "")} {route} {sample["facing"][0]} {phase}'
        draw.text((x + 3, y + height + 3), label, font=font, fill="#e4edf1" if shot else "#f4b0ad")
    return sheet


def run():
    use_utf8_output()
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--fighter", action="append", default=[])
    parser.add_argument("--timeline", action="store_true")
    parser.add_argument("--full", action="store_true")
    parser.add_argument("--columns", type=int, default=5)
    parser.add_argument("--rows", type=int, default=6)
    args = parser.parse_args()
    if args.rows < 1 or args.columns < 1:
        parser.error("Rows and columns must be positive.")
    data = json.loads((args.input / "index.json").read_text(encoding="utf-8"))
    rows = capture_rows(data, set(args.fighter), args.timeline)
    if not rows:
        parser.error("No matching captures.")
    args.output.mkdir()
    width, height = (272, 188) if args.full else (256, 165)
    page_size = args.rows * args.columns
    for start in range(0, len(rows), page_size):
        number = start // page_size + 1
        page_rows = rows[start:start + page_size]
        heading = f'{data["edition"]}  /  {number}  /  {start + 1}-{start + len(page_rows)} of {len(rows)}'
        page = draw_page(args.input, page_rows, heading, args.columns, width, height, args.full)
        page.save(args.output / f"page-{number:02}.png")


if __name__ == "__main__":
    run()
