import argparse
import hashlib
import json
import math
import os
import shutil
import struct
import subprocess
import sys
import time
from collections import deque
from pathlib import Path
import imageio_ffmpeg

try:
    import zstandard
except ImportError:
    zstandard = None

from console import use_utf8_output
from move_guide import KEY as DAT_CIPHER_KEY, build_characters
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
    ".exe", ".dll", ".wma", ".mp3", ".doc", ".url", ".htm", ".html",
    ".rar", ".zip", ".db",
))
SKIP_BASENAMES = frozenset(("thumbs.db", "desktop.ini", ".ds_store"))


def is_flipped_copy(name: str) -> bool:
    """Whether a lowercase file name is `<sheet>_mirror.bmp`, the sheet facing left.

    The engine flips the sheet itself. Other names may contain "mirror" as well, like the
    ice mirrors `mirror.bmp` and `mirror2.bmp` of NTSD, and are sheets of their own.
    """
    return name.endswith("_mirror.bmp")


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


def decrypt_dat_to_plain(raw: bytes) -> bytes:
    """Strip LF2's 123-byte header + 37-byte additive stream cipher for lossless Zstd packing."""
    if any(k in raw[:512] for k in (b"<bmp_begin>", b"<stage>", b"<object>", b"layer:")):
        return raw
    if len(raw) <= 123:
        return raw
    klen = len(DAT_CIPHER_KEY)
    out = bytearray(len(raw) - 123)
    for i in range(123, len(raw)):
        out[i - 123] = (raw[i] - DAT_CIPHER_KEY[i % klen]) & 0xFF
    return bytes(out)


def delta_pcm_encode(wav_bytes: bytes) -> bytes:
    """Lossless 1st-order per-channel Delta-PCM transform on an uncompressed PCM WAV."""
    if len(wav_bytes) < 44 or wav_bytes[:4] != b"RIFF" or wav_bytes[8:12] != b"WAVE":
        return wav_bytes
    pos = 12
    fmt_tag = channels = bits = 0
    data_off = data_sz = -1
    n = len(wav_bytes)
    while pos + 8 <= n:
        cid = wav_bytes[pos:pos + 4]
        csz = struct.unpack_from("<I", wav_bytes, pos + 4)[0]
        body = pos + 8
        if cid == b"fmt " and body + 16 <= n:
            fmt_tag, channels, _, _, _, bits = struct.unpack_from("<HHIIHH", wav_bytes, body)
        elif cid == b"data":
            data_off = body
            data_sz = min(csz, max(0, n - body))
            break
        pos = body + csz + (csz & 1)
    if fmt_tag != 1 or channels not in (1, 2) or bits not in (8, 16) or data_off < 0 or data_sz <= 0:
        return wav_bytes

    out = bytearray(wav_bytes)
    if bits == 8:
        prev = [0] * channels
        for i in range(data_sz):
            ch = i % channels
            v = wav_bytes[data_off + i]
            out[data_off + i] = (v - prev[ch]) & 0xFF
            prev[ch] = v
    else:
        n_samples = data_sz // 2
        prev = [0] * channels
        for i in range(n_samples):
            ch = i % channels
            o = data_off + i * 2
            v = struct.unpack_from("<h", wav_bytes, o)[0]
            delta = ((v - prev[ch]) + 32768) & 0xFFFF
            struct.pack_into("<H", out, o, (delta - 32768) & 0xFFFF)
            prev[ch] = v
    return bytes(out)


