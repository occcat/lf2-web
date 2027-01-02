import json
import pathlib
import sys
import tempfile
import unittest
import zipfile

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / "tools"))
import build_android
from game_files import GameFilesError, collect


class BuildAndroidTest(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)
        self.dist = self.root / "dist"
        self.write("cas/a.dat.zst", b"a" * 1000)
        self.write("cas/stale.dat.zst", b"stale")
        self.write("bgm/ntsd/main.mp3", b"music")
        self.write("bgm/kate/main.mp3", b"other music")
        manifest = {"files": {"data/a.dat": {"url": "cas/a.dat.zst"}}, "bgm": {"bgm/main.wma": "bgm/ntsd/main.mp3"}}
        self.write("manifests/ntsd.json", json.dumps(manifest).encode())

    def write(self, name: str, data: bytes) -> None:
        path = self.dist / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)

    def pack(self) -> pathlib.Path:
        return build_android.pack(collect(self.dist, ["ntsd"]).files, self.root / "game")

    def test_the_archive_holds_what_the_edition_needs(self) -> None:
        archive = self.pack()
        with zipfile.ZipFile(archive) as packed:
            self.assertEqual(packed.namelist(), ["bgm/ntsd/main.mp3", "cas/a.dat.zst", "manifests/ntsd.json"])
            self.assertEqual(packed.read("bgm/ntsd/main.mp3"), b"music")

    def test_the_archive_has_a_new_name_only_if_something_changed(self) -> None:
        first = self.pack()
        self.write("cas/stale.dat.zst", b"still not needed")
        self.assertEqual(self.pack(), first)
        self.write("bgm/ntsd/main.mp3", b"tunes")
        second = self.pack()
        self.assertNotEqual(second, first)
        # The app takes the only one that is there.
        self.assertEqual(list(second.parent.iterdir()), [second])

    def test_a_missing_file_is_named(self) -> None:
        (self.dist / "cas/a.dat.zst").unlink()
        with self.assertRaisesRegex(GameFilesError, "a.dat.zst"):
            self.pack()

    def test_an_app_can_do_without_an_icon(self) -> None:
        res = self.root / "res"
        (self.root / "icons/android/lf2/res/values").mkdir(parents=True)
        self.assertEqual(build_android.make_icon("lf2", res, self.root / "icons"), "")
        self.assertTrue((res / "values").is_dir())
        self.assertIn("ntsd", build_android.make_icon("ntsd", res, self.root / "icons"))
        # What the other one had does not stay.
        self.assertFalse(res.exists())

    def test_every_app_has_its_flavor(self) -> None:
        flavors = (build_android.ANDROID / "app" / "build.gradle.kts").read_text(encoding="utf-8")
        for name, app in build_android.APPS.items():
            self.assertIn(f'"{name}" to "{app.name}"', flavors)

    def test_the_app_knows_every_edition(self) -> None:
        source = build_android.ANDROID / "app/src/main/kotlin/lf2/shell/StartActivity.kt"
        labels = source.read_text(encoding="utf-8")
        for edition in build_android.EDITION_LABELS:
            self.assertIn(f'"{edition}" to R.string.edition_{edition}', labels)


if __name__ == "__main__":
    unittest.main()
