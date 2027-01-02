#!/usr/bin/env python3
"""Make the app icons of every platform from the icons of the original games.

The pictures belong to the games, so they stay out of the repository like all other game files. They are
read from files on this computer, and everything that uses an icon works without one as well.

They are small pixel pictures: 32 dots a side for Little Fighter 2 and 48 for NTSD. Larger icons repeat
every dot a whole number of times and never blend, and what is left over at the edges is the ground colour
of the picture. Only icons smaller than the picture itself are averages of its dots.
"""
from __future__ import annotations

import argparse
import math
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import zipfile
import zlib
from dataclasses import dataclass
from pathlib import Path

from console import use_utf8_output
from pe_resources import pe_resources

ROOT = Path(__file__).resolve().parents[1]
RT_ICON = 3
# The program to look for in an archive, in lower case.
PROGRAM = "ntsd.exe"
MAX_SIDE = 256


class IconError(Exception):
    """There is no icon to be had from a file, and why."""


@dataclass(frozen=True)
class Picture:
    """A square picture without transparency, and the colour around it."""

    side: int
    rows: tuple[bytes, ...]
    """Top to bottom, three bytes for every dot."""
    ground: tuple[int, int, int]


@dataclass(frozen=True)
class Source:
    label: str
    places: tuple[Path, ...]
    """The files that can have it, the best picture first."""
    ground: tuple[int, int, int]


def resources_dir() -> Path:
    """The same folder as tools/build_assets.py."""
    return Path(os.environ.get("LF2_RESOURCES", ROOT / "resources")).expanduser()


def sources() -> dict[str, Source]:
    """Where the icon of each app comes from. `lf2` is for the original and the Kate editions. Its first file is
    the one that the official setup of 2.0a installs as stuff/installer.ico. The other is out of lf2.exe and shows
    the same face in 16 colours, which leaves the skin plain yellow."""
    downloads = resources_dir() / "downloads"
    return {
        "lf2": Source("原版", (downloads / "lf2-original/installer.ico",
                               ROOT / "LF2-decomp/decompiled/resources/icon/lf2.ico"), (255, 255, 255)),
        "ntsd": Source("火影版", (downloads / "ntsd-versions/NTSD_2.4.zip",), (0, 0, 0)),
    }


# ---- Reading


