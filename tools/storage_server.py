"""Serves dist/ with the large files on another origin, the way an object storage would have them, or over a slow line.

    python tools/storage_server.py [port] [--min-size 65536] [--redirect] [--expire 60]
                                   [--rate 1.5] [--delay 100] [--storage-delay 40] [--assets dir]

The page and the small files come from `port`, the others from the port after it. That one answers other origins only
with CORS headers, and with 403 for what it does not have. The manifests list complete links to it, or with --redirect
stay as they are, and the page's own server sends the browser on. With --expire, a link works for that many seconds.

--rate is what the line of the player takes, in megabytes a second, for both origins together. Every answer comes after
--delay milliseconds, or --storage-delay from the other origin. A browser opens six connections to an origin, because
this server only speaks HTTP/1.1. `--min-size inf` keeps everything on one origin.
"""
import argparse
from functools import partial
import http.server
import io
import json
from pathlib import Path
import threading
import time
from urllib.parse import parse_qs, urlsplit

from console import use_utf8_output
from server import DIST, Handler, ThreadingHTTPServer


class Line:
    """One line for all connections: whoever sends next waits for those before."""

    def __init__(self, megabytes):
        self.rate = megabytes * 1_000_000
        self.free = 0.0
        self.lock = threading.Lock()

    def carry(self, size):
        with self.lock:
            self.free = free = max(time.monotonic(), self.free) + size / self.rate
        time.sleep(max(0.0, free - time.monotonic()))


class SlowHandler(Handler):
    line = None
    delay = 0.0  # Seconds.

    def translate_path(self, path):
        file = super().translate_path(path)
        name = Path(file).relative_to(self.directory)
        moved = self.assets and name.parts[:1] in (("cas",), ("manifests",), ("bgm",))
        return str(self.assets / name) if moved else file

    def send_head(self):
        time.sleep(self.delay)
        return super().send_head()

    def copyfile(self, source, outputfile):
        while piece := source.read(16384):
            if self.line:
                self.line.carry(len(piece))
            outputfile.write(piece)


class Storage(SlowHandler):
    def __init__(self, *args, site, options, **kwargs):
        self.site = site
        self.line, self.delay, self.assets = options.line, options.storage_delay / 1000, options.assets
        super().__init__(*args, **kwargs)

    def send_head(self):
        link = urlsplit(self.path)
        until = float(parse_qs(link.query).get("until", ["inf"])[0])
        if not link.path.startswith(("/cas/", "/bgm/")) or not Path(self.translate_path(self.path)).is_file() or time.time() > until:
            self.send_error(403)
            return None
        return super().send_head()

    def end_headers(self):
        # Like S3, only for requests that ask for it. The browser may not hand out an answer it has kept without these.
        if self.headers.get("Origin") == self.site:
            self.send_header("Access-Control-Allow-Origin", self.site)
            self.send_header("Vary", "Origin")
        super().end_headers()


class Site(SlowHandler):
    def __init__(self, *args, storage, options, **kwargs):
        self.storage = storage
        self.options = options
        self.line, self.delay, self.assets = options.line, options.delay / 1000, options.assets
        super().__init__(*args, **kwargs)

    def link(self, url):
        until = f"?until={time.time() + self.options.expire:.3f}" if self.options.expire else ""
        return f"{self.storage}/{url}{until}"

    def is_large(self, url):
        file = Path(self.translate_path("/" + url))
        return file.is_file() and file.stat().st_size >= self.options.min_size

    def move(self, manifest):
        for file in manifest["files"].values():
            if self.is_large(file["url"]):
                file["url"] = self.link(file["url"])
        music = {url: self.link(url) if self.is_large(url) else url
                 for tracks in (manifest.get("bgm", {}), manifest.get("silentBgm", {}))
                 for url in (*tracks.values(), *tracks) if url and url.startswith("bgm/")}
        manifest["bgm"] = {track: music.get(url, url) for track, url in manifest.get("bgm", {}).items()}
        manifest["silentBgm"] = {music.get(track, track): music.get(url, url) for track, url in manifest.get("silentBgm", {}).items()}

    def do_GET(self):
        name = urlsplit(self.path).path.lstrip("/")
        file = Path(self.translate_path(self.path))
        if self.options.redirect and name.startswith(("cas/", "bgm/")) and self.is_large(name):
            time.sleep(self.delay)
            self.send_response(302)
            self.send_header("Location", self.link(name))
            self.send_header("Content-Length", "0")
            self.end_headers()
        elif not self.options.redirect and name.startswith("manifests/") and file.is_file():
            manifest = json.loads(file.read_text(encoding="utf-8"))
            self.move(manifest)
            body = json.dumps(manifest, ensure_ascii=False).encode()
            time.sleep(self.delay)
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.copyfile(io.BytesIO(body), self.wfile)
        else:
            super().do_GET()


def main(argv=None):
    use_utf8_output()
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("port", nargs="?", type=int, default=18780)
    parser.add_argument("--min-size", type=float, default=65536, help="Files from this many bytes on are on the other origin.")
    parser.add_argument("--redirect", action="store_true", help="Send the browser on instead of changing the links.")
    parser.add_argument("--expire", type=float, default=0, help="How many seconds a link works.")
    parser.add_argument("--rate", type=float, default=0, help="Megabytes a second, 0 for no limit.")
    parser.add_argument("--delay", type=float, default=0, help="Milliseconds before each answer.")
    parser.add_argument("--storage-delay", type=float, help="The same for the other origin, if it is different.")
    parser.add_argument("--assets", type=Path, help="Where cas/, manifests/ and bgm/ are, if not in dist/.")
    options = parser.parse_args(argv)
    options.line = Line(options.rate) if options.rate else None
    if options.storage_delay is None:
        options.storage_delay = options.delay
    site = ThreadingHTTPServer(("127.0.0.1", options.port), http.server.BaseHTTPRequestHandler)
    storage = ThreadingHTTPServer(("127.0.0.1", options.port and options.port + 1), http.server.BaseHTTPRequestHandler)
    page, files = (f"http://127.0.0.1:{server.server_port}" for server in (site, storage))
    site.RequestHandlerClass = partial(Site, directory=str(DIST), storage=files, options=options)
    storage.RequestHandlerClass = partial(Storage, directory=str(DIST), site=page, options=options)
    with site, storage:
        threading.Thread(target=storage.serve_forever, daemon=True).start()
        print(f"Serving LF2 Web on {page}/ with large files from {files}/", flush=True)
        site.serve_forever()


if __name__ == "__main__":
    main()
