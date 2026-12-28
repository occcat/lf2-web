"""Derive the move guide from the same local edition files that the engine mounts."""
from collections import defaultdict, deque
from itertools import cycle, islice
import re
from pathlib import Path

from move_names import character_name, skill_name


KEY = b"SiuHungIsAGoodBearBecauseHeIsVeryGood"
HEADER_SIZE = 123
PLAIN_MARKERS = (
    b"<bmp_begin>", b"<frame>", b"<stage>", b"<object>", b"<background>",
    b"name:", b"width:", b"layer:", b"zboundary:",
)


def looks_like_plain_dat(data: bytes) -> bool:
    """Whether the engine takes `data` for decrypted text, as in `lf2-data/src/cipher.rs`."""
    sample = data[:512]
    if any(marker in sample for marker in PLAIN_MARKERS):
        return True
    printable = sum(byte in b"\t\n\r" or 0x20 <= byte <= 0x7E for byte in sample)
    return printable * 10 >= len(sample) * 9


def decrypt_dat(raw: bytes) -> bytes:
    """The text of a `.dat`, which may be decrypted already."""
    if len(raw) <= HEADER_SIZE or looks_like_plain_dat(raw):
        return raw
    # The key runs on through the header, which holds no data.
    key = islice(cycle(KEY), HEADER_SIZE % len(KEY), None)
    return bytes((byte - shift) & 0xFF for byte, shift in zip(raw[HEADER_SIZE:], key))


def dat_to_pack(raw: bytes) -> bytes:
    """The text of an encrypted `.dat`, which compresses far better than the ciphertext.

    Returns `raw` when the engine would not recognize the text and decrypt it a second time.
    """
    plain = decrypt_dat(raw)
    return plain if looks_like_plain_dat(plain) else raw


PRIORITY_BY_FAMILY = {
    "kate":    {7: 0, 51: 1, 52: 2, 8: 3, 34: 4, 54: 5, 60: 6, 39: 7, 38: 8},
    "ntsd":    {2: 0, 11: 1, 3: 2, 9: 3, 16: 4, 7: 5, 1: 6, 21: 7, 20: 8, 10: 9, 50: 10, 52: 11, 38: 12},
    "vanilla": {11: 0, 10: 1, 9: 2, 8: 3, 7: 4, 6: 5, 5: 6, 4: 7, 2: 8, 1: 9, 51: 10, 52: 11, 50: 12},
}

COMMANDS = {
    "Fa": "防+前+攻", "Fj": "防+前+跳", "Ua": "防+上+攻", "Uj": "防+上+跳",
    "Da": "防+下+攻", "Dj": "防+下+跳", "ja": "防+跳+攻", "a": "攻", "j": "跳", "d": "防",
}
CATCH_COMMANDS = {
    "aaction": ("a", "攻"), "jaction": ("j", "跳"), "taction": ("throw", "方向+攻"),
}
CONDITIONS = {
    "stand": "", "walking": "", "running": "跑动中", "dash": "冲跳中",
    "jump_attack": "跳跃攻击中", "jump": "空中", "rowing": "翻滚中", "crouch": "蹲下时",
    "injured": "受击时", "fallin": "被击飞时", "lying": "倒地时", "fire": "着火时",
    "ice": "冰封中", "catching": "抓住对手时", "picked_caught": "被抓住时",
    "broken_defend": "破防时", "defend": "防御中", "run_attack": "跑攻中",
    "super_punch": "重击中", "punch": "出拳时", "heavy_obj_walk": "搬运重物时",
    "normal_weapon_atck": "武器攻击中", "light_weapon_thw": "投掷武器时",
    "heavy_obj_run": "搬运重物跑动时", "heavy_weapon_thw": "投掷重物时", "be caught": "被抓住时",
    "picking_light": "拾取轻物时", "shadow_catch": "影缚中", "shadow": "影子状态",
    "ninetales": "九尾形态", "dragonair": "哈克龙形态", "articuno": "急冻鸟形态",
    "stance2": "第二姿态", "b_punch": "柔拳中", "scap1": "手术刀攻击中",
    "throw_lying_man": "投掷对手时", "mpdrain": "吸收查克拉时",
}
FRAME = re.compile(r"<frame>\s*(\d+)[ \t]*([^<\r\n]*?)(?=pic:|[\r\n<])(.*?)(?=<frame_end>|<frame>|\Z)", re.S)
FIELD = re.compile(r"\b([a-zA-Z_]\w*)\s*:\s*(-?\d+)")
ACTION_PAIR = re.compile(r"\b(catchingact|caughtact)\s*:\s*(-?\d+)[ \t]+(-?\d+)")
SUBBLOCK = re.compile(r"\b(bdy|itr|opoint|bpoint|wpoint|cpoint)\s*:")
CHARACTER = re.compile(r"\bid:\s*(-?\d+)\s+type:\s*0\s+file:\s*([^\s#]+)")
GLUED_HIT = re.compile(r"(?<!\S)(hit_\w+):(?=[+-]?\d)")
HIT_TOKEN = re.compile(r"(?<!\S)(hit_\w+):(?=\s|$)")