def read_dib(dib: bytes, ground: tuple[int, int, int]) -> Picture:
    """A picture of an icon: a bitmap without its file header, twice as high as it looks because a mask with
    one bit for every dot comes after the colours."""
    try:
        header, width, height, _, bits, packing, _, _, _, used, _ = struct.unpack_from("<IiiHHIIiiII", dib)
    except struct.error as err:
        raise IconError("图标数据不完整") from err
    if header != 40 or packing != 0 or bits not in (4, 8, 24, 32):
        raise IconError(f"不支持的图标格式（{bits} 位，压缩方式 {packing}）")
    if not 0 < width <= MAX_SIDE or height != width * 2:
        raise IconError(f"图标不是边长 {MAX_SIDE} 以内的正方形（{width}×{height // 2}）")
    colours = (used or 1 << bits) if bits <= 8 else 0
    start = header + 4 * colours
    stride, mask_stride = (width * bits + 31) // 32 * 4, (width + 31) // 32 * 4
    mask = start + stride * width
    if colours > 256 or mask + (mask_stride * width if bits < 32 else 0) > len(dib):
        raise IconError("图标数据不完整")

    def dot(x: int, y: int) -> bytes:
        line = start + stride * (width - 1 - y)
        if bits <= 8:
            packed = dib[line + x * bits // 8]
            index = packed if bits == 8 else packed >> 4 if x % 2 == 0 else packed & 15
            if index >= colours:
                raise IconError("图标用了调色板以外的颜色")
            at = header + 4 * index
        else:
            at = line + x * bits // 8
        if bits == 32:
            opaque = dib[at + 3]
        else:
            opaque = 0 if dib[mask + mask_stride * (width - 1 - y) + x // 8] >> (7 - x % 8) & 1 else 255
        # Blue comes first in a bitmap.
        return bytes((dib[at + 2 - i] * opaque + ground[i] * (255 - opaque) + 127) // 255 for i in range(3))

    return Picture(width, tuple(b"".join(dot(x, y) for x in range(width)) for y in range(width)), ground)


def read_icon(path: Path, ground: tuple[int, int, int]) -> Picture:
    """The largest icon in an .ico file, in a Windows program, or in the program inside a .zip archive.
    The program is only read, and never written to the disk."""
    try:
        if zipfile.is_zipfile(path) and path.suffix.lower() != ".exe":
            with zipfile.ZipFile(path) as archive:
                inside = [name for name in archive.namelist() if name.lower().rsplit("/", 1)[-1] == PROGRAM]
                if not inside:
                    raise IconError(f"{path} 里没有 {PROGRAM}")
                data = archive.read(inside[0])
        else:
            data = path.read_bytes()
    except FileNotFoundError as err:
        raise IconError(f"没有 {path}") from err
    except (OSError, zipfile.BadZipFile, zlib.error, RuntimeError, NotImplementedError) as err:
        raise IconError(f"读不了 {path}：{err}") from err

    if data[:2] == b"MZ":
        pictures = [dib for _, dib in pe_resources(data, RT_ICON)]
    elif data[:4] == b"\0\0\1\0":
        places = [struct.unpack_from("<II", data, 14 + 16 * i) for i in range(struct.unpack_from("<H", data, 4)[0])
                  if 22 + 16 * i <= len(data)]
        pictures = [data[at:at + length] for length, at in places]
    else:
        raise IconError(f"{path} 不是图标、Windows 程序或压缩包")
    found, problem = [], f"{path} 里没有图标"
    for dib in pictures:
        try:
            found.append(read_dib(dib, ground))
        except IconError as err:
            problem = f"{path}：{err}"
    if not found:
        raise IconError(problem)
    return max(found, key=lambda picture: picture.side)


def load(name: str, path: Path | None = None) -> Picture:
    """The icon of an app, `lf2` or `ntsd`, from the first file that has it or from another file. Says so when
    it is not the best one."""
    source = sources()[name]
    problems: list[str] = []
    for place in (path,) if path else source.places:
        try:
            picture = read_icon(place, source.ground)
        except IconError as err:
            problems.append(str(err))
            continue
        if problems:
            print(f"[ICONS] {source.label}图标改用 {place}，颜色较少：{'；'.join(problems)}", flush=True)
        return picture
    raise IconError("；".join(problems))


# ---- Sizes


def enlarged(picture: Picture, side: int, times: int) -> list[bytes]:
    """The picture with every dot repeated `times` times, in the middle of a square. What does not fit is cut
    off on all sides alike, and the rest of the square is ground."""
    size = picture.side * times
    start = (side - size) // 2
    ground = bytes(picture.ground)
    around = ground * side
    rows = []
    for y in range(side):
        row = (y - start) // times
        if not 0 <= row < picture.side:
            rows.append(around)
        elif y > 0 and (y - start) % times:
            rows.append(rows[-1])
        else:
            dots = picture.rows[row]
            line = b"".join(dots[i:i + 3] * times for i in range(0, len(dots), 3))
            rows.append(ground * start + line + ground * (side - size - start) if start >= 0
                        else line[-start * 3:(side - start) * 3])
    return rows


def reduced(picture: Picture, side: int) -> list[bytes]:
    """The picture at a size below its own: every dot is the average of the area it stands for."""
    step = picture.side / side
    shares = []
    for i in range(side):
        first, last = i * step, (i + 1) * step
        cells = range(int(first), min(math.ceil(last - 1e-9), picture.side))
        shares.append([(cell, (min(last, cell + 1) - max(first, cell)) / step) for cell in cells])
    rows = []
    for down in shares:
        line = bytearray()
        for across in shares:
            line += bytes(
                round(sum(h * w * picture.rows[y][x * 3 + part] for y, h in down for x, w in across)) for part in range(3)
            )
        rows.append(bytes(line))
    return rows


def square(picture: Picture, side: int, room: int | None = None) -> list[bytes]:
    """The picture on a square of its ground colour, as large as fits into `room` of it."""
    room = side if room is None else room
    return enlarged(picture, side, room // picture.side) if room >= picture.side else reduced(picture, side)


# ---- Files


def png(rows: list[bytes], channels: int = 3) -> bytes:
    def chunk(kind: bytes, body: bytes) -> bytes:
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))

    head = struct.pack(">IIBBBBB", len(rows[0]) // channels, len(rows), 8, {3: 2, 4: 6}[channels], 0, 0, 0)
    body = zlib.compress(b"".join(b"\0" + row for row in rows), 9)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", body) + chunk(b"IEND", b"")


def icon_dib(rows: list[bytes]) -> bytes:
    """The opposite of `read_dib`, with 32 bits for a dot."""
    side = len(rows)
    dots = b"".join(
        b"".join(bytes((row[i + 2], row[i + 1], row[i], 255)) for i in range(0, len(row), 3)) for row in reversed(rows)
    )
    mask = bytes((side + 31) // 32 * 4 * side)
    return struct.pack("<IiiHHIIiiII", 40, side, side * 2, 1, 32, 0, len(dots) + len(mask), 0, 0, 0, 0) + dots + mask


def ico(pictures: list[list[bytes]]) -> bytes:
    """An .ico file. Windows reads PNG at 256, and some programs want plain bitmaps below."""
    head, bodies, at = struct.pack("<HHH", 0, 1, len(pictures)), [], 6 + 16 * len(pictures)
    for rows in pictures:
        side = len(rows)
        body = png(rows) if side >= 256 else icon_dib(rows)
        head += struct.pack("<BBBBHHII", side % 256, side % 256, 0, 0, 1, 32, len(body), at)
        bodies.append(body)
        at += len(body)
    return head + b"".join(bodies)


def write(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


# ---- Web page


def write_web(picture: Picture, out: Path) -> None:
    """What web/index.html and web/app.webmanifest name. iOS and Android cut the corners off, and Android
    may cut a maskable icon down to a circle with four fifths of its width."""
    write(out / "favicon.ico", ico([square(picture, side) for side in (16, 32)]))
    write(out / "apple-touch-icon.png", png(square(picture, 180)))
    for side in (192, 512):
        write(out / f"icon-{side}.png", png(square(picture, side)))
    write(out / "icon-maskable-512.png", png(square(picture, 512, room=410)))


# ---- Windows


def windows_sizes(picture: Picture) -> list[int]:
    """Only sizes that the picture fills. Windows scales them for the others, which looks better than a small
    picture with a wide edge."""
    return sorted({16, 32, picture.side, picture.side * 2, 256} | ({128} if 128 % picture.side == 0 else set()))


def write_windows(picture: Picture, path: Path) -> None:
    write(path, ico([square(picture, side) for side in windows_sizes(picture)]))


# ---- macOS


def rounded(rows: list[bytes], plate: float, radius: float) -> list[bytes]:
    """Cuts a square down to a plate with round corners in its middle. The outside is transparent."""
    side = len(rows)
    edge = (side - plate) / 2
    inner = plate / 2 - radius
    out = []
    for y in range(side):
        line = bytearray()
        for x in range(side):
            # How far the middle of the dot is from the edge, counted from the nearest corner centre.
            dx = max(abs(x + .5 - side / 2) - inner, 0)
            dy = max(abs(y + .5 - side / 2) - inner, 0)
            cover = min(max(radius - math.hypot(dx, dy) + .5, 0), 1) if edge > 0 or dx and dy else 1
            line += rows[y][x * 3:x * 3 + 3] + bytes((round(cover * 255),))
        out.append(bytes(line))
    return out


def mac_picture(picture: Picture, side: int) -> bytes:
    """One size of a macOS icon: a plate with round corners that takes up 824 of 1024, like those of other apps,
    covered by the picture. Recent systems would cut a square to this shape themselves, older ones show it as it is."""
    plate = side * 824 / 1024
    times = max(round(plate / picture.side), 1)
    if side <= 32 or picture.side * times > plate * 1.05:
        # Every dot counts here: rather no free space around the plate than a picture with its edges cut off.
        plate, times = side, side // picture.side
    rows = enlarged(picture, side, times) if times else reduced(picture, side)
    return png(rounded(rows, plate, plate * 185.4 / 824), 4)


def write_mac(picture: Picture, path: Path) -> bool:
    """Makes an .icns file with the tool of macOS. False on other systems, where nobody needs it."""
    iconutil = shutil.which("iconutil")
    if not iconutil:
        return False
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp) / "icon.iconset"
        for side in (16, 32, 128, 256, 512):
            write(folder / f"icon_{side}x{side}.png", mac_picture(picture, side))
            write(folder / f"icon_{side}x{side}@2x.png", mac_picture(picture, side * 2))
        path.parent.mkdir(parents=True, exist_ok=True)
        done = subprocess.run([iconutil, "--convert", "icns", "--output", str(path), str(folder)],
                              capture_output=True, text=True, encoding="utf-8", errors="replace", check=False)
    if done.returncode:
        raise IconError(f"iconutil 没有生成 {path}：{done.stderr.strip()}")
    return True


# ---- Android

ANDROID_DENSITIES = {"mdpi": 1, "hdpi": 1.5, "xhdpi": 2, "xxhdpi": 3, "xxxhdpi": 4}
ANDROID_ICON = """<?xml version="1.0" encoding="utf-8"?>
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@color/ic_launcher_background" />
    <foreground android:drawable="@mipmap/ic_launcher_foreground" />
</adaptive-icon>
"""
ANDROID_GROUND = """<?xml version="1.0" encoding="utf-8"?>
<resources>
    <color name="ic_launcher_background">#{:02X}{:02X}{:02X}</color>
</resources>
"""


def write_android(picture: Picture, res: Path) -> None:
    """An adaptive icon, which Android has since 8.0. The system cuts any shape out of the middle 72 of 108
    units, so the picture stays within those."""
    for density, scale in ANDROID_DENSITIES.items():
        rows = square(picture, round(108 * scale), room=round(72 * scale))
        write(res / f"mipmap-{density}" / "ic_launcher_foreground.png", png(rows))
    write(res / "mipmap-anydpi-v26" / "ic_launcher.xml", ANDROID_ICON.encode())
    write(res / "values" / "ic_launcher_background.xml", ANDROID_GROUND.format(*picture.ground).encode())


def main(argv=None) -> int:
    use_utf8_output()
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--out", type=Path, default=ROOT / "target" / "icons",
                        help="Folder for windows/, macos/ and android/ (default: target/icons/).")
    parser.add_argument("--dist", type=Path, default=ROOT / "dist",
                        help="Folder of the web page, whose icons go into icons/ (default: dist/).")
    parser.add_argument("--lf2", type=Path, metavar="FILE", help="Icon of Little Fighter 2, an .ico or .exe file.")
    parser.add_argument("--ntsd", type=Path, metavar="FILE", help="Icon of NTSD, a .zip, .exe or .ico file.")
    args = parser.parse_args(argv)

    missing = 0
    for name, source in sources().items():
        try:
            picture = load(name, getattr(args, name))
            if name == "lf2":
                write_web(picture, args.dist / "icons")
            write_windows(picture, args.out / "windows" / f"{name}.ico")
            write_android(picture, args.out / "android" / name / "res")
            mac = write_mac(picture, args.out / "macos" / f"{name}.icns")
        except IconError as err:
            missing += 1
            print(f"[ICONS] {source.label}图标没有生成：{err}", file=sys.stderr, flush=True)
            continue
        except OSError as err:
            # `target/` can be a link to a disk that is not there.
            print(f"[ICONS] 写不进输出目录：{err}。可以用 --out 和 --dist 换个位置", file=sys.stderr, flush=True)
            return 1
        written = f"{args.out} 和 {args.dist / 'icons'}" if name == "lf2" else args.out
        print(f"[ICONS] {source.label}图标：{picture.side}×{picture.side}，已写入 {written}"
              f"{'' if mac else '（没有 iconutil，不含 macOS 的）'}", flush=True)
    return 1 if missing else 0


if __name__ == "__main__":
    sys.exit(main())
