"""Serves dist/ with the large files on another origin, the way an object storage would have them.

    python tools/storage_server.py [port] [--min-size 65536] [--redirect] [--expire 60]

The page and the small files come from `port`, the others from the port after it. That one answers other origins only
with CORS headers, and with 403 for what it does not have. The manifests list complete links to it, or with --redirect
stay as they are, and the page's own server sends the browser on. With --expire, a link works for that many seconds.
"""
import argparse
from functools import partial
import http.server
import json
from pathlib import Path
import threading
import time
from urllib.parse import parse_qs, urlsplit

from console import use_utf8_output
from server import DIST, Handler, ThreadingHTTPServer


class Storage(Handler):
    def __init__(self, *args, site, **kwargs):
        self.site = site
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


class Site(Handler):
    def __init__(self, *args, storage, options, **kwargs):
        self.storage = storage
        self.options = options
        super().__init__(*args, **kwargs)

    def link(self, url):
        until = f"?until={time.time() + self.options.expire:.3f}" if self.options.expire else ""
        return f"{self.storage}/{url}{until}"

    def is_large(self, url):
        file = Path(self.directory, url)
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
            self.send_response(302)
            self.send_header("Location", self.link(name))
            self.send_header("Content-Length", "0")
            self.end_headers()
        elif not self.options.redirect and name.startswith("manifests/") and file.is_file():
            manifest = json.loads(file.read_text(encoding="utf-8"))
            self.move(manifest)
            body = json.dumps(manifest, ensure_ascii=False).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        else:
            super().do_GET()


def main(argv=None):
    use_utf8_output()
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("port", nargs="?", type=int, default=18780)
    parser.add_argument("--min-size", type=int, default=65536, help="Files from this many bytes on are on the other origin.")
    parser.add_argument("--redirect", action="store_true", help="Send the browser on instead of changing the links.")
    parser.add_argument("--expire", type=float, default=0, help="How many seconds a link works.")
    options = parser.parse_args(argv)
    site = ThreadingHTTPServer(("127.0.0.1", options.port), http.server.BaseHTTPRequestHandler)
    storage = ThreadingHTTPServer(("127.0.0.1", options.port and options.port + 1), http.server.BaseHTTPRequestHandler)
    page, files = (f"http://127.0.0.1:{server.server_port}" for server in (site, storage))
    site.RequestHandlerClass = partial(Site, directory=str(DIST), storage=files, options=options)
    storage.RequestHandlerClass = partial(Storage, directory=str(DIST), site=page)
    with site, storage:
        threading.Thread(target=storage.serve_forever, daemon=True).start()
        print(f"Serving LF2 Web on {page}/ with large files from {files}/", flush=True)
        site.serve_forever()


if __name__ == "__main__":
    main()
