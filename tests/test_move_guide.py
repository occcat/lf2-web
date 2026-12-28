"""Synthetic headers exercise command traversal without any game files."""
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

import zstandard

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
from move_guide import build_characters, moves_for, parse_frames, read_asset, read_unpacked, repair_move_frames
from move_names import character_name


def guide(text, family="kate", cid=8):
    return moves_for(family, cid, parse_frames(text))


class MoveGuideTests(unittest.TestCase):
    def test_itachi_startup_and_optional_defend(self):
        frames = parse_frames("""
            <frame> 0 standing
              hit_Fj: 260 hit_Dj: 293
            <frame_end>
            <frame> 260 kunai2
              next: 999
            <frame_end>
            <frame> 293 amaterasu
              next: 999 hit_d: 294
            <frame_end>
            <frame> 294 amaterasu
              next: 295
            <frame_end>
            <frame> 295 amaterasu
              hit_a: 999
            <frame_end>
        """)
        self.assertFalse(repair_move_frames("kate", 9, frames))
        self.assertFalse(repair_move_frames("ntsd", 8, frames))
        self.assertTrue(repair_move_frames("ntsd", 9, frames))
        moves = {m["frame"]: m for m in moves_for("ntsd", 9, frames)}
        self.assertEqual(moves[260]["skill"], "写轮眼幻术")
        self.assertIn("同一横线", moves[260]["note"])
        self.assertEqual(moves[294]["skill"], "天照·提前发动")
        self.assertEqual(moves[0]["input"], "防+下+跳 → 攻")

    def test_followup_across_automatic_frames_and_back_edge(self):
        moves = guide("""
            <frame> 0 standing
              hit_ja: 280
            <frame_end>
            <frame> 280 start
              next: 282
            <frame_end>
            <frame> 282 turn
              hit_j: -283 next: 280
            <frame_end>
            <frame> 283 choose
              hit_a: 284 hit_d: 307
            <frame_end>
            <frame> 284 stop
              next: 999
            <frame_end>
            <frame> 307 finish
              mp: 3160 hit_j: 280
            <frame_end>
            <frame> 309 other
              hit_j: 283
            <frame_end>
        """)
        by_frame = {m.get("frame"): m for m in moves}
        self.assertEqual(by_frame[307]["input"], "防+跳+攻 → 跳 → 防")
        self.assertEqual(by_frame[307]["cost"], "体力 30 · 气 160")
        self.assertIn("绝对零度", by_frame[307]["skill"])
        self.assertEqual(by_frame[284]["input"], "防+跳+攻 → 跳 → 攻")
        self.assertEqual(len(moves), 7)  # Includes a cycle back to 280 and fusion.

    def test_same_command_in_different_states(self):
        moves = guide("""
            <frame> 0 standing
              hit_Fa: 251 hit_Ua: 400 hit_d: 999
              itr: hit_Dj: 252
            <frame_end>
            <frame> 1 standing
              hit_Fa: 251
            <frame_end>
            <frame> 212 jump
              hit_Fa: 252 hit_Fj: 333
            <frame_end>
            <frame> 251 ground
              mp: 30
            <frame_end>
            <frame> 252 air
              mp: 50
            <frame_end>
            <frame> 400 invalid
            <frame_end>
        """, cid=7)
        self.assertEqual([(m["condition"], m["input"], m["skill"]) for m in moves],
                         [("", "防+前+攻", "雷电球"), ("空中", "防+前+攻", "空中雷电球")])

    def test_roles_and_engine_only_conditions(self):
        self.assertEqual([character_name(f, 7) for f in ("ntsd", "kate", "vanilla")],
                         ["洛克李", "凯特", "火人"])
        self.assertEqual(guide("", "vanilla", 7)[0]["skill"], "冰火合体")
        self.assertEqual(guide("", "ntsd", 7), [])
        self.assertEqual(guide("", "kate", 7), [])
        moves = guide("<frame> 0 standing\n hit_ja: 300\n<frame_end>\n<frame> 300 transform\n<frame_end>", "vanilla", 6)
        self.assertIn("低于 178", moves[0]["condition"])

    def test_only_dat_files_are_decrypted(self):
        # Neither looks like text to `looks_like_plain_dat`, but only one of them is encrypted.
        text = "凱特大改版" * 40
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "note").write_bytes(text.encode("cp950"))
            (root / "note.zst").write_bytes(zstandard.ZstdCompressor().compress(text.encode("cp950")))
            files = {name: {"url": url} for name, url in (
                ("data/note.txt", "note"), ("data/packed.txt", "note.zst"), ("data/note.dat", "note"))}
            for name in ("DATA\\note.txt", "data/packed.txt"):
                self.assertEqual(read_asset(files, root, name, "kate"), text)
            self.assertNotEqual(read_asset(files, root, "data/note.dat", "kate"), text)
            self.assertEqual(read_asset(files, root, "data/missing.txt", "kate"), "")
            with self.assertRaises(ValueError):
                read_unpacked(root, "../outside")
            with patch("move_guide._zstandard", None), self.assertRaisesRegex(SystemExit, "zstandard.*requirements.txt"):
                read_asset(files, root, "data/packed.txt", "kate")

    def test_characters_name_the_face_their_data_names(self):
        fighter = "<bmp_begin>\nname: {name}\n{head}small: sprite\\sys\\x_s.bmp\n<bmp_end>\n<frame> 0 standing\n<frame_end>"
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            texts = {
                "data/data.txt": "<object>\nid: 7 type: 0 file: data\\lee.dat\nid: 38 type: 0 file: data\\cs2.dat\n"
                                 "id: 30 type: 0 file: data\\plain.dat\n<object_end>",
                # Not called like the fighter, and written the way Windows does.
                "data/lee.dat": fighter.format(name="Rock_Lee", head="head: Sprite\\SYS\\Lee_F.bmp\n"),
                # Two fighters may have the same name and different faces.
                "data/cs2.dat": fighter.format(name="Sasuke", head="head:\tsprite\\sys\\sasuke_cs2_f.bmp  \n"),
                "data/plain.dat": fighter.format(name="Enemy", head=""),
            }
            files = {}
            for name, text in texts.items():
                (root / Path(name).name).write_bytes(text.encode("latin1"))
                files[name] = {"url": Path(name).name}
            # The engine never decrypts what is plain text already.
            with patch("move_guide.decrypt_dat", lambda raw: raw):
                heads = {c["id"]: c.get("head") for c in build_characters(files, "ntsd", root)}
        self.assertEqual(heads, {7: "sprite/sys/lee_f.bmp", 38: "sprite/sys/sasuke_cs2_f.bmp", 30: None})

    def test_state_only_cycle_and_single_key_alternatives(self):
        moves = guide("""
            <frame> 220 injured
              hit_a: 235 hit_j: 235
            <frame_end>
            <frame> 235 replacement
              next: 220
            <frame_end>
        """, "ntsd", 2)
        self.assertEqual(moves[0]["condition"], "受击时")
        self.assertEqual(moves[0]["input"], "攻 / 跳")
        self.assertEqual(moves[0]["skill"], "替身术")
