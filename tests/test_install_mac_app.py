import json
import os
import pathlib
import plistlib
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / "tools"))
import install_mac_app


def make_dist(root: pathlib.Path) -> pathlib.Path:
    """A `dist/` with two Kate editions that share one file, and one edition of another family."""
    dist = root / "dist"
    (dist / "manifests").mkdir(parents=True)
    (dist / "cas").mkdir()
    for name in ("shared.bmp.zst", "one.dat.zst", "two.dat.zst", "ntsd.dat.zst", "stale.bmp.zst"):
        (dist / "cas" / name).write_bytes(name.encode())
    for family in ("kate", "vanilla", "ntsd"):
        (dist / "bgm" / family).mkdir(parents=True)
        (dist / "bgm" / family / "main.mp3").write_bytes(family.encode())

    def manifest(edition: str, family: str, files: dict, silent: dict) -> None:
        body = {
            "edition": edition,
            "family": family,
            "bgm": {"bgm/main.wma": f"bgm/{family}/main.mp3"},
            "silentBgm": silent,
            "files": {logical: {"url": f"cas/{name}"} for logical, name in files.items()},
        }
        (dist / "manifests" / f"{edition}.json").write_text(json.dumps(body), encoding="utf-8")

    silent = {"bgm/kate/main.mp3": "bgm/vanilla/main.mp3"}
    manifest("ver1", "kate", {"sprite/a.bmp": "shared.bmp.zst", "data/one.dat": "one.dat.zst"}, silent)
    manifest("ver2", "kate", {"sprite/a.bmp": "shared.bmp.zst", "data/two.dat": "two.dat.zst"}, silent)
    manifest("ntsd", "ntsd", {"data/ntsd.dat": "ntsd.dat.zst"}, {})
    return dist


class InstallMacAppTest(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)
        self.dist = make_dist(self.root)
        self.binary = self.root / "lf2-desktop"
        self.binary.write_bytes(b"client")
        self.dest = self.root / "Applications"

    def install(self, **changes) -> dict:
        options = {
            "dist": self.dist, "binary": self.binary, "dest": self.dest, "name": "LF2 Kate",
            "editions": ["ver2", "ver1"], "version": "abc1234",
        }
        return install_mac_app.install_app(**{**options, **changes})

    def test_the_app_holds_what_its_editions_need_and_nothing_else(self) -> None:
        report = self.install()
        app = self.dest / "LF2 Kate.app"
        self.assertEqual(report["app"], app)
        self.assertEqual(report["editions"], ["ver1", "ver2"])
        assets = app / "Contents" / "Resources" / "dist"
        self.assertEqual(sorted(p.name for p in (assets / "manifests").iterdir()), ["ver1.json", "ver2.json"])
        self.assertEqual(
            sorted(p.name for p in (assets / "cas").iterdir()), ["one.dat.zst", "shared.bmp.zst", "two.dat.zst"]
        )
        # The original music stands in for the silent tracks of the Kate editions.
        self.assertEqual(sorted(p.name for p in (assets / "bgm").iterdir()), ["kate", "vanilla"])
        self.assertEqual(report["bgmFamilies"], ["kate", "vanilla"])
        self.assertEqual((app / "Contents" / "MacOS" / "lf2-desktop").read_bytes(), b"client")
        self.assertFalse((self.dest / ".LF2 Kate.app.partial").exists())

        with open(app / "Contents" / "Info.plist", "rb") as src:
            info = plistlib.load(src)
        self.assertEqual(info["CFBundleExecutable"], "lf2-launcher")
        self.assertEqual(info["CFBundleIdentifier"], "com.github.occcat.lf2-web.lf2-kate")
        self.assertEqual(info["CFBundleVersion"], "abc1234")
        launcher = app / "Contents" / "MacOS" / info["CFBundleExecutable"]
        if os.name == "posix":
            self.assertTrue(os.access(launcher, os.X_OK))

    def test_several_editions_are_offered_in_a_dialog(self) -> None:
        script = install_mac_app.launcher_script("LF2 Kate", ["ver1", "ver2"], ["--scale", "2", "it's"])
        self.assertTrue(script.startswith("#!/bin/sh\n"))
        self.assertIn('set modes to {"凯特原版模式", "凯特隐藏模式 I"}', script)
        self.assertIn('    "凯特隐藏模式 I") ed=ver2 ;;', script)
        self.assertIn('ed="${LF2_EDITION:-}"', script)
        self.assertTrue(script.rstrip().endswith('--edition "$ed" --scale 2 \'it\'"\'"\'s\' "$@"'))

    def test_one_edition_starts_without_a_dialog(self) -> None:
        script = install_mac_app.launcher_script("LF2 NTSD", ["ntsd"], [])
        self.assertNotIn("osascript", script)
        self.assertIn('ed="${LF2_EDITION:-ntsd}"', script)

    def test_an_earlier_install_is_replaced(self) -> None:
        self.install()
        self.install(editions=["ntsd"])
        assets = self.dest / "LF2 Kate.app" / "Contents" / "Resources" / "dist"
        self.assertEqual([p.name for p in (assets / "manifests").iterdir()], ["ntsd.json"])
        self.assertEqual([p.name for p in (assets / "cas").iterdir()], ["ntsd.dat.zst"])

    def test_an_app_of_someone_else_is_left_alone(self) -> None:
        theirs = self.dest / "LF2 Kate.app" / "Contents"
        theirs.mkdir(parents=True)
        with open(theirs / "Info.plist", "wb") as out:
            plistlib.dump({"CFBundleIdentifier": "com.example.other"}, out)
        with self.assertRaisesRegex(install_mac_app.InstallError, "不是这个脚本装的"):
            self.install()
        self.assertTrue((theirs / "Info.plist").is_file())

    def test_missing_inputs_are_named_before_anything_is_written(self) -> None:
        (self.dist / "cas" / "two.dat.zst").unlink()
        with self.assertRaisesRegex(install_mac_app.InstallError, "two.dat.zst"):
            self.install()
        with self.assertRaisesRegex(install_mac_app.InstallError, "vanilla"):
            self.install(editions=["vanilla"])
        with self.assertRaisesRegex(install_mac_app.InstallError, "build_engine.py"):
            self.install(binary=self.root / "absent")
        self.assertFalse(self.dest.exists())

    def test_a_manifest_cannot_reach_outside_cas(self) -> None:
        path = self.dist / "manifests" / "ver1.json"
        body = json.loads(path.read_text(encoding="utf-8"))
        body["files"]["data/evil.dat"] = {"url": "cas/../../secret"}
        path.write_text(json.dumps(body), encoding="utf-8")
        with self.assertRaisesRegex(install_mac_app.InstallError, "不在 cas/ 下"):
            self.install()

    def test_names_that_would_break_the_launcher_are_refused(self) -> None:
        for name in ("", " LF2", ".hidden", "a/b", 'say "hi"', "it's"):
            with self.subTest(name=name), self.assertRaises(install_mac_app.InstallError):
                self.install(name=name)
        self.assertEqual(install_mac_app.bundle_id("凯特版")[: len(install_mac_app.BUNDLE_ID_PREFIX)],
                         install_mac_app.BUNDLE_ID_PREFIX)
        self.assertNotEqual(install_mac_app.bundle_id("凯特版"), install_mac_app.bundle_id("忍者版"))


if __name__ == "__main__":
    unittest.main()