def delta_pcm_decode(dpcm_bytes: bytes) -> bytes:
    """Exact inverse of delta_pcm_encode restoring bit-identical PCM WAV bytes."""
    if len(dpcm_bytes) < 44 or dpcm_bytes[:4] != b"RIFF" or dpcm_bytes[8:12] != b"WAVE":
        return dpcm_bytes
    pos = 12
    fmt_tag = channels = bits = 0
    data_off = data_sz = -1
    n = len(dpcm_bytes)
    while pos + 8 <= n:
        cid = dpcm_bytes[pos:pos + 4]
        csz = struct.unpack_from("<I", dpcm_bytes, pos + 4)[0]
        body = pos + 8
        if cid == b"fmt " and body + 16 <= n:
            fmt_tag, channels, _, _, _, bits = struct.unpack_from("<HHIIHH", dpcm_bytes, body)
        elif cid == b"data":
            data_off = body
            data_sz = min(csz, max(0, n - body))
            break
        pos = body + csz + (csz & 1)
    if fmt_tag != 1 or channels not in (1, 2) or bits not in (8, 16) or data_off < 0 or data_sz <= 0:
        return dpcm_bytes

    out = bytearray(dpcm_bytes)
    if bits == 8:
        prev = [0] * channels
        for i in range(data_sz):
            ch = i % channels
            v = (prev[ch] + dpcm_bytes[data_off + i]) & 0xFF
            out[data_off + i] = v
            prev[ch] = v
    else:
        n_samples = data_sz // 2
        prev = [0] * channels
        for i in range(n_samples):
            ch = i % channels
            o = data_off + i * 2
            d = struct.unpack_from("<h", dpcm_bytes, o)[0]
            v = ((prev[ch] + d + 32768) & 0xFFFF) - 32768
            struct.pack_into("<h", out, o, v)
            prev[ch] = v
    return bytes(out)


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


