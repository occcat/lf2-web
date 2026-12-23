import os, sys, json, hashlib, shutil, struct, math, subprocess, re, time
from collections import deque
from pathlib import Path
import imageio_ffmpeg

sys.stdout.reconfigure(encoding="utf-8")
t0 = time.time()

ROOT = Path(__file__).resolve().parents[1]
RESOURCES = Path(os.environ.get("LF2_RESOURCES", ROOT / "resources")).expanduser().resolve()
KATE_V100_ROOT = RESOURCES / "kate"
KATE_V091_RSRC = RESOURCES / "kate-ui"
VANILLA_ROOT = RESOURCES / "vanilla"
NTSD_ROOT = RESOURCES / "ntsd"
NTSD_RSRC = RESOURCES / "ntsd-ui"
STOCK_UI_ROOT = ROOT / "LF2-decomp/lifted/data/ui"
DIST_ROOT = ROOT / "dist"

# Validate all editions before writing manifests or collecting stale CAS entries.
game_dirs = [VANILLA_ROOT, NTSD_ROOT] + [KATE_V100_ROOT / f"LF2_Kate_Ver{i}" for i in (1, 2, 3)]
ui_dirs = [STOCK_UI_ROOT, NTSD_RSRC] + [KATE_V091_RSRC / f"rsrc_ver{i}" for i in (1, 2, 3)]
missing = [d / "data/data.txt" for d in game_dirs if not (d / "data/data.txt").is_file()]
missing += [d for d in ui_dirs if not d.is_dir() or not any(
    f.is_file() and f.suffix.lower() == ".bmp" for f in d.iterdir()
)]
if missing:
    sys.exit("缺少游戏数据或 UI 位图，请参阅 docs/resources.md。\n" + "\n".join(map(str, missing)))

CAS_DIR   = os.path.join(DIST_ROOT, "cas")
MAN_DIR   = os.path.join(DIST_ROOT, "manifests")
BGM_DIR   = os.path.join(DIST_ROOT, "bgm")

os.makedirs(CAS_DIR, exist_ok=True)
os.makedirs(MAN_DIR, exist_ok=True)
os.makedirs(BGM_DIR, exist_ok=True)

KEY = b"SiuHungIsAGoodBearBecauseHeIsVeryGood"

def decrypt_dat_bytes(raw: bytes, encoding: str = "cp950") -> str:
    if any(k in raw[:512] for k in (b"<bmp_begin>", b"<stage>", b"<object>", b"layer:")):
        return raw.decode(encoding, errors="replace")
    if len(raw) <= 123:
        return ""
    out = bytearray(len(raw) - 123)
    klen = len(KEY)
    for i in range(123, len(raw)):
        out[i - 123] = (raw[i] - KEY[i % klen]) & 0xFF
    return bytes(out).decode(encoding, errors="replace")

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

bmp_stats = {"already_24bpp": 0, "converted_rle8": 0, "converted_8bpp": 0, "converted_1bpp": 0, "converted_other": 0}

def normalize_bmp_to_24bpp(raw: bytes) -> bytes:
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

