"""Run the server with files on another origin on made-up files."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from urllib.error import HTTPError
from urllib.request import HTTPRedirectHandler, ProxyHandler, Request, build_opener

ROOT = Path(__file__).resolve().parents[1]


class Stay(HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


class StorageServerTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        root = Path(folder.name)
        (root / "tools").mkdir()
        for name in ("console.py", "server.py", "storage_server.py"):
            shutil.copyfile(ROOT / "tools" / name, root / "tools" / name)
        for name, content in {
            "index.html": b"index", "cas/small.dat": b"small", "cas/large.bmp": b"large" * 100,
            "bgm/kate/one.mp3": b"silent" * 100, "bgm/vanilla/one.mp3": b"music" * 100,
            "manifests/ver1.json": json.dumps({
                "files": {"data/a.dat": {"url": "cas/small.dat"}, "sprite/a.bmp": {"url": "cas/large.bmp"}},
                "bgm": {"bgm/one.wma": "bgm/kate/one.mp3"}, "silentBgm": {"bgm/kate/one.mp3": "bgm/vanilla/one.mp3"},
            }).encode(),
        }.items():
            (root / "dist" / name).parent.mkdir(parents=True, exist_ok=True)
            (root / "dist" / name).write_bytes(content)
        self.root = root

    def start(self, *options):
        server = subprocess.Popen(
            [sys.executable, self.root / "tools/storage_server.py", "0", "--min-size", "100", *options],
            stdout=subprocess.PIPE, encoding="utf-8",
        )
        self.addCleanup(server.stdout.close)
        self.addCleanup(server.wait)
        self.addCleanup(server.terminate)
        words = server.stdout.readline().split()
        return [word for word in words if word.startswith("http")]

    def get(self, url, **headers):
        try:
            with build_opener(ProxyHandler({}), Stay).open(Request(url, headers=headers), timeout=5) as response:
                return response.status, response.read(), response.headers
        except HTTPError as error:
            with error:
                return error.code, error.read(), error.headers

    def test_large_files_have_links_to_the_other_origin(self):
        site, storage = self.start()
        manifest = json.loads(self.get(site + "manifests/ver1.json?v=1")[1])
        self.assertEqual({path: file["url"] for path, file in manifest["files"].items()},
                         {"data/a.dat": "cas/small.dat", "sprite/a.bmp": storage + "cas/large.bmp"})
        self.assertEqual(manifest["bgm"], {"bgm/one.wma": storage + "bgm/kate/one.mp3"})
        self.assertEqual(manifest["silentBgm"], {storage + "bgm/kate/one.mp3": storage + "bgm/vanilla/one.mp3"})

        status, body, headers = self.get(storage + "cas/large.bmp", Origin=site.rstrip("/"))
        self.assertEqual((status, body, headers["Access-Control-Allow-Origin"]), (200, b"large" * 100, site.rstrip("/")))
        self.assertIsNone(self.get(storage + "cas/large.bmp")[2]["Access-Control-Allow-Origin"])
        self.assertEqual([self.get(storage + path)[0] for path in ("cas/missing.bmp", "index.html")], [403, 403])
        self.assertEqual(self.get(site)[1], b"index")

    def test_the_browser_is_sent_on(self):
        site, storage = self.start("--redirect")
        self.assertEqual(json.loads(self.get(site + "manifests/ver1.json")[1])["files"]["sprite/a.bmp"]["url"], "cas/large.bmp")
        status, _, headers = self.get(site + "cas/large.bmp")
        self.assertEqual((status, headers["Location"]), (302, storage + "cas/large.bmp"))
        self.assertEqual(self.get(site + "cas/small.dat")[:2], (200, b"small"))

    def test_links_expire(self):
        site, _ = self.start("--expire", "0.3")
        link = json.loads(self.get(site + "manifests/ver1.json")[1])["files"]["sprite/a.bmp"]["url"]
        self.assertEqual(self.get(link)[0], 200)
        time.sleep(0.4)
        self.assertEqual(self.get(link)[0], 403)


if __name__ == "__main__":
    unittest.main()