def main(argv=None):
    use_utf8_output()
    t0 = time.time()

    default_compress = os.environ.get("LF2_ASSET_COMPRESS", "none").strip().lower() or "none"
    if default_compress not in ("none", "zstd"):
        default_compress = "none"
    parser = argparse.ArgumentParser(description="Build content-addressed LF2 Web asset manifests.")
    parser.add_argument(
        "--compress",
        choices=("none", "zstd"),
        default=default_compress,
        help="Lossless CAS compression mode (default: none, or LF2_ASSET_COMPRESS).",
    )
    args = parser.parse_args(argv)

    compress_mode = args.compress
    compress_fallback = None
    zstd_cctx = None
    if compress_mode == "zstd":
        if zstandard is None:
            compress_mode = "none"
            compress_fallback = "zstandard_not_installed"
            print("[WARN] Python package 'zstandard' is not installed; falling back to uncompressed CAS.", file=sys.stderr)
        else:
            zstd_cctx = zstandard.ZstdCompressor(level=19)

    resources = Path(os.environ.get("LF2_RESOURCES", ROOT / "resources")).expanduser().resolve()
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
    referenced_cas = set()
    bmp_memo = {}
    zstd_memo = {}

    def write_cas_blob(blob: bytes, ext: str) -> str:
        h = hashlib.sha256(blob).hexdigest()[:20]
        fname = f"{h}{ext}"
        dst = os.path.join(cas_dir, fname)
        if not os.path.exists(dst):
            with open(dst, "wb") as f:
                f.write(blob)
        referenced_cas.add(fname)
        return f"cas/{fname}"

    def put_cas_entry(raw: bytes, ext: str, kind: str = "raw") -> dict:
        if zstd_cctx is None:
            return {"url": write_cas_blob(raw, ext), "size": len(raw)}
        key = (kind, hashlib.sha256(raw).hexdigest())
        if key in zstd_memo:
            ent = zstd_memo[key]
            referenced_cas.add(os.path.basename(ent["url"]))
            return ent
        if kind == "dat":
            payload = decrypt_dat_to_plain(raw)
            codec = "plain-zstd-dat"
        elif kind == "wav":
            payload = delta_pcm_encode(raw)
            codec = "dpcm-zstd-wav"
        elif kind == "bmp":
            payload = raw
            codec = "zstd-bmp"
        else:
            payload = raw
            codec = "zstd-raw"
        compressed = zstd_cctx.compress(payload)
        url = write_cas_blob(compressed, f"{ext}.zst")
        ent = {
            "url": url,
            "size": len(raw),
            "compressedSize": len(compressed),
            "codec": codec,
            "sha256": hashlib.sha256(compressed).hexdigest(),
        }
        zstd_memo[key] = ent
        return ent

    def put_bmp_cas(raw: bytes, custom_tag: str = ""):
        src_h = hashlib.sha256(raw).hexdigest() + custom_tag
        if src_h in bmp_memo:
            ent = bmp_memo[src_h]
            referenced_cas.add(os.path.basename(ent["url"]))
            return ent
        norm = normalize_bmp_to_24bpp(raw, bmp_stats)
        ent = put_cas_entry(norm, ".bmp", kind="bmp")
        bmp_memo[src_h] = ent
        return ent

    def put_polished_bmp_cas(polished_bytes: bytes):
        return put_cas_entry(polished_bytes, ".bmp", kind="bmp")

    clean_058_bytes = make_clean_058_wav()
    clean_058_entry = put_cas_entry(clean_058_bytes, ".wav", kind="wav")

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
                if base in SKIP_BASENAMES or ext in SKIP_EXTENSIONS:
                    if base in SKIP_BASENAMES or ext == ".db":
                        skipped_garbage += 1
                    continue
                if is_flipped_copy(base):
                    skipped_mirrors += 1
                    continue
                raw = open(fp, "rb").read()
                if raw[:2] == b"MZ" or raw[:4] == b"\x7fELF":
                    quarantined.append({"edition": ver_key, "path": rel, "bytes": len(raw)})
                    if vpath == "data/058.wav":
                        files_map[vpath] = clean_058_entry
                    continue
                if ext == ".bmp":
                    if raw[:2] != b"BM":
                        quarantined.append({"edition": ver_key, "path": rel, "bytes": len(raw)})
                        continue
                    files_map[vpath] = put_bmp_cas(raw)
                    continue
                if ext == ".wav":
                    if raw[:4] != b"RIFF" or raw[8:12] != b"WAVE":
                        quarantined.append({"edition": ver_key, "path": rel, "bytes": len(raw)})
                        continue
                    files_map[vpath] = put_cas_entry(raw, ".wav", kind="wav")
                    continue
                if ext in (".dat", ".txt"):
                    files_map[vpath] = put_cas_entry(raw, ext, kind="dat")
                    continue
                files_map[vpath] = put_cas_entry(raw, ext if ext else ".bin", kind="raw")

        chars_info = build_characters(files_map, family, dist_root)
        manifest_obj = {
            "edition": ver_key,
            "family": family,
            "fileCount": len(files_map),
            "totalBytes": sum(x["size"] for x in files_map.values()),
            "bgm": bgm_by_family[family],
            "silentBgm": kate_silence if family == "kate" else {},
            "characters": chars_info,
            "files": files_map,
        }
        if compress_mode != "none":
            manifest_obj["compression"] = compress_mode
            manifest_obj["compressedBytes"] = sum(x.get("compressedSize", x["size"]) for x in files_map.values())
        with open(os.path.join(man_dir, f"{ver_key}.json"), "w", encoding="utf-8") as mf:
            json.dump(manifest_obj, mf, ensure_ascii=False)
        editions_meta[ver_key] = {
            "family": family,
            "fileCount": len(files_map),
            "totalMB": round(manifest_obj["totalBytes"] / (1024 * 1024), 2),
            "characterCount": len([c for c in chars_info if c["id"] != 0 and c["id"] != 99]),
        }

    removed_cas = 0
    for f in os.listdir(cas_dir):
        if f not in referenced_cas:
            try:
                os.remove(os.path.join(cas_dir, f))
                removed_cas += 1
            except OSError:
                pass

    cas_files = os.listdir(cas_dir)
    cas_bytes = sum(os.path.getsize(os.path.join(cas_dir, x)) for x in cas_files)
    report = {
        "stockUiSource": stock_ui_source,
        "compressionMode": compress_mode,
        "casUniqueFiles": len(cas_files),
        "casTotalMB": round(cas_bytes / (1024 * 1024), 2),
        "bmpNormalization": bmp_stats,
        "removedStaleCas": removed_cas,
        "bgmFamilies": {k: len(v) // 2 for k, v in bgm_by_family.items()},
        "quarantinedCount": len(quarantined),
        "skippedMirrorsCount": skipped_mirrors,
        "skippedGarbageCount": skipped_garbage,
        "editions": editions_meta,
        "elapsedSec": round(time.time() - t0, 2),
    }
    if compress_fallback:
        report["compressionFallback"] = compress_fallback
    with open(os.path.join(dist_root, "asset_report.json"), "w", encoding="utf-8") as rf:
        json.dump(report, rf, ensure_ascii=False, indent=2)
    print(json.dumps(report, ensure_ascii=True))


if __name__ == "__main__":
    main()
