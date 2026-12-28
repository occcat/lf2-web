"""Publish made-up files to a made-up bucket."""
from contextlib import redirect_stderr, redirect_stdout
from datetime import datetime, timedelta, timezone
import hashlib
from http.server import BaseHTTPRequestHandler, HTTPServer
import io
import json
from pathlib import Path
import sys
import tempfile
import threading
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import publish_assets
from publish_assets import Storage

NOW = datetime(2026, 12, 28, tzinfo=timezone.utc)
BASE = "https://files.example.com/lf2"


class Bucket:
    """What boto3's client does with a bucket called `games`, in pages of two objects."""

    def __init__(self):
        self.objects = {}
        self.puts = []
        self.broken = None
        self.rules = None

    def list_objects_v2(self, Bucket, Prefix, ContinuationToken="0"):
        keys = sorted(key for key in self.objects if key.startswith(Prefix))
        start = int(ContinuationToken)
        page = {"IsTruncated": start + 2 < len(keys), "NextContinuationToken": str(start + 2)}
        entries = [{"Key": key, "Size": len(self.objects[key]["Body"]), "LastModified": self.objects[key]["LastModified"]}
                   for key in keys[start:start + 2]]
        return {**page, "Contents": entries} if entries else page

    def head_object(self, Bucket, Key):
        return {"Metadata": self.objects[Key]["Metadata"]}

    def get_object(self, Bucket, Key):
        return {"Body": io.BytesIO(self.objects[Key]["Body"])}

    def put_object(self, Bucket, Key, **what):
        if Key == self.broken:
            raise ConnectionError(Key)
        self.puts.append(Key)
        self.objects[Key] = {"Metadata": {}, "LastModified": NOW, **what}

    def delete_object(self, Bucket, Key):
        del self.objects[Key]

    def get_bucket_cors(self, Bucket):
        if self.rules is None:
            error = Exception("no rules")
            error.response = {"Error": {"Code": "NoSuchCORSConfiguration"}}
            raise error
        return {"CORSRules": self.rules}

    def put_bucket_cors(self, Bucket, CORSConfiguration):
        self.rules = CORSConfiguration["CORSRules"]


class PublishAssetsTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.dist, self.out = self.root / "dist", self.root / "out"
        self.bucket = Bucket()
        self.storage = Storage(self.bucket, "games", "/lf2/")
        self.small = self.asset(b"small")
        self.large = self.asset(b"large" * 20, ".bmp.zst")
        self.music = self.track("bgm/kate/one.mp3", b"silent" * 20)
        self.loud = self.track("bgm/vanilla/one.mp3", b"music" * 30)
        self.manifest("ver1", self.small, self.large)
        self.manifest("ver2", self.large)

    def asset(self, content, suffix=".txt"):
        name = f"cas/{hashlib.sha256(content).hexdigest()[:20]}{suffix}"
        return self.track(name, content)

    def track(self, name, content):
        (self.dist / name).parent.mkdir(parents=True, exist_ok=True)
        (self.dist / name).write_bytes(content)
        return name

    def manifest(self, edition, *assets):
        files = {}
        for i, name in enumerate(assets):
            content = (self.dist / name).read_bytes()
            files[f"data/{i}"] = {"url": name, "size": 7, "sha256": hashlib.sha256(content).hexdigest()}
        manifest = {"edition": edition, "bgm": {"bgm/one.wma": self.music, "data/one.wma": self.music},
                    "silentBgm": {self.music: self.loud, self.loud: None}, "files": files}
        self.track(f"manifests/{edition}.json", json.dumps(manifest).encode())

    def publish(self, **options):
        before = {path: path.read_bytes() for path in self.dist.rglob("*") if path.is_file()}
        self.bucket.puts.clear()
        try:
            return self.quietly(publish_assets.publish, self.dist, self.out, self.storage, **options)
        finally:
            after = {path: path.read_bytes() for path in self.dist.rglob("*") if path.is_file()}
            self.assertEqual(after, before, "dist/ stays as it is")

    def quietly(self, call, *args, **options):
        with redirect_stdout(io.StringIO()) as said:
            call(*args, **options)
        return said.getvalue()

    def written(self, edition):
        return json.loads((self.out / f"{edition}.json").read_text(encoding="utf-8"))

    def test_files_go_first_and_manifests_last(self):
        self.publish(base_url=BASE)
        assets = [f"lf2/{name}" for name in (self.small, self.large, self.music, self.loud)]
        self.assertEqual(sorted(self.bucket.puts[:4]), sorted(assets))
        self.assertEqual(self.bucket.puts[4:], ["lf2/manifests/ver1.json", "lf2/manifests/ver2.json"])
        for name in ("ver1", "ver2"):
            stored = self.bucket.objects[f"lf2/manifests/{name}.json"]["Body"]
            self.assertEqual(stored, (self.out / f"{name}.json").read_bytes())

    def test_everything_can_go_to_the_storage(self):
        self.publish(base_url=BASE + "/")
        manifest = self.written("ver1")
        self.assertEqual([file["url"] for file in manifest["files"].values()],
                         [f"{BASE}/{self.small}", f"{BASE}/{self.large}"])
        self.assertEqual(manifest["bgm"], {"bgm/one.wma": f"{BASE}/{self.music}", "data/one.wma": f"{BASE}/{self.music}"})
        self.assertEqual(manifest["silentBgm"], {f"{BASE}/{self.music}": f"{BASE}/{self.loud}", f"{BASE}/{self.loud}": None})
        original = json.loads((self.dist / "manifests/ver1.json").read_text())
        self.assertEqual(manifest["edition"], "ver1")
        for path, file in original["files"].items():
            self.assertEqual({**manifest["files"][path], "url": file["url"]}, file, "nothing but the link changes")

    def test_files_below_the_threshold_stay_here(self):
        self.publish(base_url=BASE, min_size=120)
        manifest = self.written("ver1")
        self.assertEqual([file["url"] for file in manifest["files"].values()], [self.small, self.large])
        # One track has exactly as many bytes as the threshold, the other has more.
        self.assertEqual(manifest["silentBgm"], {f"{BASE}/{self.music}": f"{BASE}/{self.loud}", f"{BASE}/{self.loud}": None})
        self.assertEqual({key for key in self.bucket.objects if "/manifests/" not in key},
                         {f"lf2/{self.music}", f"lf2/{self.loud}"})
        self.publish(base_url=BASE, min_size=121)
        self.assertEqual(self.written("ver1")["silentBgm"], {self.music: f"{BASE}/{self.loud}", f"{BASE}/{self.loud}": None})

    def test_without_a_storage_everything_stays_here(self):
        self.storage = None
        self.publish()
        self.assertEqual(self.written("ver1"), json.loads((self.dist / "manifests/ver1.json").read_text()))

    def test_the_website_can_redirect_instead(self):
        self.publish()
        self.assertEqual(self.written("ver1"), json.loads((self.dist / "manifests/ver1.json").read_text()))
        self.assertIn(f"lf2/{self.large}", self.bucket.objects)

    def test_objects_say_what_they_are_and_how_long_to_keep_them(self):
        self.publish(base_url=BASE)
        kept = {key: (entry["ContentType"], entry["CacheControl"]) for key, entry in self.bucket.objects.items()}
        forever = "public, max-age=31536000, immutable"
        self.assertEqual(kept[f"lf2/{self.large}"], ("application/zstd", forever))
        self.assertEqual(kept[f"lf2/{self.small}"], ("text/plain", forever))
        self.assertEqual(kept[f"lf2/{self.music}"], ("audio/mpeg", "no-cache"))
        self.assertEqual(kept["lf2/manifests/ver1.json"], ("application/json", "no-cache"))
        self.assertNotIn("ContentEncoding", self.bucket.objects[f"lf2/{self.large}"])

    def test_what_is_there_is_not_uploaded_again(self):
        self.publish(base_url=BASE)
        manifests = ["lf2/manifests/ver1.json", "lf2/manifests/ver2.json"]
        self.publish(base_url=BASE)
        self.assertEqual(self.bucket.puts, manifests)
        # A track with the same name and size may be another one, and one of another tool may be anything.
        self.track(self.music, b"SILENT" * 20)
        self.bucket.objects[f"lf2/{self.loud}"]["Metadata"] = {}
        self.publish(base_url=BASE)
        self.assertEqual(sorted(self.bucket.puts), sorted([f"lf2/{self.music}", f"lf2/{self.loud}", *manifests]))
        self.assertEqual(self.bucket.objects[f"lf2/{self.music}"]["Body"], b"SILENT" * 20)
        # An asset that has come out too short is replaced.
        self.bucket.objects[f"lf2/{self.large}"]["Body"] = b"lar"
        self.publish(base_url=BASE)
        self.assertEqual(self.bucket.puts, [f"lf2/{self.large}", *manifests])

    def test_a_failure_leaves_the_manifests_alone(self):
        for broken in (self.large, self.music):
            self.bucket.objects.clear()
            self.bucket.broken = f"lf2/{broken}"
            with self.assertRaises(ConnectionError):
                self.publish(base_url=BASE)
            self.assertFalse([key for key in self.bucket.objects if "manifests" in key])
            self.assertFalse(self.out.exists())
        there = set(self.bucket.objects)
        self.bucket.broken = None
        self.publish(base_url=BASE)
        self.assertFalse(there & set(self.bucket.puts), "the next attempt goes on from there")
        self.assertIn(f"lf2/{self.music}", self.bucket.puts)

    def test_damaged_and_missing_files_stop_everything(self):
        self.track(self.large, b"damaged")
        with self.assertRaisesRegex(SystemExit, self.large):
            self.publish(base_url=BASE)
        (self.dist / self.large).unlink()
        with self.assertRaisesRegex(SystemExit, self.large):
            self.publish(base_url=BASE)
        self.assertEqual(self.bucket.objects, {})

    def test_links_to_other_places_are_not_followed(self):
        for link in ("https://example.com/cas/a.txt", "cas/../../secret", "/cas/a.txt", "cas/.env"):
            self.track("manifests/ver1.json", json.dumps({"files": {"a": {"url": link}}}).encode())
            with self.assertRaises(SystemExit):
                self.publish(base_url=BASE)
        self.assertEqual(self.bucket.objects, {})

    def age(self, **by):
        for entry in self.bucket.objects.values():
            entry["LastModified"] = NOW - timedelta(**by)

    def cleanup(self, confirm=None):
        return self.quietly(publish_assets.cleanup, self.storage, confirm, now=NOW)

    def test_cleanup_only_deletes_what_no_manifest_names(self):
        self.publish(base_url=BASE)
        old, others = f"lf2/{self.small}", ["lf2/readme.txt", "elsewhere/cas/1.txt", f"next/{self.small}", "manifests/app.json"]
        self.manifest("ver1", self.asset(b"new"))
        self.publish(base_url=BASE)
        for key in others:
            self.bucket.put_object("games", key, Body=b'{"name": "app"}')
        self.age(days=2)
        everything = set(self.bucket.objects)

        said = self.cleanup()
        self.assertIn(old, said)
        self.assertIn("--confirm games", said)
        self.assertEqual(set(self.bucket.objects), everything, "only shows them")
        with self.assertRaises(SystemExit):
            self.cleanup("other")
        self.assertEqual(set(self.bucket.objects), everything)
        self.cleanup("games")
        self.assertEqual(set(self.bucket.objects), everything - {old})

    def test_cleanup_respects_every_manifest_and_every_kind_of_link(self):
        self.publish(base_url=BASE)
        old, signed = self.asset(b"old"), self.asset(b"signed")
        for name in (old, signed):
            self.bucket.put_object("games", f"lf2/{name}", Body=b"x")
        manifest = {"files": {"a": {"url": old}, "b": {"url": f"https://a.example/bgm/{signed}?next=/cas/no.txt"}}}
        self.bucket.put_object("games", "staging/manifests/ver1.json", Body=json.dumps(manifest).encode())
        self.age(days=2)
        everything = set(self.bucket.objects)
        self.cleanup("games")
        self.assertEqual(set(self.bucket.objects), everything)

    def test_cleanup_keeps_what_has_just_arrived(self):
        self.publish(base_url=BASE)
        self.bucket.put_object("games", "lf2/cas/coming.txt", Body=b"x")
        self.age(hours=23)
        self.cleanup("games")
        self.assertIn("lf2/cas/coming.txt", self.bucket.objects)

    def test_cleanup_deletes_nothing_when_the_manifests_are_no_help(self):
        self.bucket.put_object("games", "lf2/cas/1.txt", Body=b"x")
        self.age(days=2)
        with self.assertRaises(SystemExit):
            self.cleanup("games")
        for broken in (b"<html>", b'{"files": [1]}', b'{"files": {"a": {"url": "https://example.com/1.txt"}}}'):
            self.bucket.put_object("games", "lf2/manifests/ver1.json", Body=broken)
            with self.assertRaises(SystemExit):
                self.cleanup("games")
        self.assertIn("lf2/cas/1.txt", self.bucket.objects)

    def test_cors_adds_a_rule_only_when_it_is_needed(self):
        def allow(*origins):
            self.quietly(publish_assets.allow_origins, self.storage, origins)

        allow("https://a.example")
        first = {"AllowedMethods": ["GET", "HEAD"], "AllowedOrigins": ["https://a.example"], "MaxAgeSeconds": 86400}
        self.assertEqual(self.bucket.rules, [first])
        allow("https://a.example")
        self.assertEqual(self.bucket.rules, [first])
        allow("https://a.example", "https://b.example")
        self.assertEqual(self.bucket.rules, [first, {**first, "AllowedOrigins": ["https://b.example"]}])
        self.bucket.rules = [{"AllowedMethods": ["GET"], "AllowedOrigins": ["*"]}]
        allow("https://c.example")
        self.assertEqual(len(self.bucket.rules), 1)

    def test_check_reads_a_file_the_way_the_page_does(self):
        good = {"Access-Control-Allow-Origin": "https://a.example", "Cache-Control": "immutable"}
        answer = {}
        large = (self.dist / self.large).read_bytes()

        class Files(BaseHTTPRequestHandler):
            def do_GET(self):
                asked.append((self.path, self.headers["Origin"]))
                self.send_response(answer["status"])
                for name, value in answer["headers"].items():
                    self.send_header(name, value)
                self.end_headers()
                self.wfile.write(answer["body"])

            def log_message(self, *args):
                pass

        asked = []
        server = HTTPServer(("127.0.0.1", 0), Files)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        threading.Thread(target=server.serve_forever, daemon=True).start()

        def check(status=200, headers=good, body=large):
            answer.update(status=status, headers=headers, body=body)
            with redirect_stdout(io.StringIO()):
                return publish_assets.check(self.dist, f"http://127.0.0.1:{server.server_port}/lf2", ["https://a.example"])

        with mock.patch.dict("os.environ", {"no_proxy": "*"}):
            self.assertTrue(check())
            self.assertEqual(asked, [(f"/lf2/{self.large}", "https://a.example")], "a compressed file tells more")
            self.assertFalse(check(status=403))
            self.assertFalse(check(body=b"other"))
            self.assertFalse(check(headers={**good, "Content-Encoding": "zstd"}))
            self.assertFalse(check(headers={"Cache-Control": "immutable"}))
            self.assertFalse(check(headers={"Access-Control-Allow-Origin": "*"}))

    def run_main(self, *args, **environment):
        with mock.patch.dict("os.environ", environment), redirect_stdout(io.StringIO()) as said, redirect_stderr(said):
            publish_assets.main([str(arg) for arg in args])
        return said.getvalue()

    def test_a_dry_run_counts_both_sides_and_connects_to_nothing(self):
        with mock.patch.object(publish_assets, "connect", side_effect=AssertionError):
            said = self.run_main("publish", "--dist", self.dist, "--dry-run", "--bucket", "games", "--base-url", BASE,
                                 LF2_ASSET_MIN_SIZE="101")
            self.assertEqual([line.partition("，")[0] for line in said.splitlines()], [
                "上传 cas/：0 个文件", "上传 bgm/：2 个文件", "留在服务端 cas/：2 个文件", "留在服务端 bgm/：0 个文件"])
            self.assertIn("105 字节", said)
            said = self.run_main("publish", "--dist", self.dist, "--dry-run")
            self.assertIn("上传 bgm/：0 个文件", said)

    def test_contradicting_options_are_refused(self):
        inside = self.dist / "manifests"
        for options in (
            ["--out", self.out, "--bucket", "games"],
            ["--out", self.out, "--bucket", "games", "--base-url", BASE, "--redirect"],
            ["--out", self.out, "--base-url", BASE],
            ["--bucket", "games", "--base-url", BASE],
            ["--out", inside, "--bucket", "games", "--base-url", BASE],
            ["--out", self.out, "--bucket", "games", "--base-url", "https://me:secret@example.com"],
        ):
            with self.subTest(options), self.assertRaises(SystemExit) as stopped:
                self.run_main("publish", "--dist", self.dist, *options)
            self.assertNotIn("secret", str(stopped.exception))
        self.assertFalse(self.out.exists())

    def test_a_missing_boto3_is_explained(self):
        with mock.patch.dict(sys.modules, {"boto3": None}), self.assertRaisesRegex(SystemExit, "requirements-publish.txt"):
            self.run_main("cleanup", "--bucket", "games")
        # Without a storage it is not needed.
        with mock.patch.dict(sys.modules, {"boto3": None}):
            self.run_main("publish", "--dist", self.dist, "--out", self.out)


if __name__ == "__main__":
    unittest.main()
