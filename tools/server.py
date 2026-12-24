from functools import partial
import http.server
from pathlib import Path
import socketserver
import sys

from console import use_utf8_output

DIST = Path(__file__).resolve().parents[1] / "dist"


class Handler(http.server.SimpleHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    extensions_map = {
        **http.server.SimpleHTTPRequestHandler.extensions_map,
        ".wasm": "application/wasm",
        ".js": "application/javascript",
        ".json": "application/json",
        ".mp3": "audio/mpeg",
        ".bmp": "image/bmp",
        ".wav": "audio/wav",
        ".png": "image/png",
        ".zst": "application/zstd",
    }
    def log_message(self, format, *args):
        pass
    def end_headers(self):
        if self.path.startswith("/cas/"):
            self.send_header("Cache-Control", "public, max-age=31536000, immutable")
        else:
            self.send_header("Cache-Control", "no-store, must-revalidate")
        super().end_headers()


class ThreadingHTTPServer(http.server.ThreadingHTTPServer):
    request_queue_size = 256

    def server_bind(self):
        # HTTPServer also resolves the bound address back to a host name, which can block for
        # tens of seconds without a reverse DNS entry. Only CGI needs that name.
        socketserver.TCPServer.server_bind(self)
        self.server_name, self.server_port = self.server_address[:2]


if __name__ == "__main__":
    use_utf8_output()
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 18765
    if not (DIST / "index.html").is_file():
        sys.exit("缺少 dist/index.html，请先运行 python tools/build_engine.py。")
    handler = partial(Handler, directory=str(DIST))
    with ThreadingHTTPServer(("127.0.0.1", port), handler) as httpd:
        print(f"Serving LF2 Web on http://127.0.0.1:{httpd.server_port}/", flush=True)
        httpd.serve_forever()
