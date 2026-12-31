import argparse
import hashlib
import json
import math
import os
import re
import shutil
import struct
import subprocess
import sys
import time
from collections import deque
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import imageio_ffmpeg

try:
    import zstandard
except ImportError:
    zstandard = None

from console import use_utf8_output
from move_guide import build_characters, dat_to_pack, read_asset
from music import silent_tracks

ROOT = Path(__file__).resolve().parents[1]

# Canonical 64 stock LF2 v2.0a RT_BITMAP UI filenames (lowercase).
STOCK_UI_FILENAMES = (
    "back99_1.bmp", "back99_2.bmp", "back99_3.bmp", "bars.bmp",
    "battlemode.bmp", "battletroops.bmp", "charmenu.bmp",
    "cm1.bmp", "cm2.bmp", "cm3.bmp", "cm4.bmp", "cm5.bmp",
    "cma.bmp", "cma2.bmp", "cmc.bmp",
    "cs2.bmp", "cs3.bmp", "cs4.bmp", "cs5.bmp", "cs6.bmp",
    "demo.bmp", "ending.bmp", "frame.bmp",
    "lf2_cursor.bmp", "lf2_cursor2.bmp", "lose_dead.bmp",
    "menu_back1.bmp", "menu_back2.bmp", "menu_back3.bmp", "menu_back4.bmp",
    "menu_back5.bmp", "menu_back6.bmp", "menu_back7.bmp", "menu_back8.bmp",
    "menu_back9.bmp", "menu_back10.bmp", "menu_back11.bmp", "menu_back12.bmp",
    "menu_back13.bmp",
    "menu_clip.bmp", "menu_clip2.bmp", "menu_clip3.bmp", "menu_clip4.bmp",
    "menu_clip5.bmp", "menu_clip6.bmp", "menu_clip7.bmp", "menu_wait.bmp",
    "pause.bmp", "rface.bmp",
    "score_board1.bmp", "score_board2.bmp", "score_board3.bmp", "score_board4.bmp",
    "shadow1.bmp", "slogan.bmp", "spark.bmp",
    "win_alive.bmp", "win_dead.bmp",
    "words0.bmp", "words1.bmp", "words2.bmp", "words3.bmp", "words4.bmp", "words5.bmp",
)
STOCK_UI_STEM_TO_NAME = {Path(name).stem.upper(): name for name in STOCK_UI_FILENAMES}

SKIP_EXTENSIONS = frozenset((
    ".exe", ".dll", ".wma", ".mp3", ".mid", ".doc", ".url", ".htm", ".html",
    ".rar", ".zip", ".db",
))
SKIP_BASENAMES = frozenset(("thumbs.db", "desktop.ini", ".ds_store"))

EDITION_FAMILIES = {"ver1": "kate", "ver2": "kate", "ver3": "kate", "ntsd": "ntsd", "vanilla": "vanilla"}


def is_flipped_copy(name: str) -> bool:
    """Whether a lowercase file name is `<sheet>_mirror.bmp`, the sheet facing left.

    The engine flips the sheet itself. Other names may contain "mirror" as well, like the
    ice mirrors `mirror.bmp` and `mirror2.bmp` of NTSD, and are sheets of their own.
    """
    return name.endswith("_mirror.bmp")


def is_portrait(vpath: str) -> bool:
    """Whether the page shows this picture itself, for which a browser needs it uncompressed."""
    return vpath.startswith(("sprite/kate/", "sprite/sys/")) and vpath.endswith("_f.bmp")


def is_garbage(vpath: str) -> bool:
    """Whether the file at this lowercase path is one that Windows or macOS left behind."""
    return os.path.basename(vpath) in SKIP_BASENAMES or vpath.endswith(".db")


def packing_of(vpath: str) -> str:
    """How `Cas.put` has to pack the file at this lowercase path."""
    extension = os.path.splitext(vpath)[1]
    if extension == ".bmp":
        return "raw" if is_portrait(vpath) else "bmp"
    # The engine reads text such as control.txt as it is. Recordings are compressed already.
    return {".wav": "wav", ".dat": "dat"}.get(extension, "raw")


def dib_to_bmp(dib: bytes) -> bytes:
    """Wrap a Win32 RT_BITMAP DIB payload in a 14-byte BITMAPFILEHEADER."""
    if len(dib) < 12 or dib[:2] == b"BM":
        return dib
    bi_size = struct.unpack_from("<I", dib, 0)[0]
    if bi_size == 12:
        bpp = struct.unpack_from("<H", dib, 10)[0]
        palette_bytes = (1 << bpp) * 3 if bpp <= 8 else 0
    elif bi_size >= 40 and len(dib) >= 40:
        bpp = struct.unpack_from("<H", dib, 14)[0]
        comp = struct.unpack_from("<I", dib, 16)[0]
        clr_used = struct.unpack_from("<I", dib, 32)[0]
        if bpp <= 8:
            palette_bytes = (clr_used if clr_used > 0 else (1 << bpp)) * 4
        elif bi_size == 40 and comp == 3:
            palette_bytes = 12
        elif bi_size == 40 and comp == 6:
            palette_bytes = 16
        else:
            palette_bytes = clr_used * 4
    else:
        return dib
    bf_off_bits = 14 + bi_size + palette_bytes
    return struct.pack("<2sIHHI", b"BM", 14 + len(dib), 0, 0, bf_off_bits) + dib


