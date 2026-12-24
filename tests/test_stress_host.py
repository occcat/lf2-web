"""Transfer checks run over loopback with synthetic files, never with game resources."""
import contextlib
import io
import json
from pathlib import Path
import sys
import tarfile
import tempfile
import threading
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import stress_host


def fake_dist(root: Path) -> Path:
    (root / "cas").mkdir(parents=True)
    (root / "manifests").mkdir()
    for name in ("shared.dat", "unlisted.dat", *(f"{e}.bmp" for e in stress_host.EDITIONS)):
        (root / "cas" / name).write_bytes(name.encode() * 1000)
    for edition in stress_host.EDITIONS:
        files = {"data/data.txt": {"url": "cas/shared.dat"}, "sprite/a.bmp": {"url": f"cas/{edition}.bmp"}}
        (root / "manifests" / f"{edition}.json").write_text(json.dumps({"files": files}), encoding="utf-8")
    return root


class StressHostTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.dist = fake_dist(self.root / "from")
        self.archive = self.root / "assets.tar.gz"
        for redirect in (contextlib.redirect_stdout, contextlib.redirect_stderr):
            quiet = redirect(io.StringIO())
            quiet.__enter__()
            self.addCleanup(quiet.__exit__, None, None, None)

    def server(self, client=None):
        server = stress_host.OneFileServer("127.0.0.1", self.archive, client)
        self.addCleanup(server.server_close)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.shutdown)
        return server

    def test_only_files_named_by_the_manifests_arrive(self):
        stress_host.pack(self.dist, self.archive)
        server = self.server("127.0.0.1")
        target = self.root / "to"
        count = stress_host.fetch(server.url, stress_host.sha256_of(self.archive), target, "127.0.0.1")
        self.assertEqual(count, 11)
        self.assertTrue(server.delivered.wait(5))
        arrived = sorted(p.relative_to(target).as_posix() for p in target.rglob("*") if p.is_file())
        self.assertEqual(arrived, stress_host.manifest_members(self.dist))
        self.assertNotIn("cas/unlisted.dat", arrived)

    def test_wrong_client_token_or_digest_is_refused(self):
        stress_host.pack(self.dist, self.archive)
        digest = stress_host.sha256_of(self.archive)
        target = self.root / "to"
        with self.assertRaisesRegex(ValueError, "404"):
            stress_host.fetch(self.server("127.0.0.2").url, digest, target)
        server = self.server()
        with self.assertRaisesRegex(ValueError, "404"):
            stress_host.fetch(server.url + "x", digest, target)
        self.assertFalse(server.delivered.is_set())
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            stress_host.fetch(server.url, "0" * 64, target)
        self.assertFalse(target.exists())

    def test_unexpected_paths_are_refused(self):
        for name in ("../escape.dat", "cas/../../escape.dat", "bgm/song.mp3"):
            with self.subTest(name=name):
                with tarfile.open(self.archive, "w:gz") as tar:
                    tar.add(self.dist / "cas" / "shared.dat", arcname=name)
                with self.assertRaisesRegex(ValueError, "意外的条目"):
                    stress_host.unpack(self.archive, self.root / "to")
        self.assertFalse((self.root / "escape.dat").exists())
        manifest = self.dist / "manifests" / "ntsd.json"
        manifest.write_text(json.dumps({"files": {"x": {"url": "../secret"}}}), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "意外的资源地址"):
            stress_host.manifest_members(self.dist)

    def test_nothing_is_left_when_nobody_downloads(self):
        self.assertFalse(stress_host.serve(self.dist, "127.0.0.1", None, 0.01))
        with self.assertRaises(SystemExit):
            stress_host.main(["serve", "--bind", "0.0.0.0"])


if __name__ == "__main__":
    unittest.main()
