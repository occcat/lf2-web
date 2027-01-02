import io
import json
import os
import pathlib
import plistlib
import shutil
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from unittest.mock import patch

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
    (dist / "guests").mkdir()
    for edition in ("ver1", "ntsd"):
        (dist / "guests" / f"{edition}.json").write_text(edition, encoding="utf-8")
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
        # Without the list of files for other editions, the fighters of an edition stay at home.
        self.assertEqual([p.name for p in (assets / "guests").iterdir()], ["ver1.json"])
        self.assertEqual(report["withoutGuests"], ["ver2"])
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
        self.assertIn("局域网", info["NSLocalNetworkUsageDescription"])
        launcher = app / "Contents" / "MacOS" / info["CFBundleExecutable"]
        if os.name == "posix":
            self.assertTrue(os.access(launcher, os.X_OK))

    def start(self, editions: list[str], borrowed=(), pick: str = "", **env) -> tuple[str, list[str]]:
        """What the dialog offers, and with what the client starts once `pick` is chosen in it."""
        macos = self.root / "app" / "MacOS"
        macos.mkdir(parents=True, exist_ok=True)
        script = install_mac_app.launcher_script("LF2 Kate", editions, ["--scale", "2", "it's"])
        # It names the program by its full path.
        dialog = self.root / "osascript"
        dialog.write_text(f'#!/bin/sh\nprintf "%s\\n" "$@" > "{self.root}/asked"\necho "{pick}"\n', encoding="utf-8")
        script = script.replace("/usr/bin/osascript", f'"{dialog}"')
        (macos / "lf2-launcher").write_text(script, encoding="utf-8")
        client = macos / "lf2-desktop"
        client.write_text('#!/bin/sh\nprintf "%s\\n" "$@"\n', encoding="utf-8")
        for file in (dialog, client):
            file.chmod(0o755)
        home = self.root / "home"
        manifests = home / install_mac_app.BORROWED_DIR / "manifests"
        shutil.rmtree(home, ignore_errors=True)
        manifests.mkdir(parents=True)
        for edition in borrowed:
            (manifests / f"{edition}.json").write_text("{}", encoding="utf-8")
        asked = self.root / "asked"
        asked.unlink(missing_ok=True)
        done = subprocess.run(
            ["/bin/sh", str(macos / "lf2-launcher"), "--windowed"], env={"PATH": "/usr/bin:/bin", "HOME": str(home), **env},
            capture_output=True, text=True, encoding="utf-8", check=True,
        )
        self.assertEqual(done.stderr, "")
        return asked.read_text(encoding="utf-8") if asked.exists() else "", done.stdout.splitlines()

    @unittest.skipUnless(os.name == "posix", "needs a shell")
    def test_several_editions_are_offered_in_a_dialog(self) -> None:
        asked, started = self.start(["ver1", "ver2"], pick="凯特隐藏模式 I")
        self.assertIn('set modes to {"凯特原版模式", "凯特隐藏模式 I"}\n', asked)
        self.assertIn('default items {"凯特原版模式"}', asked)
        self.assertEqual(started[2:], ["--edition", "ver2", "--scale", "2", "it's", "--windowed"])
        self.assertEqual(self.start(["ver1", "ver2"])[1], [], "called off")
        self.assertEqual(self.start(["ver1", "ver2"], LF2_EDITION="ver2")[0], "")

    @unittest.skipUnless(os.name == "posix", "needs a shell")
    def test_one_edition_starts_without_a_dialog(self) -> None:
        asked, started = self.start(["ntsd"])
        self.assertEqual(asked, "")
        self.assertEqual(started[2:4], ["--edition", "ntsd"])

    @unittest.skipUnless(os.name == "posix", "needs a shell")
    def test_what_came_from_other_players_is_offered_last(self) -> None:
        asked, started = self.start(["ntsd"], borrowed=["ntsd", "ver3"], pick="凯特隐藏模式 II（联机得到）")
        self.assertIn('set modes to {"NTSD 2.4", "凯特隐藏模式 II（联机得到）"}\n', asked)
        self.assertIn('default items {"NTSD 2.4"}', asked)
        self.assertEqual(started[2:4], ["--edition", "ver3"])

    def test_the_app_has_an_icon_when_there_is_one(self) -> None:
        contents = self.dest / "LF2 Kate.app" / "Contents"
        icns = self.root / "made.icns"
        icns.write_bytes(b"icns")
        self.install(icon=icns)
        info = plistlib.loads((contents / "Info.plist").read_bytes())
        self.assertEqual(info["CFBundleIconFile"], "AppIcon")
        self.assertEqual((contents / "Resources" / "AppIcon.icns").read_bytes(), b"icns")
        # The files of the game it comes from are not on every computer.
        self.install()
        self.assertNotIn("CFBundleIconFile", plistlib.loads((contents / "Info.plist").read_bytes()))
        self.assertEqual([p.name for p in (contents / "Resources").iterdir()], ["dist"])

    def test_only_an_app_with_nothing_but_ntsd_gets_the_icon_of_ntsd(self) -> None:
        made = []
        with (
            patch.object(install_mac_app, "load", lambda name: name),
            patch.object(install_mac_app, "write_mac", lambda picture, path: made.append(picture) or True),
        ):
            for editions in (["ntsd"], ["ver1", "ver2", "ver3"], ["vanilla"], ["ver1", "ntsd"]):
                install_mac_app.make_icon(editions, self.root / "AppIcon.icns")
        self.assertEqual(made, ["ntsd", "lf2", "lf2", "lf2"])

    @unittest.skipUnless(sys.platform == "darwin", "installs on macOS only")
    def test_a_missing_icon_does_not_stop_the_installation(self) -> None:
        said = io.StringIO()
        args = ["--dist", str(self.dist), "--binary", str(self.binary), "--dest", str(self.dest), "--editions", "ver1"]
        with (
            patch.object(install_mac_app, "load", side_effect=install_mac_app.IconError("没有 lf2.ico")),
            patch.object(install_mac_app, "use_utf8_output"),
            redirect_stdout(said),
        ):
            self.assertEqual(install_mac_app.main(args), 0)
        self.assertIn("没有做出图标，用系统默认的：没有 lf2.ico", said.getvalue())
        self.assertTrue((self.dest / "LF2 Kate.app" / "Contents" / "MacOS" / "lf2-launcher").is_file())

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