def extract_pe_rt_bitmaps(pe: bytes) -> dict[str, bytes]:
    """Pure-Python Win32 PE .rsrc RT_BITMAP (type 2) extractor returning {lower.bmp: bmp_bytes}."""
    if len(pe) < 0x40 or pe[:2] != b"MZ":
        return {}
    pe_off = struct.unpack_from("<I", pe, 0x3C)[0]
    if pe_off + 24 > len(pe) or pe[pe_off:pe_off + 4] != b"PE\x00\x00":
        return {}
    _, num_sec, _, _, _, opt_sz, _ = struct.unpack_from("<HHIIIHH", pe, pe_off + 4)
    opt_off = pe_off + 24
    if opt_off + opt_sz > len(pe) or opt_sz < 112:
        return {}
    magic = struct.unpack_from("<H", pe, opt_off)[0]
    dd_off = opt_off + (96 if magic == 0x10B else 112 if magic == 0x20B else 0)
    if dd_off == opt_off or dd_off + 24 > opt_off + opt_sz:
        return {}
    num_rva = struct.unpack_from("<I", pe, dd_off - 4)[0]
    if num_rva <= 2:
        return {}
    rsrc_rva, rsrc_sz = struct.unpack_from("<II", pe, dd_off + 16)
    if not rsrc_rva or not rsrc_sz:
        return {}

    sec_off = opt_off + opt_sz
    sections = []
    for i in range(num_sec):
        so = sec_off + i * 40
        if so + 40 > len(pe):
            break
        vsize, vrva, raw_sz, raw_off = struct.unpack_from("<IIII", pe, so + 8)
        sections.append((vrva, max(vsize, raw_sz), raw_off, raw_sz))

    def rva_to_off(rva: int):
        for vrva, span, raw_off, raw_sz in sections:
            if vrva <= rva < vrva + span:
                off = raw_off + (rva - vrva)
                if 0 <= off < len(pe) and (rva - vrva) <= max(raw_sz, span):
                    return off
        return None

    rsrc_base = rva_to_off(rsrc_rva)
    if rsrc_base is None:
        return {}

    def dir_entries(off: int):
        if off < 0 or off + 16 > len(pe):
            return []
        n_named, n_id = struct.unpack_from("<HH", pe, off + 12)
        entries = []
        pos = off + 16
        for _ in range(n_named + n_id):
            if pos + 8 > len(pe):
                break
            entries.append(struct.unpack_from("<II", pe, pos))
            pos += 8
        return entries

    out: dict[str, bytes] = {}
    for type_id, type_sub in dir_entries(rsrc_base):
        if (type_id & 0x80000000) or type_id != 2 or not (type_sub & 0x80000000):
            continue
        for name_id, lang_sub in dir_entries(rsrc_base + (type_sub & 0x7FFFFFFF)):
            if name_id & 0x80000000:
                str_off = rsrc_base + (name_id & 0x7FFFFFFF)
                if str_off + 2 > len(pe):
                    continue
                n_chars = struct.unpack_from("<H", pe, str_off)[0]
                raw_name = pe[str_off + 2:str_off + 2 + n_chars * 2].decode("utf-16-le", errors="ignore").strip()
                stem = raw_name[:-4] if raw_name.lower().endswith(".bmp") else raw_name
                if not stem:
                    continue
                fname = STOCK_UI_STEM_TO_NAME.get(stem.upper(), f"{stem.lower()}.bmp")
            else:
                fname = f"{name_id}.bmp"

            leaf_off = None
            if lang_sub & 0x80000000:
                for _, cand in dir_entries(rsrc_base + (lang_sub & 0x7FFFFFFF)):
                    if not (cand & 0x80000000):
                        leaf_off = cand
                        break
            else:
                leaf_off = lang_sub
            if leaf_off is None or rsrc_base + leaf_off + 16 > len(pe):
                continue
            data_rva, data_sz = struct.unpack_from("<II", pe, rsrc_base + leaf_off)
            data_off = rva_to_off(data_rva)
            if data_off is None or data_sz < 12 or data_off + data_sz > len(pe):
                continue
            out[fname] = dib_to_bmp(pe[data_off:data_off + data_sz])
    return out


def find_vanilla_exe(vanilla_dir: Path) -> Path | None:
    if not vanilla_dir.is_dir():
        return None
    for entry in sorted(vanilla_dir.iterdir(), key=lambda p: p.name.lower()):
        if entry.is_file() and entry.name.lower() == "lf2.exe":
            return entry
    return None


def load_stock_ui_bitmaps(stock_ui_root: Path, vanilla_root: Path) -> tuple[dict[str, bytes], str]:
    """Load stock UI BMPs from resources/vanilla-ui or extract RT_BITMAPs from vanilla/lf2.exe."""
    if stock_ui_root.is_dir():
        bmps = {}
        for entry in sorted(stock_ui_root.iterdir(), key=lambda p: p.name.lower()):
            if entry.is_file() and entry.suffix.lower() == ".bmp":
                bmps[entry.name.lower()] = entry.read_bytes()
        if bmps:
            return bmps, "vanilla-ui"
    exe = find_vanilla_exe(vanilla_root)
    if exe is not None:
        bmps = extract_pe_rt_bitmaps(exe.read_bytes())
        if bmps:
            return bmps, f"pe:{exe.name}"
    return {}, "missing"


# Tells the engine that the samples of a WAV are differences. Without it they would be played as is.
DP1_MAGIC = b"DP1\0"


