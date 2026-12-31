"""What an edition lends to others: the lists in `dist/guests/`."""
from contextlib import redirect_stderr, redirect_stdout
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import build_assets  # noqa: E402
sys.path.pop(0)

KEY = b"SiuHungIsAGoodBearBecauseHeIsVeryGood"

TABLE = b"""<object>
id:  2  type: 0  file: chars\\Naruto.dat
id: 38  type: 0  file: chars\\sasuke.dat   # the second one
#id: 40  type: 0  file: chars\\retired.dat
id: 41  type: 0  file: chars\\never_shipped.dat
id: 210 type: 3  file: data\\ball.dat
<object_end>
<file_editing>
chars\\editor.dat
<file_editing_end>
<background>
id: 1  file: bg\\sys\\leaf\\bg.dat
<background_end>
"""

FILES = {
    "data/data.txt": TABLE,
    "data/control.txt": b"1 38 40 37 39 13 16 17",
    "data/stage.dat": b"<stage> id: 0\nmusic: bgm\\stage1.wma\n<stage_end>",
    "chars/naruto.dat":
        b"<bmp_begin>\nname: Naruto\nhead: sprite\\sys\\Naruto_f.bmp\nsmall: sprite\\sys\\naruto_s.bmp\n"
        b"file(0-69): sprite\\sys\\naruto_0.bmp  w: 79 h: 79 row: 10 col: 7\n"
        b"file(70-139): sprite\\sys\\gone.bmp  w: 79 h: 79 row: 10 col: 7\n<bmp_end>\n"
        b"<frame> 0 standing\n pic: 0 state: 0\n sound: data\\001.WAV\n<frame_end>\n"
        b"# sound: data\\unused.wav\n",
    "chars/sasuke.dat":
        b"<bmp_begin>\nname: Sasuke\nhead: sprite\\sys\\sasuke_f.bmp\n"
        b"file(0-69): sprite/sys/naruto_0.bmp  w: 79 h: 79 row: 10 col: 7\n<bmp_end>\n"
        b"<frame> 0 standing\n sound: data\\m_02.wav\n<frame_end>\n"
        b"<frame> 1 standing\n sound: data\\m_ok.wav\n<frame_end>\n",
    "chars/retired.dat": b"<bmp_begin>\nhead: sprite\\sys\\retired_f.bmp\n<bmp_end>",
    "chars/editor.dat": b"<bmp_begin>\nhead: sprite\\sys\\retired_f.bmp\n<bmp_end>",
    "data/ball.dat":
        b"<bmp_begin>\nfile(0-9): sprite\\sys\\ball.bmp  w: 81 h: 82 row: 4 col: 3\n"
        b"weapon_hit_sound: data\\hit.wav\nweapon_drop_sound: data\\001.wav\n<bmp_end>",
    "bg/sys/leaf/bg.dat": b"name: Leaf\nlayer: bg\\sys\\leaf\\1.bmp\nlayer_end",
    **{f"sprite/sys/{name}.bmp": b"BM" + name.encode() for name in (
        "naruto_f", "naruto_s", "naruto_0", "sasuke_f", "retired_f", "ball")},
    **{f"data/{name}.wav": b"RIFF" + name.encode() for name in ("001", "hit", "m_02", "m_ok", "unused")},
    "bg/sys/leaf/1.bmp": b"BMleaf", "data/ui/menu.bmp": b"BMmenu",
}

# The data first, because the engine needs it before it starts. Then what belongs to one object after the other.
LENT = [
    "data/data.txt", "chars/naruto.dat", "chars/sasuke.dat", "data/ball.dat",
    "sprite/sys/naruto_f.bmp", "sprite/sys/naruto_s.bmp", "sprite/sys/naruto_0.bmp", "data/001.wav",
    "sprite/sys/sasuke_f.bmp", "data/m_ok.wav", "sprite/sys/ball.bmp", "data/hit.wav",
]


def encrypt(text: bytes) -> bytes:
    return bytes((byte + KEY[i % len(KEY)]) & 0xFF for i, byte in enumerate(bytes(123) + text))


class GuestListTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.dist = self.root / "dist"

    def pack(self, mode="zstd", encrypted=False):
        """Writes a `dist/` with the same files in all editions."""
        for folder in ("cas", "manifests"):
            (self.dist / folder).mkdir(parents=True, exist_ok=True)
        cas = build_assets.Cas(self.dist / "cas", mode)
        for edition, family in build_assets.EDITION_FAMILIES.items():
            files = {}
            for path, raw in FILES.items():
                if encrypted and path.endswith(".dat"):
                    raw = encrypt(raw)
                files[path] = cas.put(raw, Path(path).suffix, build_assets.packing_of(path))
            build_assets.write_manifest(self.dist, cas, edition, family, files, {}, {})

    def read(self, folder, edition):
        return json.loads((self.dist / folder / f"{edition}.json").read_text(encoding="utf-8"))

    def contents(self):
        return {path.relative_to(self.dist).as_posix(): path.read_bytes()
                for path in self.dist.rglob("*") if path.is_file()}

    def run_tool(self, *args):
        with patch.object(build_assets, "ROOT", self.root), redirect_stdout(io.StringIO()) as out:
            build_assets.main([*args])
        return out.getvalue()

    def test_an_edition_lends_its_objects_with_their_pictures_and_sounds(self):
        for mode, encrypted in (("zstd", False), ("zstd", True), ("none", True)):
            with self.subTest(mode=mode, encrypted=encrypted):
                self.pack(mode, encrypted)
                for edition, family in build_assets.EDITION_FAMILIES.items():
                    self.assertEqual(self.read("guests", edition), {"edition": edition, "family": family, "paths": LENT})

    def test_the_manifests_know_nothing_of_it(self):
        self.pack()
        self.assertEqual(set(self.read("manifests", "ntsd")), {
            "edition", "family", "fileCount", "compression", "totalBytes", "compressedBytes",
            "bgm", "silentBgm", "characters", "files",
        })
        self.assertEqual(sorted(path.name for path in (self.dist / "manifests").iterdir()),
                         sorted(f"{edition}.json" for edition in build_assets.EDITION_FAMILIES))

    def test_the_lists_can_be_added_to_a_build_that_is_there(self):
        self.pack()
        packed = self.contents()
        for path in (self.dist / "guests").iterdir():
            path.unlink()
        (self.dist / "guests").rmdir()
        self.assertIn(f"guests/ntsd.json：{len(LENT)} 个文件", self.run_tool("--guests-only"))
        self.assertEqual(self.contents(), packed)
        self.run_tool("--guests-only")
        self.assertEqual(self.contents(), packed)

    def test_nothing_is_written_without_all_manifests(self):
        self.pack()
        (self.dist / "manifests/vanilla.json").unlink()
        for path in (self.dist / "guests").iterdir():
            path.unlink()
        with self.assertRaises(SystemExit) as stop:
            self.run_tool("--guests-only")
        self.assertIn("vanilla.json", str(stop.exception))
        self.assertEqual(list((self.dist / "guests").iterdir()), [])

    def test_the_lists_are_not_mixed_up_with_other_actions(self):
        for other in (["--overrides-only"], ["--from-dist", "old"]):
            with self.assertRaises(SystemExit), redirect_stderr(io.StringIO()) as err:
                self.run_tool("--guests-only", *other)
            self.assertIn("--guests-only", err.getvalue())


if __name__ == "__main__":
    unittest.main()