def parse_frames(text):
    frames = {}
    for number, label, body in FRAME.findall(text):
        fid = int(number)
        if fid >= 400:
            continue
        sections = SUBBLOCK.split(body)
        # Only the header controls player input.
        frame = {tag: int(value) for tag, value in FIELD.findall(sections[0])}
        frame.setdefault("wait", 1)
        frame.setdefault("state", 0)
        frame["label"] = label.strip()
        glued_hits = set(GLUED_HIT.findall(sections[0])) - set(HIT_TOKEN.findall(sections[0]))
        if glued_hits:
            frame["glued_hit_fields"] = sorted(glued_hits)
        for tag, section in zip(sections[1::2], sections[2::2]):
            raw = section.partition(tag + "_end:")[0]
            block = {attr: int(value) for attr, value in FIELD.findall(raw)}
            if tag == "itr":
                for field, _, second in ACTION_PAIR.findall(raw):
                    block[field + "_alternate"] = int(second)
            entries = frame.setdefault(tag, [])
            if tag in ("itr", "bdy"):
                if len(entries) < 5:
                    entries.append(block)
            elif entries:
                entries[0].update(block)
            else:
                entries.append(block)
        frames[fid] = frame
    return frames


try:
    import zstandard as _zstandard
except ImportError:
    _zstandard = None


def read_unpacked(root, url):
    """The bytes behind an address in a manifest, decompressed if necessary."""
    source = (root / url).resolve()
    if not source.is_relative_to(root.resolve()):
        raise ValueError(f"资源路径超出目录 {url}")
    raw = source.read_bytes()
    if source.suffix != ".zst":
        return raw
    if _zstandard is None:
        raise SystemExit("读取压缩过的资源需要 Python 包 zstandard，"
                         "请运行 python -m pip install -r requirements.txt。")
    return _zstandard.ZstdDecompressor().decompress(raw)


def read_asset(files, root, path, family):
    entry = files.get(path.lower().replace("\\", "/"))
    if not entry:
        return ""
    raw = read_unpacked(root, entry["url"])
    # Like the engine, which never takes other files for encrypted ones.
    text = decrypt_dat(raw) if path.lower().endswith(".dat") else raw
    return text.decode("cp950" if family == "kate" else "latin1", errors="replace")


def bandit_transform_chain(frames):
    current, seen = 351, set()
    while current in frames and current not in seen:
        if current == 320:
            return frames[current]["state"] == 8053
        seen.add(current)
        current = abs(frames[current].get("next", 0))
    return False