def polish_kate_v091_menu_clip(raw: bytes) -> bytes:
    """Cleanly convert V0.91 MENU_CLIP.bmp exterior navy RGB(16,32,96) background to RGB(0,0,0) color-key
    while preserving Pikachu-Hat Kate's black ear tips/eyes/outline inside logo (0..524, 0..142) as RGB(6,6,12)
    and keeping opaque navy interior inside dialog boxes!"""
    norm = bytearray(normalize_bmp_to_24bpp(raw))
    off = struct.unpack_from("<I", norm, 10)[0]
    w, h, _, bpp, comp = struct.unpack_from("<iiHHI", norm, 18)
    if bpp != 24 or comp != 0:
        return bytes(norm)
    stride = (w * 3 + 3) & ~3
    bg_b, bg_g, bg_r = norm[off + (h - 1) * stride], norm[off + (h - 1) * stride + 1], norm[off + (h - 1) * stride + 2]

    # 1. Protect Pikachu-Kate's pure black RGB(0,0,0) ear tips & outline inside logo bbox (x:0..524, y:24..142)
    for y in range(24, min(h, 142)):
        by = h - 1 - y
        row_o = off + by * stride
        for x in range(0, min(w, 525)):
            o = row_o + x * 3
            if norm[o] == 0 and norm[o + 1] == 0 and norm[o + 2] == 0:
                norm[o] = 12; norm[o + 1] = 6; norm[o + 2] = 6

    # 2. Exterior BFS flood-fill from border seeds matching navy bg_bgr (tolerance <= 8) -> RGB(0,0,0)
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
    # Also clear isolated navy holes inside letter loops of logo region (0..525, 0..142)
    for y in range(0, min(h, 142)):
        by = h - 1 - y
        row_o = off + by * stride
        for x in range(0, min(w, 525)):
            o = row_o + x * 3
            if (abs(norm[o] - bg_b) + abs(norm[o + 1] - bg_g) + abs(norm[o + 2] - bg_r)) <= 8:
                norm[o] = 0; norm[o + 1] = 0; norm[o + 2] = 0
    return bytes(norm)

def strip_ntsd_grid_green(raw: bytes, max_y: int = 410) -> bytes:
    """Zero pure RGB(0,255,0) sprite-sheet alignment grid lines in NTSD MENU_CLIP*.bmp (y < max_y)."""
    norm = bytearray(normalize_bmp_to_24bpp(raw))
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
        # Check palette entries that are pure neon green (B<10, G>240, R<10)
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

def put_cas(raw: bytes, ext: str) -> str:
    h = hashlib.sha256(raw).hexdigest()[:20]
    fname = f"{h}{ext}"
    dst = os.path.join(CAS_DIR, fname)
    if not os.path.exists(dst):
        with open(dst, "wb") as f:
            f.write(raw)
    return f"cas/{fname}"

referenced_cas = set()
bmp_memo = {}

def put_bmp_cas(raw: bytes, custom_tag: str = ""):
    src_h = hashlib.sha256(raw).hexdigest() + custom_tag
    if src_h in bmp_memo:
        ent = bmp_memo[src_h]
        referenced_cas.add(os.path.basename(ent["url"]))
        return ent
    norm = normalize_bmp_to_24bpp(raw)
    url = put_cas(norm, ".bmp")
    referenced_cas.add(os.path.basename(url))
    ent = {"url": url, "size": len(norm)}
    bmp_memo[src_h] = ent
    return ent

def put_polished_bmp_cas(polished_bytes: bytes):
    url = put_cas(polished_bytes, ".bmp")
    referenced_cas.add(os.path.basename(url))
    return {"url": url, "size": len(polished_bytes)}

clean_058_bytes = make_clean_058_wav()
clean_058_cas = put_cas(clean_058_bytes, ".wav")
referenced_cas.add(os.path.basename(clean_058_cas))

# 1. Build base stock LF2 v2.0a UI entries
stock_ui_entries = {}
for f in sorted(os.listdir(STOCK_UI_ROOT)):
    if f.lower().endswith(".bmp"):
        raw = open(os.path.join(STOCK_UI_ROOT, f), "rb").read()
        stock_ui_entries[f"data/ui/{f.lower()}"] = put_bmp_cas(raw)

# 2. Build Kate V0.91 custom embedded UI overlays for Ver1, Ver2, Ver3!
# Keep stock MENU_CLIP3 & WORDS0/1 for crisp 2.0a Mode Select while overlaying Keaton's V0.91 custom MENU_CLIP, SLOGAN, RFACE, BARS, FRAME, ENDING, PAUSE, DEMO, CHARMENU/CS*, CURSOR!
kate_ui_by_ver = {}
for vk in ("ver1", "ver2", "ver3"):
    ui_map = dict(stock_ui_entries)
    rdir = os.path.join(KATE_V091_RSRC, f"rsrc_{vk}")
    for f in sorted(os.listdir(rdir)):
        if not f.lower().endswith(".bmp"):
            continue
        stem_up = os.path.splitext(f)[0].upper()
        # Keep 2.0a MENU_CLIP3 (8-row mode select incl. Playback Recording) so Mode Select slices never misalign
        if stem_up in ("MENU_CLIP3", "WORDS0", "WORDS1", "WORDS2", "WORDS3", "WORDS4", "WORDS5"):
            continue
        raw = open(os.path.join(rdir, f), "rb").read()
        vpath = f"data/ui/{f.lower()}"
        if stem_up == "MENU_CLIP":
            ui_map[vpath] = put_polished_bmp_cas(polish_kate_v091_menu_clip(raw))
        else:
            ui_map[vpath] = put_bmp_cas(raw)
    kate_ui_by_ver[vk] = ui_map

