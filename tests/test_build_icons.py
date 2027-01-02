import io
import pathlib
import shutil
import struct
import sys
import tempfile
import unittest
import zipfile
import zlib
from contextlib import redirect_stderr, redirect_stdout
from unittest.mock import patch

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / "tools"))
import build_icons
from test_web import _build_synthetic_pe_with_bitmaps

WHITE, BLACK = (255, 255, 255), (0, 0, 0)


def dots(side: int) -> list[bytes]:
    """A picture in which no two dots are alike."""
    return [b"".join(bytes((x * 5, y * 5, 200)) for x in range(side)) for y in range(side)]


def old_ico(side: int) -> bytes:
    """An icon with 16 colours and a mask, like that of the original game. Its left half is transparent."""
    palette = b"".join(bytes((i, i * 2, i * 3, 0)) for i in range(16))
    colours = b"".join(bytes(((x * 2 + y) % 16 << 4) | (x * 2 + 1 + y) % 16 for x in range(side // 2)) for y in reversed(range(side)))
    mask = (b"\xff" * (side // 16) + bytes(side // 16)) * side
    dib = struct.pack("<IiiHHIIiiII", 40, side, side * 2, 1, 4, 0, 0, 0, 0, 0, 0) + palette + colours + mask
    return struct.pack("<HHHBBBBHHII", 0, 1, 1, side, side, 16, 0, 1, 4, len(dib), 22) + dib


def read_png(data: bytes) -> tuple[int, list[bytes]]:
    """The number of channels and the rows of a picture that the tool has written."""
    width, height, bits, kind = struct.unpack_from(">IIBB", data, 16)
    channels = {2: 3, 6: 4}[kind]
    body, at = b"", 8
    while at < len(data):
        length, name = struct.unpack_from(">I4s", data, at)
        if name == b"IDAT":
            body += data[at + 8:at + 8 + length]
        at += length + 12
    raw, line = zlib.decompress(body), width * channels + 1
    assert bits == 8 and len(raw) == line * height and not any(raw[::line])
    return channels, [raw[i * line + 1:(i + 1) * line] for i in range(height)]


class BuildIconsTest(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)

    def file(self, name: str, data: bytes) -> pathlib.Path:
        path = self.root / name
        path.write_bytes(data)
        return path

    def run_tool(self, *args) -> tuple[int, str]:
        said = io.StringIO()
        with (
            patch.object(build_icons, "ROOT", self.root), patch.dict("os.environ", LF2_RESOURCES=str(self.root / "resources")),
            patch.object(build_icons, "use_utf8_output"), redirect_stdout(said), redirect_stderr(said),
        ):
            return build_icons.main([str(arg) for arg in args]), said.getvalue()

    def assert_enlarged(self, rows: list[bytes], picture: build_icons.Picture, times: int) -> None:
        """Every dot is repeated `times` times, and there is nothing but ground around them."""
        side, start = len(rows), (len(rows) - picture.side * times) // 2
        for y, row in enumerate(rows):
            for x in range(side):
                from_x, from_y = (x - start) // times, (y - start) // times
                inside = 0 <= from_x < picture.side and 0 <= from_y < picture.side
                expected = picture.rows[from_y][from_x * 3:from_x * 3 + 3] if inside else bytes(picture.ground)
                if row[x * 3:x * 3 + 3] != expected:
                    self.fail(f"{side} dots a side, {x},{y}: {tuple(row[x * 3:x * 3 + 3])}, not {tuple(expected)}")

    def test_an_old_icon_is_read_with_its_palette_and_its_mask(self) -> None:
        picture = build_icons.read_icon(self.file("lf2.ico", old_ico(32)), WHITE)
        self.assertEqual(picture.side, 32)
        for x, y in ((0, 0), (15, 31), (16, 0), (17, 0), (31, 30)):
            colour = (x + y) % 16
            expected = WHITE if x < 16 else (colour * 3, colour * 2, colour)
            self.assertEqual(tuple(picture.rows[y][x * 3:x * 3 + 3]), expected, (x, y))

    def test_the_icon_of_a_program_is_read_from_its_archive(self) -> None:
        program = _build_synthetic_pe_with_bitmaps([("SMALL", build_icons.icon_dib(dots(16))), ("LARGE", build_icons.icon_dib(dots(48)))], 3)
        archive = self.root / "NTSD.zip"
        with zipfile.ZipFile(archive, "w") as out:
            out.writestr("NTSD2.4/ntsd codetool.exe", b"another program")
            out.writestr("NTSD2.4/NTSD.exe", program)
        before = sorted(self.root.rglob("*"))
        for path in (archive, self.file("NTSD.exe", program)):
            picture = build_icons.read_icon(path, BLACK)
            self.assertEqual((picture.side, list(picture.rows), picture.ground), (48, dots(48), BLACK))
        self.assertEqual(sorted(self.root.rglob("*")), sorted([*before, self.root / "NTSD.exe"]), "nothing is unpacked")

    def test_dots_are_repeated_a_whole_number_of_times(self) -> None:
        for side, ground in ((32, WHITE), (48, BLACK)):
            picture = build_icons.Picture(side, tuple(dots(side)), ground)
            out = self.root / str(side)
            build_icons.write_android(picture, out)
            times = {32: (2, 3, 4, 6, 9), 48: (1, 2, 3, 4, 6)}[side]
            for (density, scale), factor in zip(build_icons.ANDROID_DENSITIES.items(), times):
                channels, rows = read_png((out / f"mipmap-{density}" / "ic_launcher_foreground.png").read_bytes())
                self.assertEqual((channels, len(rows)), (3, 108 * scale))
                self.assertLessEqual(side * factor, 72 * scale, "the system may cut off the rest")
                self.assert_enlarged(rows, picture, factor)
            ground_xml = (out / "values" / "ic_launcher_background.xml").read_text(encoding="utf-8")
            self.assertIn("#{:02X}{:02X}{:02X}<".format(*ground), ground_xml)

            path = out / "app.ico"
            build_icons.write_windows(picture, path)
            self.assertEqual(build_icons.read_icon(path, ground).rows, tuple(build_icons.square(picture, 128 if side == 32 else 96)))
            count, = struct.unpack_from("<H", path.read_bytes(), 4)
            widths = [path.read_bytes()[6 + 16 * i] or 256 for i in range(count)]
            self.assertEqual(widths, {32: [16, 32, 64, 128, 256], 48: [16, 32, 48, 96, 256]}[side])
            at = struct.unpack_from("<I", path.read_bytes(), 6 + 16 * (count - 1) + 12)[0]
            self.assert_enlarged(read_png(path.read_bytes()[at:])[1], picture, 256 // side)

    def test_icons_smaller_than_the_picture_are_averages(self) -> None:
        half = build_icons.Picture(32, tuple(bytes((0, 0, 0, 200, 100, 50)) * 16 for _ in range(32)), WHITE)
        self.assertEqual(build_icons.square(half, 16), [bytes((100, 50, 25)) * 16] * 16)
        # Every third dot is spread over two.
        rows = build_icons.square(build_icons.Picture(48, tuple(bytes((90, 90, 90, 0, 0, 0, 30, 30, 30)) * 16 for _ in range(48)), BLACK), 32)
        self.assertEqual(rows, [bytes((60,) * 3 + (20,) * 3) * 16] * 32)

    def test_the_plate_of_a_mac_icon_has_round_corners(self) -> None:
        for side, sizes in ((32, {1024: 26, 128: 3, 64: 2, 32: 1}), (48, {1024: 17, 128: 2, 64: 1})):
            picture = build_icons.Picture(side, tuple(dots(side)), WHITE)
            for size, times in sizes.items():
                channels, rows = read_png(build_icons.mac_picture(picture, size))
                self.assertEqual((channels, len(rows)), (4, size))
                opaque = [(x, y) for y in range(size) for x in range(size) if rows[y][x * 4 + 3] == 255]
                # The colours are those of the plain square, whatever the corners hide.
                plain = build_icons.enlarged(picture, size, times)
                self.assertTrue(all(rows[y][x * 4:x * 4 + 3] == plain[y][x * 3:x * 3 + 3] for x, y in opaque))
                self.assertEqual(rows[0][3], 0)
                middle = [x for x, y in opaque if y == size // 2]
                full = size if size == 32 or (size, side) == (64, 32) else size * 824 / 1024
                self.assertAlmostEqual(len(middle), full, delta=2)

    @unittest.skipUnless(shutil.which("iconutil"), "needs the tool of macOS")
    def test_the_mac_icon_holds_all_sizes(self) -> None:
        path = self.root / "a/b.icns"
        self.assertTrue(build_icons.write_mac(build_icons.Picture(48, tuple(dots(48)), BLACK), path))
        data, at, kinds = path.read_bytes(), 8, set()
        while at < len(data):
            kind, length = struct.unpack_from(">4sI", data, at)
            kinds.add(kind)
            at += length
        self.assertGreaterEqual(kinds, {b"ic07", b"ic08", b"ic09", b"ic10", b"ic11", b"ic12", b"ic13", b"ic14"})

    def test_without_the_files_of_the_games_nothing_is_written(self) -> None:
        code, said = self.run_tool("--out", self.root / "out", "--dist", self.root / "dist")
        self.assertEqual(code, 1)
        self.assertEqual(said.count("图标没有生成：没有 "), 2)
        self.assertEqual(list(self.root.iterdir()), [])

        # One of them is enough for its own icons.
        code, said = self.run_tool("--out", self.root / "out", "--dist", self.root / "dist", "--lf2", self.file("a.ico", old_ico(32)))
        self.assertEqual(code, 1)
        self.assertIn("火影版图标没有生成", said)
        self.assertTrue((self.root / "dist/icons/favicon.ico").is_file())
        self.assertEqual([p.name for p in (self.root / "out/windows").iterdir()], ["lf2.ico"])
        self.assertEqual([p.name for p in (self.root / "out/android").iterdir()], ["lf2"])

    def test_the_icon_with_all_colours_comes_before_the_one_of_the_program(self) -> None:
        best = self.root / "resources/downloads/lf2-original/installer.ico"
        plain = self.root / "LF2-decomp/decompiled/resources/icon/lf2.ico"
        for path, colour in ((best, (200, 150, 110)), (plain, (255, 255, 0))):
            path.parent.mkdir(parents=True)
            path.write_bytes(build_icons.ico([[bytes(colour) * 32] * 32]))

        def made() -> tuple[bytes, str]:
            _, said = self.run_tool("--out", self.root / "out", "--dist", self.root / "dist")
            return build_icons.read_icon(self.root / "out/windows/lf2.ico", WHITE).rows[0][:3], said

        colour, said = made()
        self.assertEqual(colour, bytes((200, 150, 110)))
        self.assertNotIn("改用", said)
        # A file that cannot be read is like one that is not there, and both are explained.
        for prepare, reason in ((lambda: best.write_bytes(b"not an icon"), "不是图标"), (best.unlink, f"没有 {best}")):
            prepare()
            colour, said = made()
            self.assertEqual(colour, bytes((255, 255, 0)))
            self.assertIn(f"原版图标改用 {plain}", said)
            self.assertIn(reason, said)
        # A file that somebody asks for has no substitute.
        code, said = self.run_tool("--out", self.root / "out", "--dist", self.root / "dist", "--lf2", best)
        self.assertEqual(code, 1)
        self.assertIn("原版图标没有生成", said)
        self.assertNotIn("改用", said)

    def test_an_output_folder_that_cannot_be_written_is_explained(self) -> None:
        # Like a `target/` that links to a disk which is not there: something is in the way, but it is no folder.
        blocked = self.file("target", b"")
        code, said = self.run_tool("--out", blocked / "icons", "--dist", self.root / "dist", "--lf2", self.file("a.ico", old_ico(32)))
        self.assertEqual(code, 1)
        self.assertIn("写不进输出目录", said)
        self.assertIn("--out", said)

    def test_files_that_are_no_icons_are_refused(self) -> None:
        good = old_ico(32)
        empty = io.BytesIO()
        with zipfile.ZipFile(empty, "w") as out:
            out.writestr("readme.txt", b"")
        for name, data in {
            "nothing": b"",
            "text": b"not an icon at all",
            "no entries": struct.pack("<HHH", 0, 1, 0),
            "cut off": good[:200],
            "cut off in the list": good[:12],
            "not square": good[:26] + struct.pack("<ii", 32, 32) + good[34:],
            "huge": good[:26] + struct.pack("<ii", 1 << 29, 1 << 30) + good[34:],
            "compressed": good[:38] + struct.pack("<I", 1) + good[42:],
            "another depth": good[:36] + struct.pack("<H", 16) + good[38:],
            "a short palette": good[:54] + struct.pack("<I", 2) + good[58:],
            "a program without an icon": _build_synthetic_pe_with_bitmaps([("TEST", build_icons.icon_dib(dots(16)))]),
            "another archive": empty.getvalue(),
        }.items():
            with self.subTest(name), self.assertRaises(build_icons.IconError):
                build_icons.read_icon(self.file("broken", data), WHITE)


if __name__ == "__main__":
    unittest.main()