def repair_move_frames(family, cid, frames, *, kate_bandit=False):
    """Mirror the engine's edition-specific compatibility fixes on parsed frames."""
    changes = []
    redirects = {
        ("kate", 5): ((360, 361, 362),),
        ("ntsd", 15): ((124, 297, 999), (125, 297, 999)),
        ("ntsd", 33): ((128, 260, 999),),
    }
    for source, missing, replacement in redirects.get((family, cid), ()):
        frame = frames.get(source, {})
        if frame.get("next") == missing and missing not in frames and (replacement == 999 or replacement in frames):
            frames[source] = {**frame, "next": replacement}
            changes.append({"kind": "next", "source_frame": source, "missing_frame": missing,
                            "replacement_frame": 0 if replacement == 999 else replacement,
                            "effective_next": replacement})

    if (family == "kate" and cid == 30 and kate_bandit and 350 not in frames
            and frames.get(0, {}).get("hit_ja") == 350 and frames.get(351, {}).get("next") == 352
            and bandit_transform_chain(frames)):
        standing = frames[0]
        prepared = {name: standing[name] for name in ("pic", "centerx", "centery", "bdy", "wpoint")
                    if name in standing}
        frames[350] = {
            **prepared, "label": "transform", "state": 3, "wait": 20, "next": 999,
            "hit_a": 351, "mp": 25,
        }
        changes.append({"kind": "restore_preparation", "missing_frame": 350, "replacement_frame": 350})
    if family == "kate" and cid in (7, 51, 52):
        frame = frames.get(244, {})
        if frame.get("hit_a") == 122 and "hit_a" in frame.get("glued_hit_fields", ()):
            # The loader accepts a standalone hit_a: token, so this header does not consume Attack.
            frames[244] = {**frame, "hit_a": 0}
            changes.append({"kind": "ignored_glued_input", "source_frame": 244,
                            "field": "hit_a", "raw_target": 122})
    if (family == "ntsd" and cid == 9 and frames.get(293, {}).get("next") == 999
            and frames[293].get("hit_d") == 294 and frames.get(294, {}).get("next") == 295
            and 295 in frames):
        frames[293] = {**frames[293], "next": 294}
        changes.append({"kind": "auto_cast", "source_frame": 293, "effective_next": 294})
    if family == "ntsd" and cid in (24, 56) and 29 not in frames and 294 in frames:
        prior, current = frames.get(292, {}), frames.get(293, {})
        if (current.get("hit_j") == 29
                and all(prior.get(key) == 294 for key in ("hit_a", "hit_d", "hit_j"))
                and all(current.get(key) == 294 for key in ("hit_a", "hit_d"))):
            frames[293] = {**current, "hit_j": 294}
            changes.append({"kind": "input", "source_frame": 293, "field": "hit_j",
                            "missing_frame": 29, "replacement_frame": 294})
    return changes


def cost(mp):
    hp, energy = divmod(abs(mp), 1000)
    resources = " · ".join(s for s in (f"体力 {hp * 10}" if hp else "", f"气 {energy}" if energy else "") if s)
    return ("回复 " if mp < 0 else "") + resources


def condition(label, fid):
    for prefix, name in CONDITIONS.items():
        if label.lower().startswith(prefix):
            return name
    return f"动作第 {fid} 帧"


def catch_commands(frame):
    catch = frame.get("cpoint", [{}])[0]
    if catch.get("kind") == 1:
        for field, (command, key) in CATCH_COMMANDS.items():
            if target := catch.get(field, 0):
                override = frame.get("hit_j" if command == "j" else "hit_a", 0)
                yield command, key, target, override


def transitions(frames):
    """Follow automatic frames for free. Expand each source once to bound cyclic combos."""
    edges = defaultdict(list)
    targets = set()
    for src, frame in sorted(frames.items()):
        choices = defaultdict(list)
        for tag, key in COMMANDS.items():
            target = abs(frame.get("hit_" + tag, 0))
            if target == 999 and src > 11 and 0 in frames:
                choices[0, len(tag) == 1].append(key)
                targets.add(0)
            elif target and target in frames:
                choices[target, len(tag) == 1].append(key)
                targets.add(target)
        for _, key, raw, override in catch_commands(frame):
            target = abs(raw)
            if not override and target in frames and key not in choices[target, True]:
                choices[target, True].append(key)
                targets.add(target)
        for (target, _), keys in choices.items():
            edges[src].append((" / ".join(keys), target))

    def automatic(start):
        current, visited = start, set()
        while current and current in frames and current not in visited:
            visited.add(current)
            yield current
            current = abs(frames[current].get("next", 0))

    chains = {target: list(automatic(target)) for target in targets}
    reached = {fid for chain in chains.values() for fid in chain}
    queue = deque()
    expanded = set()
    emitted = set()

    def follow(src, context, path):
        for command, target in edges.get(src, ()):
            entry = context, (*path, command), target
            if entry not in emitted:
                emitted.add(entry)
                queue.append(entry)

    def drain():
        while queue:
            context, path, target = queue.popleft()
            yield context, path, target
            for src in chains[target]:
                if src not in expanded:
                    expanded.add(src)
                    follow(src, context, path)

    # Prefer a complete standing combo over a shorter route from an obscure state.
    contexts = {
        src: CONDITIONS["catching"] if frames[src].get("cpoint", [{}])[0].get("kind") == 1
        else condition(frames[src]["label"], src)
        for src in edges
    }
    for src, context in contexts.items():
        if not context:
            follow(src, "", ())
    yield from drain()
    for src, context in contexts.items():
        if context and src not in reached:
            follow(src, context, ())
    yield from drain()
    # Closed loops may have no incoming shortcut.
    for src, context in contexts.items():
        if src in reached and src not in expanded:
            follow(src, context, ())
            yield from drain()