def wav_samples(wav: bytes) -> tuple[int, int, str] | None:
    """Start, end and `struct` code of the samples that `lf2-audio/src/wav.rs` takes for differences."""
    if len(wav) < 12 or wav[:4] != b"RIFF" or wav[8:12] != b"WAVE":
        return None
    pos, bits = 12, 16
    while pos + 8 <= len(wav):
        chunk, size = struct.unpack_from("<4sI", wav, pos)
        body = pos + 8
        end = min(body + size, len(wav))
        if chunk == b"fmt " and end - body >= 16:
            bits = struct.unpack_from("<H", wav, body + 14)[0]
        elif chunk == b"data":
            code = {8: "B", 16: "h"}.get(bits)
            return (body, end - (end - body) % (bits // 8), code) if code else None
        if chunk == b"\0\0\0\0" and size == 0:
            return None
        pos = body + size + (size & 1)
    return None


def delta_pcm_encode(wav: bytes) -> bytes:
    """Replaces every sample by its difference to the one before, losslessly, and marks the result.

    Both channels of a stereo sound form one sequence, because that is how the engine adds them up.
    """
    found = wav_samples(wav)
    if not found:
        return wav
    start, end, code = found
    layout = f"<{(end - start) // struct.calcsize(code)}{code}"
    samples = struct.unpack(layout, wav[start:end])
    unsigned = layout.upper()
    mask = 0xFF if code == "B" else 0xFFFF
    deltas = struct.pack(unsigned, *((b - a) & mask for a, b in zip((0, *samples), samples)))
    return DP1_MAGIC + wav[:start] + deltas + wav[end:]


def make_clean_058_wav() -> bytes:
    sr = 22050
    n = int(sr * 0.09)
    samples = bytearray()
    seed = 1234567
    for i in range(n):
        t = i / sr
        env = math.exp(-t * 42.0)
        seed = (1103515245 * seed + 12345) & 0x7fffffff
        noise = ((seed / 0x3fffffff) - 1.0) * 0.55
        tone = math.sin(2.0 * math.pi * (150.0 * math.exp(-t * 18.0)) * t) * 0.65
        val = max(-1.0, min(1.0, (noise + tone) * env * 0.7))
        samples += struct.pack("<h", int(val * 32767))
    data_sz = len(samples)
    hdr = struct.pack("<4sI4s4sIHHIIHH4sI",
                      b"RIFF", 36 + data_sz, b"WAVE",
                      b"fmt ", 16, 1, 1, sr, sr * 2, 2, 16,
                      b"data", data_sz)
    return hdr + bytes(samples)


def normalize_bmp_to_24bpp(raw: bytes, bmp_stats: dict | None = None) -> bytes:
    if bmp_stats is None:
        bmp_stats = {"already_24bpp": 0, "converted_rle8": 0, "converted_8bpp": 0, "converted_1bpp": 0, "converted_other": 0}
    if len(raw) < 26 or raw[:2] != b"BM":
        return raw
    off = struct.unpack_from("<I", raw, 10)[0]
    hdr_sz = struct.unpack_from("<I", raw, 14)[0]
    if hdr_sz == 12:
        w, h, planes, bpp = struct.unpack_from("<HHHH", raw, 18)
        comp = 0; clr_used = 0; pal_entry_sz = 3
    else:
        w, h, planes, bpp, comp, img_sz, xp, yp, clr_used, clr_imp = struct.unpack_from("<iiHHIIIIII", raw, 18)
        pal_entry_sz = 4

    if bpp == 24 and comp == 0 and h > 0 and hdr_sz == 40:
        bmp_stats["already_24bpp"] += 1
        return raw

    top_down = h < 0
    ah = abs(h)
    if w <= 0 or ah <= 0 or w > 8192 or ah > 8192:
        return raw

    if bpp == 8 and comp in (0, 1):
        avail_entries = max(0, (off - (14 + hdr_sz)) // pal_entry_sz)
        n_read = min(256, clr_used if clr_used > 0 else avail_entries, avail_entries)
        pal_bgra = bytearray(1024)
        base_pal = 14 + hdr_sz
        first_black = None
        remap = list(range(256))
        for i in range(n_read):
            po = base_pal + i * pal_entry_sz
            b, g, r = raw[po], raw[po + 1], raw[po + 2]
            pal_bgra[i * 4] = b
            pal_bgra[i * 4 + 1] = g
            pal_bgra[i * 4 + 2] = r
            pal_bgra[i * 4 + 3] = 0
            if b == 0 and g == 0 and r == 0:
                if first_black is None:
                    first_black = i
                else:
                    remap[i] = first_black
        for i in range(n_read, 256):
            if first_black is not None:
                remap[i] = first_black
        remap_bytes = bytes(remap)
        dst_stride = (w + 3) & ~3
        pad_bytes = b"\x00" * (dst_stride - w)

        if comp == 1:
            bmp_stats["converted_rle8"] += 1
            z_idx = remap[0]
            default_row = bytes([z_idx]) * w
            rows = [bytearray(default_row) for _ in range(ah)]
            x = 0; y = 0; p = off; n = len(raw)
            while p < n and y < ah:
                c = raw[p]; p += 1
                if c > 0:
                    if p >= n: break
                    idx = remap[raw[p]]; p += 1
                    end_x = w if (x + c > w) else (x + c)
                    if end_x > x:
                        by = (ah - 1 - y) if top_down else y
                        rows[by][x : end_x] = bytes([idx]) * (end_x - x)
                    x += c
                else:
                    if p >= n: break
                    e = raw[p]; p += 1
                    if e == 0:
                        x = 0; y += 1
                    elif e == 1:
                        break
                    elif e == 2:
                        if p + 1 >= n: break
                        dx = raw[p]; dy = raw[p + 1]; p += 2
                        x += dx; y += dy
                    else:
                        by = (ah - 1 - y) if top_down else y
                        row_buf = rows[by]
                        end_i = min(e, n - p)
                        for i in range(end_i):
                            xx = x + i
                            if xx < w:
                                row_buf[xx] = remap[raw[p + i]]
                        x += e
                        p += e + (e & 1)
            body = b"".join(bytes(r) + pad_bytes for r in rows)
        else:
            bmp_stats["converted_8bpp"] += 1
            src_stride = (w + 3) & ~3
            rows = [None] * ah
            z_fill = bytes([remap[0]])
            for y in range(ah):
                by = (ah - 1 - y) if top_down else y
                so = off + y * src_stride
                s = raw[so : so + w].translate(remap_bytes)
                if len(s) < w:
                    s = s + z_fill * (w - len(s))
                rows[by] = s + pad_bytes
            body = b"".join(rows)

        img_sz = len(body)
        hdr = struct.pack("<2sIHHI", b"BM", 54 + 1024 + img_sz, 0, 0, 54 + 1024) + struct.pack(
            "<IiiHHIIIIII", 40, w, ah, 1, 8, 0, img_sz, 2835, 2835, 256, 0
        )
        return hdr + bytes(pal_bgra) + body

    dst_stride = (w * 3 + 3) & ~3
    pad_bytes = b"\x00" * (dst_stride - w * 3)
    if bpp <= 4:
        max_pal = 1 << bpp
        avail_entries = max(0, (off - (14 + hdr_sz)) // pal_entry_sz)
        n_read = min(max_pal, clr_used if clr_used > 0 else avail_entries, avail_entries)
        pal_bgr = [b"\x00\x00\x00"] * max_pal
        base_pal = 14 + hdr_sz
        for i in range(n_read):
            po = base_pal + i * pal_entry_sz
            pal_bgr[i] = raw[po : po + 3]
        if bpp == 1 and comp == 0:
            bmp_stats["converted_1bpp"] += 1
            src_stride = ((w + 7) // 8 + 3) & ~3
            rows = [None] * ah
            p0, p1 = pal_bgr[0], pal_bgr[1]
            byte_lut = [b"".join(p1 if (byte >> (7 - bit)) & 1 else p0 for bit in range(8)) for byte in range(256)]
            full_bytes = w // 8
            rem_bits = w & 7
            for y in range(ah):
                by = (ah - 1 - y) if top_down else y
                so = off + y * src_stride
                parts = [byte_lut[raw[so + bi]] for bi in range(full_bytes) if so + bi < len(raw)]
                if rem_bits and so + full_bytes < len(raw):
                    bval = raw[so + full_bytes]
                    parts.append(b"".join(p1 if (bval >> (7 - bit)) & 1 else p0 for bit in range(rem_bits)))
                row_bytes = b"".join(parts)
                if len(row_bytes) < w * 3:
                    row_bytes += p0 * (w - len(row_bytes) // 3)
                rows[by] = row_bytes[:w * 3] + pad_bytes
            body = b"".join(rows)
        elif bpp == 4 and comp == 0:
            bmp_stats["converted_other"] += 1
            src_stride = ((w + 1) // 2 + 3) & ~3
            byte_lut = [pal_bgr[b >> 4] + pal_bgr[b & 0x0F] for b in range(256)]
            rows = [None] * ah
            n_bytes = (w + 1) // 2
            for y in range(ah):
                by = (ah - 1 - y) if top_down else y
                so = off + y * src_stride
                s = raw[so : so + n_bytes]
                row_bytes = b"".join(byte_lut[b] for b in s)[:w * 3]
                if len(row_bytes) < w * 3:
                    row_bytes += pal_bgr[0] * (w - len(row_bytes) // 3)
                rows[by] = row_bytes + pad_bytes
            body = b"".join(rows)
        else:
            return raw
    elif bpp == 24 and comp == 0:
        bmp_stats["converted_other"] += 1
        src_stride = (w * 3 + 3) & ~3
        rows = [None] * ah
        for y in range(ah):
            by = (ah - 1 - y) if top_down else y
            so = off + y * src_stride
            row_bytes = raw[so : so + w * 3]
            if len(row_bytes) < w * 3:
                row_bytes += b"\x00" * (w * 3 - len(row_bytes))
            rows[by] = row_bytes + pad_bytes
        body = b"".join(rows)
    elif bpp == 32 and comp in (0, 3):
        bmp_stats["converted_other"] += 1
        src_stride = w * 4
        rows = [None] * ah
        for y in range(ah):
            by = (ah - 1 - y) if top_down else y
            so = off + y * src_stride
            row_buf = bytearray(w * 3)
            for x in range(w):
                px = so + x * 4
                if px + 2 < len(raw):
                    row_buf[x*3 : x*3+3] = raw[px : px+3]
            rows[by] = bytes(row_buf) + pad_bytes
        body = b"".join(rows)
    else:
        return raw

    img_sz = len(body)
    hdr = struct.pack("<2sIHHI", b"BM", 54 + img_sz, 0, 0, 54) + struct.pack(
        "<IiiHHIIIIII", 40, w, ah, 1, 24, 0, img_sz, 2835, 2835, 0, 0
    )
    return hdr + body


def polish_kate_v091_menu_clip(raw: bytes, bmp_stats: dict | None = None) -> bytes:
    """Cleanly convert V0.91 MENU_CLIP.bmp exterior navy RGB(16,32,96) background to RGB(0,0,0) color-key
    while preserving Pikachu-Hat Kate's black ear tips/eyes/outline inside logo (0..524, 0..142) as RGB(6,6,12)
    and keeping opaque navy interior inside dialog boxes!"""
    norm = bytearray(normalize_bmp_to_24bpp(raw, bmp_stats))
    off = struct.unpack_from("<I", norm, 10)[0]
    w, h, _, bpp, comp = struct.unpack_from("<iiHHI", norm, 18)
    if bpp != 24 or comp != 0:
        return bytes(norm)
    stride = (w * 3 + 3) & ~3
    bg_b, bg_g, bg_r = norm[off + (h - 1) * stride], norm[off + (h - 1) * stride + 1], norm[off + (h - 1) * stride + 2]

    for y in range(24, min(h, 142)):
        by = h - 1 - y
        row_o = off + by * stride
        for x in range(0, min(w, 525)):
            o = row_o + x * 3
            if norm[o] == 0 and norm[o + 1] == 0 and norm[o + 2] == 0:
                norm[o] = 12; norm[o + 1] = 6; norm[o + 2] = 6

    vis = bytearray(w * h)
    q = deque()
    def is_bg(x, y):
        by = h - 1 - y
        o = off + by * stride + x * 3
        return (abs(norm[o] - bg_b) + abs(norm[o + 1] - bg_g) + abs(norm[o + 2] - bg_r)) <= 8

    for x in range(w):
        for sy in (0, h - 1):
            if not vis[sy * w + x] and is_bg(x, sy):
                vis[sy * w + x] = 1; q.append((x, sy))
    for y in range(h):
        for sx in (0, w - 1):
            if not vis[y * w + sx] and is_bg(sx, y):
                vis[y * w + sx] = 1; q.append((sx, y))

    while q:
        x, y = q.popleft()
        by = h - 1 - y
        o = off + by * stride + x * 3
        norm[o] = 0; norm[o + 1] = 0; norm[o + 2] = 0
        for nx, ny in ((x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)):
            if 0 <= nx < w and 0 <= ny < h:
                idx = ny * w + nx
                if not vis[idx] and is_bg(nx, ny):
                    vis[idx] = 1
                    q.append((nx, ny))
    for y in range(0, min(h, 142)):
        by = h - 1 - y
        row_o = off + by * stride
        for x in range(0, min(w, 525)):
            o = row_o + x * 3
            if (abs(norm[o] - bg_b) + abs(norm[o + 1] - bg_g) + abs(norm[o + 2] - bg_r)) <= 8:
                norm[o] = 0; norm[o + 1] = 0; norm[o + 2] = 0
    return bytes(norm)


def strip_ntsd_grid_green(raw: bytes, max_y: int = 410, bmp_stats: dict | None = None) -> bytes:
    """Zero pure RGB(0,255,0) sprite-sheet alignment grid lines in NTSD MENU_CLIP*.bmp (y < max_y)."""
    norm = bytearray(normalize_bmp_to_24bpp(raw, bmp_stats))
    off = struct.unpack_from("<I", norm, 10)[0]
    w, h, _, bpp, comp = struct.unpack_from("<iiHHI", norm, 18)
    if bpp == 24 and comp == 0:
        stride = (w * 3 + 3) & ~3
        for y in range(0, min(h, max_y)):
            by = h - 1 - y
            ro = off + by * stride
            for x in range(w):
                o = ro + x * 3
                if norm[o] < 10 and norm[o + 1] > 240 and norm[o + 2] < 10:
                    norm[o] = 0; norm[o + 1] = 0; norm[o + 2] = 0
    elif bpp == 8 and comp == 0:
        black_idx = 0
        green_idxs = set()
        for i in range(256):
            po = 54 + i * 4
            b, g, r = norm[po], norm[po + 1], norm[po + 2]
            if b == 0 and g == 0 and r == 0:
                black_idx = i
            elif b < 10 and g > 240 and r < 10:
                green_idxs.add(i)
        if green_idxs:
            stride = (w + 3) & ~3
            for y in range(0, min(h, max_y)):
                by = h - 1 - y
                ro = off + by * stride
                for x in range(w):
                    if norm[ro + x] in green_idxs:
                        norm[ro + x] = black_idx
    return bytes(norm)


def apply_overrides(cas: "Cas", folder: Path, edition: str, files: dict) -> int:
    """Replaces pictures of an edition by the ones kept in `folder/<edition>/`, and returns how many.

    A picture lies there under the path it has in the game, such as `sprite/sys/davis_f.bmp`, and
    is packed like the one it replaces. Only pictures that the edition already has can be replaced:
    a misspelled path would otherwise add a file that nothing shows. Data and sounds are left out
    on purpose, so that nothing kept there can change how a match goes. Other files, such as notes
    on where the pictures come from, are ignored.
    """
    root = folder / edition
    if not root.is_dir():
        return 0
    pictures = {}
    for path in sorted(root.rglob("*")):
        vpath = path.relative_to(root).as_posix().lower()
        if path.is_file() and vpath.endswith(".bmp") and not is_garbage(vpath):
            pictures[vpath] = path
    if unknown := sorted(set(pictures) - set(files)):
        sys.exit(f"{root} 里有 {edition} 没有的贴图，只能替换已有的文件：\n" + "\n".join(unknown))
    for vpath, path in pictures.items():
        raw = path.read_bytes()
        if raw[:2] != b"BM":
            sys.exit(f"{path} 不是 BMP 位图。")
        files[vpath] = cas.put(normalize_bmp_to_24bpp(raw), ".bmp", packing_of(vpath))
    return len(pictures)


class Cas:
    """The files in `dist/cas/`, named after their content and written by several threads."""

    def __init__(self, folder: Path, compress_mode: str):
        self.folder = folder
        self.compress_mode = compress_mode
        self.entries = {}
        self.names = set()
        self.pool = ThreadPoolExecutor(os.cpu_count())
        self.unfinished = []

    def put(self, raw: bytes, ext: str, kind: str = "raw") -> dict:
        """Returns the manifest entry of `raw`, which is empty until `finish` has run."""
        key = (kind, ext, hashlib.sha256(raw).digest())
        if key not in self.entries:
            self.entries[key] = {}
            self.unfinished.append(self.pool.submit(self._write, self.entries[key], raw, ext, kind))
        return self.entries[key]

    def finish(self):
        while self.unfinished:
            self.unfinished.pop().result()

    def _write(self, entry: dict, raw: bytes, ext: str, kind: str):
        # Named after the content before packing, so that a file is recognized in every build.
        name = hashlib.sha256(raw).hexdigest()[:20]
        if kind == "raw" or self.compress_mode == "none":
            codec, unpacked, blob = "raw", raw, raw
            name += ext
        else:
            codec, unpacked = {
                "dat": lambda: ("plain-zstd-dat", dat_to_pack(raw)),
                "wav": lambda: ("dpcm-zstd-wav", delta_pcm_encode(raw)),
                "bmp": lambda: ("zstd-bmp", raw),
            }[kind]()
            # A compressor must not be shared between threads.
            blob = zstandard.ZstdCompressor(level=19).compress(unpacked)
            # Browsers keep a blob forever, so another compressor has to give it another name.
            name += f"-{hashlib.sha256(blob).hexdigest()[:8]}{ext}.zst"
        self.names.add(name)
        target = self.folder / name
        # A size that differs is what an interrupted build leaves behind.
        if not target.is_file() or target.stat().st_size != len(blob):
            target.write_bytes(blob)
        entry.update({
            "url": f"cas/{name}",
            "size": len(unpacked),
            "compressedSize": len(blob),
            "codec": codec,
            "sha256": hashlib.sha256(blob).hexdigest(),
        })

    def remove_stale(self) -> int:
        """Removes the files that this build did not write, and returns how many."""
        removed = 0
        for path in self.folder.iterdir():
            if path.name not in self.names:
                try:
                    path.unlink()
                    removed += 1
                except OSError:
                    pass
        return removed


COMMENT = re.compile(r"(?m)(?<!\S)#.*")
OBJECT_FILE = re.compile(r"\bfile:\s*(\S+)")
MEDIA_FILE = re.compile(r"[^\s:#<>]+\.(?:bmp|wav)\b", re.I)
# The tracks that objects of the Kate editions play, as in `is_kate_music_track_path` of `lf2-audio`.
MUSIC_TRACK = re.compile(r"data/(?:m_(?!(?:none|join|ok|cancel|pass|end)\.wav$)|mn|mg)")


def guest_paths(files: dict, family: str, dist_root: Path) -> list[str]:
    """What another edition needs to borrow the objects of this one, out of `files`.

    That is `data.txt`, the data of all objects in its table, and the pictures and sounds that they
    name, one object after the other. Arenas, stages and the pictures of the menus belong to the
    edition that is played, and so does the music. Data may name files that an edition never had.
    """
    def read(path):
        return COMMENT.sub("", read_asset(files, dist_root, path, family))

    def known(names):
        paths = (name.replace("\\", "/").lower() for name in names)
        return [path for path in paths if path in files]

    table = "data/data.txt"
    objects = read(table).partition("<object>")[2].partition("<object_end>")[0]
    data = known(OBJECT_FILE.findall(objects))
    media = (path for name in data for path in known(MEDIA_FILE.findall(read(name))))
    return list(dict.fromkeys((*known([table]), *data, *(path for path in media if not MUSIC_TRACK.match(path)))))


def write_guest_list(dist_root: Path, edition: str, family: str, files: dict) -> dict:
    """Writes what `edition` lends to others and returns its part of the report.

    It only names paths. Where the files are is up to the manifest, which has to be there as well.
    """
    paths = guest_paths(files, family, dist_root)
    folder = dist_root / "guests"
    folder.mkdir(exist_ok=True)
    text = json.dumps({"edition": edition, "family": family, "paths": paths}, ensure_ascii=False)
    (folder / f"{edition}.json").write_text(text, encoding="utf-8")
    size = sum(files[path]["compressedSize"] for path in paths)
    return {"guestFileCount": len(paths), "guestCompressedMB": round(size / (1024 * 1024), 2)}


def write_manifest(dist_root: Path, cas: Cas, edition: str, family: str, files: dict, bgm: dict, silent: dict) -> dict:
    """Writes the manifest and the guest list of one edition and returns its part of the report."""
    cas.finish()
    characters = build_characters(files, family, dist_root)
    manifest = {
        "edition": edition,
        "family": family,
        "fileCount": len(files),
        "compression": cas.compress_mode,
        "totalBytes": sum(x["size"] for x in files.values()),
        "compressedBytes": sum(x["compressedSize"] for x in files.values()),
        "bgm": bgm,
        "silentBgm": silent,
        "characters": characters,
        "files": files,
    }
    with open(dist_root / "manifests" / f"{edition}.json", "w", encoding="utf-8") as mf:
        json.dump(manifest, mf, ensure_ascii=False)
    return {
        "family": family,
        "fileCount": len(files),
        "totalMB": round(manifest["totalBytes"] / (1024 * 1024), 2),
        "compressedMB": round(manifest["compressedBytes"] / (1024 * 1024), 2),
        "characterCount": len([c for c in characters if c["id"] != 0 and c["id"] != 99]),
        **write_guest_list(dist_root, edition, family, files),
    }


def write_report(dist_root: Path, cas: Cas, started: float, details: dict, editions: dict):
    """Drops what no manifest names any more, then writes and prints the summary."""
    removed = cas.remove_stale()
    sizes = [path.stat().st_size for path in cas.folder.iterdir()]
    report = {
        "compressionMode": cas.compress_mode,
        "casUniqueFiles": len(sizes),
        "casTotalMB": round(sum(sizes) / (1024 * 1024), 2),
        "removedStaleCas": removed,
        **details,
        "editions": editions,
        "elapsedSec": round(time.time() - started, 2),
    }
    with open(dist_root / "asset_report.json", "w", encoding="utf-8") as rf:
        json.dump(report, rf, ensure_ascii=False, indent=2)
    print(json.dumps(report, ensure_ascii=True))


def read_manifests(dist_root: Path) -> dict[str, dict]:
    """The manifests of a `dist/` that is there already."""
    manifests = {}
    for edition in EDITION_FAMILIES:
        path = dist_root / "manifests" / f"{edition}.json"
        if not path.is_file():
            sys.exit(f"缺少清单 {path}，请先完整打包一次。")
        manifests[edition] = json.loads(path.read_text(encoding="utf-8"))
    return manifests


def list_guests_in_place(dist_root: Path):
    """Writes the guest lists of the `dist/` that is there, and leaves everything else as it is."""
    for edition, manifest in read_manifests(dist_root).items():
        counts = write_guest_list(dist_root, edition, manifest["family"], manifest["files"])
        print(f"guests/{edition}.json：{counts['guestFileCount']} 个文件，{counts['guestCompressedMB']} MB")


def override_in_place(dist_root: Path, overrides: Path, started: float):
    """Replaces pictures in the `dist/` that is there, whether it is compressed or not.

    For those who have neither the original files nor an uncompressed build. Everything else stays
    as it is, apart from the characters in the manifests, which are read from the files again.
    """
    manifests = read_manifests(dist_root)
    modes = {manifest.get("compression", "none") for manifest in manifests.values()}
    if len(modes) != 1:
        sys.exit("五份清单的压缩方式不一致，请重新完整打包。")
    compress_mode = modes.pop()
    if compress_mode == "zstd" and zstandard is None:
        sys.exit("压缩资源需要 Python 包 zstandard，请运行 python -m pip install -r requirements.txt。")

    cas = Cas(dist_root / "cas", compress_mode)
    replaced = set()
    counts = {}
    for edition, manifest in manifests.items():
        before = {vpath: entry["url"] for vpath, entry in manifest["files"].items()}
        counts[edition] = apply_overrides(cas, overrides, edition, manifest["files"])
        cas.finish()
        replaced |= {before[vpath] for vpath, entry in manifest["files"].items() if entry["url"] != before[vpath]}
    if not any(counts.values()):
        sys.exit(f"{overrides} 里没有可以替换的贴图，见 docs/resources.md。")
    editions = {
        edition: write_manifest(
            dist_root, cas, edition, manifest["family"], manifest["files"], manifest["bgm"], manifest["silentBgm"])
        for edition, manifest in manifests.items()
    }
    # Only what was replaced may go, and only if no edition shows it any more.
    named = {entry["url"] for manifest in manifests.values() for entry in manifest["files"].values()}
    removed = 0
    for url in sorted(replaced - named):
        (dist_root / url).unlink(missing_ok=True)
        removed += 1

    report_path = dist_root / "asset_report.json"
    report = json.loads(report_path.read_text(encoding="utf-8")) if report_path.is_file() else {}
    sizes = [path.stat().st_size for path in cas.folder.iterdir()]
    report.update({
        "compressionMode": compress_mode,
        "casUniqueFiles": len(sizes),
        "casTotalMB": round(sum(sizes) / (1024 * 1024), 2),
        "removedStaleCas": removed,
        "overriddenFiles": {edition: count for edition, count in counts.items() if count},
        "editions": editions,
        "elapsedSec": round(time.time() - started, 2),
    })
    report_path.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps(report, ensure_ascii=True))


def pack_from_dist(source: Path, dist_root: Path, overrides: Path, compress_mode: str, started: float):
    """Packs an uncompressed `dist/` again, for those who no longer have the original files.

    The result is the same as from the original files, because an uncompressed `cas/` holds
    exactly what `Cas.put` is given when it is built. `.dat` files do not survive compression as
    they were, so that a compressed `dist/` is no source, and the source is never written to.
    """
    if source == dist_root.resolve():
        sys.exit("--from-dist 不能指向正在写入的 dist/，请先把它移到别处。")
    manifests = {}
    for edition in EDITION_FAMILIES:
        path = source / "manifests" / f"{edition}.json"
        if not path.is_file():
            sys.exit(f"缺少清单 {path}")
        manifests[edition] = json.loads(path.read_text(encoding="utf-8"))
        if any(entry.get("codec", "raw") != "raw" for entry in manifests[edition]["files"].values()):
            sys.exit(f"{path} 已经压缩过，只能从未压缩的 dist/ 重新打包。")
    # Before anything is written, so that a damaged source does not leave half a build.
    for url in sorted({entry["url"] for m in manifests.values() for entry in m["files"].values()}):
        path = source / url
        if not path.is_file():
            sys.exit(f"缺少资源 {path}")
        if hashlib.sha256(path.read_bytes()).hexdigest()[:20] != path.stem:
            sys.exit(f"{path} 的内容与文件名里的摘要不符，资源已损坏。")

    cas = Cas(dist_root / "cas", compress_mode)
    for folder in ("cas", "manifests"):
        (dist_root / folder).mkdir(parents=True, exist_ok=True)
    garbage = 0
    editions = {}
    overridden = {}
    for edition, manifest in manifests.items():
        files = {}
        for vpath, entry in manifest["files"].items():
            extension = os.path.splitext(vpath)[1]
            if is_garbage(vpath) or extension in SKIP_EXTENSIONS:
                garbage += is_garbage(vpath)
                continue
            files[vpath] = cas.put((source / entry["url"]).read_bytes(), extension or ".bin", packing_of(vpath))
        overridden[edition] = apply_overrides(cas, overrides, edition, files)
        music = {*manifest["bgm"].values(), *manifest["silentBgm"], *filter(None, manifest["silentBgm"].values())}
        for track in sorted(music):
            target = dist_root / track
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(source / track, target)
        editions[edition] = write_manifest(
            dist_root, cas, edition, manifest["family"], files, manifest["bgm"], manifest["silentBgm"])
    if (source / "movesheet.png").is_file():
        shutil.copy2(source / "movesheet.png", dist_root)
    write_report(dist_root, cas, started, {
        "source": "dist",
        "skippedGarbageCount": garbage,
        "overriddenFiles": {edition: count for edition, count in overridden.items() if count},
    }, editions)


def main(argv=None):
    use_utf8_output()
    t0 = time.time()

    parser = argparse.ArgumentParser(description="Build content-addressed LF2 Web asset manifests.")
    parser.add_argument(
        "--compress",
        default=os.environ.get("LF2_ASSET_COMPRESS", "").strip().lower() or "zstd",
        help="zstd or none, for lossless compression (default: LF2_ASSET_COMPRESS, or zstd)",
    )
    parser.add_argument(
        "--from-dist", type=Path, metavar="DIR",
        help="pack the files of an uncompressed dist/ elsewhere again, instead of the original resources",
    )
    parser.add_argument(
        "--overrides-only", action="store_true",
        help="only replace pictures in the dist/ that is there by those in resources/overrides/",
    )
    parser.add_argument(
        "--guests-only", action="store_true",
        help="only list what each edition of the dist/ that is there lends to others, in guests/",
    )
    options = parser.parse_args(argv)
    if options.guests_only:
        if options.from_dist or options.overrides_only:
            parser.error("--guests-only only adds to the dist/ that is there, without other actions")
        return list_guests_in_place(ROOT / "dist")
    resources = Path(os.environ.get("LF2_RESOURCES", ROOT / "resources")).expanduser().resolve()
    overrides = resources / "overrides"
    if options.overrides_only:
        if options.from_dist:
            parser.error("--overrides-only changes the dist/ that is there, without --from-dist")
        return override_in_place(ROOT / "dist", overrides, t0)
    compress_mode = options.compress
    if compress_mode not in ("none", "zstd"):
        parser.error(f"unknown compression {compress_mode!r}, use zstd or none")
    if compress_mode == "zstd" and zstandard is None:
        sys.exit("压缩资源需要 Python 包 zstandard，请运行 python -m pip install -r requirements.txt。\n"
                 "确实不想压缩时，显式传入 --compress none。")
    if options.from_dist:
        return pack_from_dist(options.from_dist.expanduser().resolve(), ROOT / "dist", overrides, compress_mode, t0)

    kate_v100_root = resources / "kate"
    kate_v091_rsrc = resources / "kate-ui"
    vanilla_root = resources / "vanilla"
    ntsd_root = resources / "ntsd"
    ntsd_rsrc = resources / "ntsd-ui"
    stock_ui_root = resources / "vanilla-ui"
    dist_root = ROOT / "dist"

    # Validate all editions before writing manifests or collecting stale CAS entries.
    game_dirs = [vanilla_root, ntsd_root] + [kate_v100_root / f"LF2_Kate_Ver{i}" for i in (1, 2, 3)]
    ui_dirs = [ntsd_rsrc] + [kate_v091_rsrc / f"rsrc_ver{i}" for i in (1, 2, 3)]
    missing = [d / "data/data.txt" for d in game_dirs if not (d / "data/data.txt").is_file()]
    stock_ui_bitmaps, stock_ui_source = load_stock_ui_bitmaps(stock_ui_root, vanilla_root)
    if not stock_ui_bitmaps:
        missing.append(stock_ui_root)
    missing += [d for d in ui_dirs if not d.is_dir() or not any(
        f.is_file() and f.suffix.lower() == ".bmp" for f in d.iterdir()
    )]
    if missing:
        sys.exit("缺少游戏数据或 UI 位图，请参阅 docs/resources.md。\n" + "\n".join(map(str, missing)))

    cas_dir = os.path.join(dist_root, "cas")
    man_dir = os.path.join(dist_root, "manifests")
    bgm_dir = os.path.join(dist_root, "bgm")

    os.makedirs(cas_dir, exist_ok=True)
    os.makedirs(man_dir, exist_ok=True)
    os.makedirs(bgm_dir, exist_ok=True)

    bmp_stats = {"already_24bpp": 0, "converted_rle8": 0, "converted_8bpp": 0, "converted_1bpp": 0, "converted_other": 0}
    bmp_memo = {}
    cas = Cas(Path(cas_dir), compress_mode)

    def put_bmp_cas(raw: bytes, kind: str = "bmp"):
        key = (kind, hashlib.sha256(raw).digest())
        if key not in bmp_memo:
            bmp_memo[key] = cas.put(normalize_bmp_to_24bpp(raw, bmp_stats), ".bmp", kind)
        return bmp_memo[key]

    def put_polished_bmp_cas(polished_bytes: bytes):
        return cas.put(polished_bytes, ".bmp", "bmp")

    # 1. Build base stock LF2 v2.0a UI entries (from resources/vanilla-ui or vanilla/lf2.exe PE fallback)
    stock_ui_entries = {}
    for fname in sorted(stock_ui_bitmaps):
        stock_ui_entries[f"data/ui/{fname}"] = put_bmp_cas(stock_ui_bitmaps[fname])

    # 2. Build Kate V0.91 custom embedded UI overlays for Ver1, Ver2, Ver3.
    kate_ui_by_ver = {}
    for vk in ("ver1", "ver2", "ver3"):
        ui_map = dict(stock_ui_entries)
        rdir = os.path.join(kate_v091_rsrc, f"rsrc_{vk}")
        for f in sorted(os.listdir(rdir)):
            if not f.lower().endswith(".bmp"):
                continue
            stem_up = os.path.splitext(f)[0].upper()
            if stem_up in ("MENU_CLIP3", "WORDS0", "WORDS1", "WORDS2", "WORDS3", "WORDS4", "WORDS5"):
                continue
            raw = open(os.path.join(rdir, f), "rb").read()
            vpath = f"data/ui/{f.lower()}"
            if stem_up == "MENU_CLIP":
                ui_map[vpath] = put_polished_bmp_cas(polish_kate_v091_menu_clip(raw, bmp_stats))
            else:
                ui_map[vpath] = put_bmp_cas(raw)
        kate_ui_by_ver[vk] = ui_map

    # 3. Build Naruto NTSD 2.4 custom embedded UI overlay.
    ntsd_ui_entries = dict(stock_ui_entries)
    for f in sorted(os.listdir(ntsd_rsrc)):
        if not f.lower().endswith(".bmp"):
            continue
        stem_up = os.path.splitext(f)[0].upper()
        raw = open(os.path.join(ntsd_rsrc, f), "rb").read()
        vpath = f"data/ui/{f.lower()}"
        if stem_up in ("MENU_CLIP", "MENU_CLIP3", "MENU_CLIP5"):
            ntsd_ui_entries[vpath] = put_polished_bmp_cas(
                strip_ntsd_grid_green(raw, 410 if stem_up == "MENU_CLIP3" else 600, bmp_stats)
            )
        else:
            ntsd_ui_entries[vpath] = put_bmp_cas(raw)

    # 4. Transcode WMA BGM tracks per game family -> dist/bgm/{vanilla,kate,ntsd}/*.mp3
    ffmpeg_exe = imageio_ffmpeg.get_ffmpeg_exe()
    def transcode_bgm_dir(src_bgm_dir: str, family_sub: str):
        out_sub_dir = os.path.join(bgm_dir, family_sub)
        os.makedirs(out_sub_dir, exist_ok=True)
        tracks = {}
        if not os.path.exists(src_bgm_dir):
            return tracks
        for f in sorted(os.listdir(src_bgm_dir)):
            if f.lower().endswith(".wma"):
                stem = os.path.splitext(f)[0].lower()
                out_mp3 = os.path.join(out_sub_dir, f"{stem}.mp3")
                if not os.path.exists(out_mp3) or os.path.getmtime(os.path.join(src_bgm_dir, f)) > os.path.getmtime(out_mp3):
                    subprocess.run([
                        ffmpeg_exe, "-y", "-i", os.path.join(src_bgm_dir, f),
                        "-vn", "-ac", "2", "-ar", "44100", "-b:a", "128k", out_mp3
                    ], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                rel_mp3 = f"bgm/{family_sub}/{stem}.mp3"
                tracks[f"bgm/{stem}.wma"] = rel_mp3
                tracks[f"data/{stem}.wma"] = rel_mp3
        return tracks

    bgm_by_family = {
        "kate":    transcode_bgm_dir(os.path.join(kate_v100_root, "LF2_Kate_Ver3", "bgm"), "kate"),
        "ntsd":    transcode_bgm_dir(os.path.join(ntsd_root, "bgm"), "ntsd"),
        "vanilla": transcode_bgm_dir(os.path.join(vanilla_root, "bgm"), "vanilla"),
    }

    kate_silence = silent_tracks(dist_root, bgm_by_family["kate"], bgm_by_family["vanilla"])

    movesheet_src = os.path.join(kate_v100_root, "凱特大改版招式表.png")
    if os.path.exists(movesheet_src):
        shutil.copy2(movesheet_src, os.path.join(dist_root, "movesheet.png"))

    editions = [
        ("ver1",    "kate",    os.path.join(kate_v100_root, "LF2_Kate_Ver1"), kate_ui_by_ver["ver1"]),
        ("ver2",    "kate",    os.path.join(kate_v100_root, "LF2_Kate_Ver2"), kate_ui_by_ver["ver2"]),
        ("ver3",    "kate",    os.path.join(kate_v100_root, "LF2_Kate_Ver3"), kate_ui_by_ver["ver3"]),
        ("ntsd",    "ntsd",    ntsd_root,                                     ntsd_ui_entries),
        ("vanilla", "vanilla", vanilla_root,                                  stock_ui_entries),
    ]

    quarantined = []
    skipped_mirrors = 0
    skipped_garbage = 0
    editions_meta = {}
    overridden = {}

    for ver_key, family, vdir, base_ui_map in editions:
        files_map = dict(base_ui_map)
        for dp, dn, fn in os.walk(vdir):
            rel_dp = os.path.relpath(dp, vdir).replace("\\", "/").lower()
            if rel_dp.startswith("stuff"):
                continue
            for f in fn:
                fp = os.path.join(dp, f)
                rel = os.path.relpath(fp, vdir).replace("\\", "/")
                vpath = rel.lower()
                base = os.path.basename(vpath)
                ext = os.path.splitext(vpath)[1]
                if is_garbage(vpath) or ext in SKIP_EXTENSIONS:
                    skipped_garbage += is_garbage(vpath)
                    continue
                if is_flipped_copy(base):
                    skipped_mirrors += 1
                    continue
                raw = open(fp, "rb").read()
                if raw[:2] == b"MZ" or raw[:4] == b"\x7fELF":
                    quarantined.append({"edition": ver_key, "path": rel, "bytes": len(raw)})
                    if vpath == "data/058.wav":
                        files_map[vpath] = cas.put(make_clean_058_wav(), ".wav", "wav")
                    continue
                if ext == ".bmp":
                    if raw[:2] != b"BM":
                        quarantined.append({"edition": ver_key, "path": rel, "bytes": len(raw)})
                        continue
                    files_map[vpath] = put_bmp_cas(raw, packing_of(vpath))
                    continue
                if ext == ".wav":
                    if raw[:4] != b"RIFF" or raw[8:12] != b"WAVE":
                        quarantined.append({"edition": ver_key, "path": rel, "bytes": len(raw)})
                        continue
                files_map[vpath] = cas.put(raw, ext or ".bin", packing_of(vpath))

        overridden[ver_key] = apply_overrides(cas, overrides, ver_key, files_map)
        editions_meta[ver_key] = write_manifest(
            ROOT / "dist", cas, ver_key, family, files_map,
            bgm_by_family[family], kate_silence if family == "kate" else {})

    write_report(dist_root, cas, t0, {
        "stockUiSource": stock_ui_source,
        "bmpNormalization": bmp_stats,
        "bgmFamilies": {k: len(v) // 2 for k, v in bgm_by_family.items()},
        "quarantinedCount": len(quarantined),
        "skippedMirrorsCount": skipped_mirrors,
        "skippedGarbageCount": skipped_garbage,
        "overriddenFiles": {edition: count for edition, count in overridden.items() if count},
    }, editions_meta)


if __name__ == "__main__":
    main()