# 3. Build Naruto NTSD 2.4 custom embedded UI overlay (all 64 custom Naruto UI bitmaps!)
ntsd_ui_entries = dict(stock_ui_entries)
for f in sorted(os.listdir(NTSD_RSRC)):
    if not f.lower().endswith(".bmp"):
        continue
    stem_up = os.path.splitext(f)[0].upper()
    raw = open(os.path.join(NTSD_RSRC, f), "rb").read()
    vpath = f"data/ui/{f.lower()}"
    if stem_up in ("MENU_CLIP", "MENU_CLIP3", "MENU_CLIP5"):
        ntsd_ui_entries[vpath] = put_polished_bmp_cas(strip_ntsd_grid_green(raw, 410 if stem_up == "MENU_CLIP3" else 600))
    else:
        ntsd_ui_entries[vpath] = put_bmp_cas(raw)

# 4. Transcode WMA BGM tracks per game family -> dist/bgm/{vanilla,kate,ntsd}/*.mp3
ffmpeg_exe = imageio_ffmpeg.get_ffmpeg_exe()
def transcode_bgm_dir(src_bgm_dir: str, family_sub: str):
    out_sub_dir = os.path.join(BGM_DIR, family_sub)
    os.makedirs(out_sub_dir, exist_ok=True)
    tracks = {}
    if not os.path.exists(src_bgm_dir):
        return tracks
    for f in sorted(os.listdir(src_bgm_dir)):
        if f.lower().endswith(".wma"):
            stem = os.path.splitext(f)[0].lower()
            out_mp3 = os.path.join(out_sub_dir, f"{stem}.mp3")
            if not os.path.exists(out_mp3):
                subprocess.run([
                    ffmpeg_exe, "-y", "-i", os.path.join(src_bgm_dir, f),
                    "-vn", "-ac", "2", "-ar", "44100", "-b:a", "128k", out_mp3
                ], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            rel_mp3 = f"bgm/{family_sub}/{stem}.mp3"
            tracks[f"bgm/{stem}.wma"] = rel_mp3
            tracks[f"data/{stem}.wma"] = rel_mp3
    return tracks

bgm_by_family = {
    "kate":    transcode_bgm_dir(os.path.join(KATE_V100_ROOT, "LF2_Kate_Ver3", "bgm"), "kate"),
    "ntsd":    transcode_bgm_dir(os.path.join(NTSD_ROOT, "bgm"), "ntsd"),
    "vanilla": transcode_bgm_dir(os.path.join(VANILLA_ROOT, "bgm"), "vanilla"),
}

movesheet_src = os.path.join(KATE_V100_ROOT, "凱特大改版招式表.png")
if os.path.exists(movesheet_src):
    shutil.copy2(movesheet_src, os.path.join(DIST_ROOT, "movesheet.png"))

def format_mp_cost(mp_val: int) -> str:
    if mp_val < 0:
        return "持续耗气"
    if mp_val == 0:
        return ""
    if mp_val >= 1000:
        hp_c = (mp_val // 1000) * 10
        mp_c = mp_val % 1000
        return f"{hp_c} HP + {mp_c} MP" if mp_c > 0 else f"{hp_c} HP"
    return f"{mp_val} MP"

INPUT_LABELS = {
    "hit_Fa": "防+前+攻 (D>A)",
    "hit_Fj": "防+前+跳 (D>J)",
    "hit_Ua": "防+上+攻 (D^A)",
    "hit_Uj": "防+上+跳 (D^J)",
    "hit_Da": "防+下+攻 (DvA)",
    "hit_Dj": "防+下+跳 (DvJ)",
    "hit_ja": "防+跳+攻 (DJA)",
}

KATE_SIGNATURE_MOVES = {
    7: [
        {"input": "防+上+跳 → 连按跳", "skill": "★ 无敌落雷链 Thunder", "cost": "140 MP"},
        {"input": "防+跳+攻 (DJA)", "skill": "★ 电磁波麻痹 Thunder_Wave", "cost": "180 MP"},
    ],
    8: [
        {"input": "防+跳+攻 → 跳 → 防", "skill": "★ 零度全屏冰柱 ZeroK (连按跳追击)", "cost": "30 HP + 160 MP"},
        {"input": "防+跳+攻 → 跳 → 攻", "skill": "★ 三连追踪冰球 Ice Chase×3", "cost": "60 HP + 400 MP"},
        {"input": "防+前+跳→跳→攻→跳", "skill": "★ 极寒巨型冰柱阵 Giant Col", "cost": "225 MP"},
    ],
    34: [
        {"input": "防+前+跳 → 防 → 跳", "skill": "★ 召唤急冻鸟 ArticunoSummon!!", "cost": "350 MP"},
        {"input": "防+前+跳 → 防", "skill": "追踪冰凌球 Ice Chase", "cost": "150 MP"},
    ],
    51: [{"input": "防+上+跳 → 连按跳", "skill": "★ EX 觉醒落雷链 Thunder", "cost": "90 MP"}],
    52: [{"input": "隐藏 Boss 专属连段", "skill": "★ Katian 终极雷暴 & 瞬移斩", "cost": "Boss"}],
}

NTSD_SIGNATURE_MOVES = {
    2: [{"input": "防+前+攻 / 防+上+跳", "skill": "★ 螺旋丸 / 影分身之术 / 九尾查克拉", "cost": "招牌"}],
    11: [{"input": "防+前+攻 / 防+跳+攻", "skill": "★ 千鸟 / 豪火球 / 写轮眼 & 咒印二变身", "cost": "招牌"}],
    3: [{"input": "防+前+攻 / 防+上+攻", "skill": "★ 雷切 / 万花筒神威 / 通灵忍犬", "cost": "招牌"}],
    9: [{"input": "防+前+跳 / 防+上+跳", "skill": "★ 天照 / 月读 / 须佐能乎", "cost": "招牌"}],
    16: [{"input": "防+下+攻 / 防+上+跳", "skill": "★ 砂缚柩 / 砂瀑大葬", "cost": "招牌"}],
    50: [{"input": "佩恩六道终极忍术", "skill": "★ 神罗天征 / 万象天引 / 地爆天星", "cost": "Boss"}],
    52: [{"input": "四尾暴走尾兽技", "skill": "★ 尾兽玉虚狗炮 & 查克拉冲击", "cost": "Boss"}],
}

VANILLA_SIGNATURE_MOVES = {
    11: [{"input": "防+上+攻 (D^A)", "skill": "★ 昇龙霸 Dragon Punch", "cost": "70 MP"}],
    6:  [{"input": "HP<1/3 时 防+跳+攻", "skill": "★ 爆甲觉醒变身 LouisEX!", "cost": "觉醒"}],
    7:  [{"input": "与冰人残血相撞", "skill": "★ 冰火合体变身 Firzen!", "cost": "合体"}],
    8:  [{"input": "防+前+跳 (D>J)", "skill": "★ 冰霜龙卷风 Whirlwind", "cost": "100 MP"}],
}

PRIORITY_BY_FAMILY = {
    "kate":    {7: 0, 51: 1, 52: 2, 8: 3, 34: 4, 54: 5, 60: 6, 39: 7, 38: 8},
    "ntsd":    {2: 0, 11: 1, 3: 2, 9: 3, 16: 4, 7: 5, 1: 6, 21: 7, 20: 8, 10: 9, 50: 10, 52: 11, 38: 12},
    "vanilla": {11: 0, 10: 1, 9: 2, 8: 3, 7: 4, 6: 5, 5: 6, 4: 7, 2: 8, 1: 9, 51: 10, 52: 11, 50: 12},
}

SIG_BY_FAMILY = {
    "kate":    KATE_SIGNATURE_MOVES,
    "ntsd":    NTSD_SIGNATURE_MOVES,
    "vanilla": VANILLA_SIGNATURE_MOVES,
}

EDITIONS = [
    ("ver1",    "kate",    os.path.join(KATE_V100_ROOT, "LF2_Kate_Ver1"), kate_ui_by_ver["ver1"], "cp950"),
    ("ver2",    "kate",    os.path.join(KATE_V100_ROOT, "LF2_Kate_Ver2"), kate_ui_by_ver["ver2"], "cp950"),
    ("ver3",    "kate",    os.path.join(KATE_V100_ROOT, "LF2_Kate_Ver3"), kate_ui_by_ver["ver3"], "cp950"),
    ("ntsd",    "ntsd",    NTSD_ROOT,                                     ntsd_ui_entries,        "latin1"),
    ("vanilla", "vanilla", VANILLA_ROOT,                                  stock_ui_entries,       "latin1"),
]

quarantined = []
skipped_mirrors = 0
editions_meta = {}

for ver_key, family, vdir, base_ui_map, dat_enc in EDITIONS:
    files_map = dict(base_ui_map)
    for dp, dn, fn in os.walk(vdir):
        rel_dp = os.path.relpath(dp, vdir).replace("\\", "/").lower()
        # Skip non-runtime helper folders in Starterkit (stuff/, recording/)
        if rel_dp.startswith("stuff"):
            continue
        for f in fn:
            fp = os.path.join(dp, f)
            rel = os.path.relpath(fp, vdir).replace("\\", "/")
            vpath = rel.lower()
            ext = os.path.splitext(vpath)[1]
            if ext in (".exe", ".dll", ".wma", ".mp3", ".doc", ".url", ".htm", ".html", ".rar", ".zip"):
                continue
            if "mirror" in os.path.basename(vpath) and ext == ".bmp":
                skipped_mirrors += 1
                continue
            raw = open(fp, "rb").read()
            if raw[:2] == b"MZ" or raw[:4] == b"\x7fELF":
                quarantined.append({"edition": ver_key, "path": rel, "bytes": len(raw)})
                if vpath == "data/058.wav":
                    files_map[vpath] = {"url": clean_058_cas, "size": len(clean_058_bytes)}
                continue
            if ext == ".bmp":
                if raw[:2] != b"BM":
                    quarantined.append({"edition": ver_key, "path": rel, "bytes": len(raw)})
                    continue
                files_map[vpath] = put_bmp_cas(raw)
                continue
            if ext == ".wav" and (raw[:4] != b"RIFF" or raw[8:12] != b"WAVE"):
                quarantined.append({"edition": ver_key, "path": rel, "bytes": len(raw)})
                continue
            cas_url = put_cas(raw, ext if ext else ".bin")
            files_map[vpath] = {"url": cas_url, "size": len(raw)}
            referenced_cas.add(os.path.basename(cas_url))

    dt_raw = open(os.path.join(vdir, "data", "data.txt"), "rb").read()
    dt_txt = decrypt_dat_bytes(dt_raw, dat_enc)
    obj_m = re.search(r"<object>(.*?)<object_end>", dt_txt, re.S)
    obj_body = obj_m.group(1) if obj_m else dt_txt
    objs = re.findall(r"id:\s*(-?\d+)\s+type:\s*(-?\d+)\s+file:\s*([^\s#]+)", obj_body)

    hero_prio = PRIORITY_BY_FAMILY[family]
    sig_map = SIG_BY_FAMILY[family]
    chars_info = []
    for oid_s, otype_s, ofile in objs:
        if otype_s != "0":
            continue
        oid = int(oid_s)
        dat_fp = os.path.join(vdir, ofile.replace("\\", os.sep))
        if not os.path.exists(dat_fp):
            parent = os.path.dirname(dat_fp)
            target = os.path.basename(dat_fp).lower()
            if os.path.exists(parent):
                for cand in os.listdir(parent):
                    if cand.lower() == target:
                        dat_fp = os.path.join(parent, cand)
                        break
        if not os.path.exists(dat_fp):
            continue
        dtxt = decrypt_dat_bytes(open(dat_fp, "rb").read(), dat_enc)
        m_name = re.search(r"name:\s*([^\r\n]+)", dtxt)
        cname = m_name.group(1).strip() if m_name else f"ID_{oid}"
        moves = {}
        frame_meta = {}
        for fblk in re.findall(r"<frame>\s*(\d+)\s+([^\r\n]+)(.*?)<frame_end>", dtxt, re.S):
            fid = int(fblk[0])
            fname = fblk[1].strip()
            body = fblk[2]
            m_mp = re.search(r"\bmp:\s*(-?\d+)", body)
            mp_val = int(m_mp.group(1)) if m_mp else 0
            frame_meta[fid] = (fname, mp_val)
            if fid <= 25:
                for tag, label in INPUT_LABELS.items():
                    mt = re.search(rf"\b{tag}:\s*(\d+)", body)
                    if mt and int(mt.group(1)) > 0:
                        target_f = int(mt.group(1))
                        if label not in moves:
                            moves[label] = target_f
        move_list = list(sig_map.get(oid, []))
        for label, tf in moves.items():
            fn, mpv = frame_meta.get(tf, (f"Frame {tf}", 0))
            cost_str = format_mp_cost(mpv)
            move_list.append({"input": label, "skill": fn, "frame": tf, "mp": mpv, "cost": cost_str})
        chars_info.append({
            "id": oid,
            "name": cname,
            "secret": not (1 <= oid <= 29),
            "featured": oid in hero_prio,
            "moves": move_list
        })

    def sort_key(c):
        cid = c["id"]
        if cid in hero_prio:
            return (0, hero_prio[cid])
        if 1 <= cid <= 29:
            return (1, cid)
        if cid >= 30:
            return (2, cid)
        return (3, cid)

    chars_info.sort(key=sort_key)

    manifest_obj = {
        "edition": ver_key,
        "family": family,
        "fileCount": len(files_map),
        "totalBytes": sum(x["size"] for x in files_map.values()),
        "bgm": bgm_by_family[family],
        "characters": chars_info,
        "files": files_map
    }
    with open(os.path.join(MAN_DIR, f"{ver_key}.json"), "w", encoding="utf-8") as mf:
        json.dump(manifest_obj, mf, ensure_ascii=False)
    editions_meta[ver_key] = {
        "family": family,
        "fileCount": len(files_map),
        "totalMB": round(manifest_obj["totalBytes"] / (1024 * 1024), 2),
        "characterCount": len([c for c in chars_info if c["id"] != 0 and c["id"] != 99]),
    }

removed_cas = 0
for f in os.listdir(CAS_DIR):
    if f not in referenced_cas:
        try:
            os.remove(os.path.join(CAS_DIR, f))
            removed_cas += 1
        except OSError:
            pass

cas_files = os.listdir(CAS_DIR)
cas_bytes = sum(os.path.getsize(os.path.join(CAS_DIR, x)) for x in cas_files)
report = {
    "casUniqueFiles": len(cas_files),
    "casTotalMB": round(cas_bytes / (1024 * 1024), 2),
    "bmpNormalization": bmp_stats,
    "removedStaleCas": removed_cas,
    "bgmFamilies": {k: len(v) // 2 for k, v in bgm_by_family.items()},
    "quarantinedCount": len(quarantined),
    "skippedMirrorsCount": skipped_mirrors,
    "editions": editions_meta,
    "elapsedSec": round(time.time() - t0, 2)
}
with open(os.path.join(DIST_ROOT, "asset_report.json"), "w", encoding="utf-8") as rf:
    json.dump(report, rf, ensure_ascii=False, indent=2)
print(json.dumps(report, ensure_ascii=True))