def moves_for(family, cid, frames):
    groups = {}
    for context, path, target in transitions(frames):
        frame = frames[target]
        raw = frame["label"]
        mp = frame.get("mp", 0)
        if family != "ntsd" and cid == 6 and target == 300:
            context = "体力低于 178 或已解锁隐藏角色"
        key = (path, target)
        if key in groups:
            entry = groups[key]
            if context and not context.startswith("动作第"):
                if entry["condition"]:
                    if context not in entry["condition"].split("、"):
                        entry["condition"] += "、" + context
                elif context not in entry.get("also", ()):
                    entry.setdefault("also", []).append(context)
            continue
        groups[key] = {
            "input": " → ".join(path), "condition": context,
            "skill": "收招" if target == 0 else skill_name(family, cid, target, raw), "raw": raw, "frame": target,
            "mp": mp, "cost": cost(mp),
        }
    moves = list(groups.values())
    if family == "ntsd" and cid == 9:
        notes = {260: "对准同一横线的敌人，命中后展开写轮眼",
                 293: "起手后自动发动，按攻、跳或防收招",
                 294: "起手时再按防，可提前发动"}
        for move in moves:
            if move["frame"] in notes:
                move["note"] = notes[move["frame"]]
    moves.sort(key=lambda m: (bool(m["condition"]), m["input"].count("→")))
    if family != "ntsd" and cid in (8, 3 if family == "kate" else 7):
        moves.append({"skill": "冰火合体", "condition": "双方体力均低于 177 或已解锁隐藏角色",
                      "input": "同队的冰人与火人相向奔跑并相撞"})
    return moves


def build_characters(files, family, root: Path):
    def read(path):
        return read_asset(files, root, path, family)

    objects = read("data/data.txt").partition("<object_end>")[0]
    definitions = [(int(cid), path) for cid, path in CHARACTER.findall(objects)]
    # These two entries distinguish the latter Kate editions in the mounted roster.
    kate_bandit = family == "kate" and {52, 99} <= {cid for cid, _ in definitions}
    priority = PRIORITY_BY_FAMILY[family]
    chars = []
    for cid, path in definitions:
        text = read(path)
        if not text:
            continue
        match = re.search(r"\bname:[ \t]*([^\r\n]+)", text)
        name = match[1].strip() if match else f"ID_{cid}"
        frames = parse_frames(text)
        repair_move_frames(family, cid, frames, kate_bandit=kate_bandit)
        # The large face that the character selection shows, as the key of the manifest. Several
        # fighters can have the same name, and the file need not be called like the fighter.
        head = re.search(r"\bhead:[ \t]*([^\s]+)", text)
        chars.append({
            "id": cid, "name": name, "nameZh": character_name(family, cid),
            **({"head": head[1].replace("\\", "/").lower()} if head else {}),
            "featured": cid in priority, "secret": not 1 <= cid <= 29,
            "moves": moves_for(family, cid, frames) if cid else [],
        })
    return sorted(chars, key=lambda c: (priority.get(c["id"], 100), c["id"] <= 0, c["id"]))
