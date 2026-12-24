#!/usr/bin/env python3
"""在自己的两台机器之间传送压测资源：一端打包并临时提供下载，另一端拉取、校验并解包。"""
import argparse
import hashlib
import http.client
import http.server
import json
from pathlib import Path, PurePosixPath
import re
import secrets
import signal
import sys
import tarfile
import tempfile
import threading
import time
from urllib.parse import urlsplit

from console import use_utf8_output

ROOT = Path(__file__).resolve().parents[1]
EDITIONS = ("vanilla", "ver1", "ver2", "ver3", "ntsd")
CAS_URL = re.compile(r"cas/[A-Za-z0-9._-]+")


def manifest_members(dist: Path) -> list[str]:
    """清单本身加上它们引用的全部资源，按路径排序去重。背景音乐不在其中。"""
    members = set()
    for edition in EDITIONS:
        name = f"manifests/{edition}.json"
        manifest = json.loads((dist / name).read_text(encoding="utf-8"))
        members.add(name)
        for entry in manifest["files"].values():
            if not CAS_URL.fullmatch(entry["url"]):
                raise ValueError(f"{name} 含有意外的资源地址：{entry['url']}")
            members.add(entry["url"])
    return sorted(members)


def sha256_of(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        while chunk := stream.read(1 << 20):
            digest.update(chunk)
    return digest.hexdigest()


def pack(dist: Path, archive: Path) -> int:
    members = manifest_members(dist)
    with tarfile.open(archive, "w:gz", compresslevel=1) as tar:
        for name in members:
            tar.add(dist / name, arcname=name, recursive=False)
    return len(members)


def unpack(archive: Path, dist: Path) -> int:
    """只接受清单与 cas 目录下的普通文件，随后核对五份清单引用的文件都已就位。"""
    dist.mkdir(parents=True, exist_ok=True)
    with tarfile.open(archive, "r:gz") as tar:
        for member in tar:
            parts = PurePosixPath(member.name).parts
            if not member.isfile() or len(parts) != 2 or parts[0] not in ("cas", "manifests") or ".." in parts:
                raise ValueError(f"压缩包含有意外的条目：{member.name}")
            tar.extract(member, dist, filter="data")
    members = manifest_members(dist)
    missing = [name for name in members if not (dist / name).is_file()]
    if missing:
        raise ValueError(f"缺少 {len(missing)} 个文件，例如 {missing[0]}")
    return len(members)


class OneFileServer(http.server.ThreadingHTTPServer):
    """只在带随机口令的路径上提供一个文件，对方完整取走一次后自行停止。"""

    daemon_threads = True

    def __init__(self, bind: str, archive: Path, client: str | None):
        self.archive = archive
        self.client = client
        self.token = secrets.token_urlsafe(24)
        self.delivered = threading.Event()
        super().__init__((bind, 0), OneFileHandler)

    @property
    def url(self) -> str:
        return f"http://{self.server_address[0]}:{self.server_port}/{self.token}"


class OneFileHandler(http.server.BaseHTTPRequestHandler):
    server: OneFileServer

    def log_message(self, format, *args):
        pass

    def do_GET(self):
        allowed = self.server.client in (None, self.client_address[0])
        if not allowed or not secrets.compare_digest(
                self.path.encode(), f"/{self.server.token}".encode()):
            print(f"拒绝了来自 {self.client_address[0]} 的请求", file=sys.stderr, flush=True)
            self.send_error(404)
            return
        size = self.server.archive.stat().st_size
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Length", str(size))
        self.end_headers()
        with self.server.archive.open("rb") as stream:
            while chunk := stream.read(1 << 20):
                self.wfile.write(chunk)
        self.server.delivered.set()


def serve(dist: Path, bind: str, client: str | None, timeout: float) -> bool:
    with tempfile.TemporaryDirectory(prefix="lf2-stress-") as scratch:
        archive = Path(scratch) / "assets.tar.gz"
        count = pack(dist, archive)
        with OneFileServer(bind, archive, client) as server:
            threading.Thread(target=server.serve_forever, daemon=True).start()
            print(json.dumps({"url": server.url, "sha256": sha256_of(archive), "files": count,
                              "bytes": archive.stat().st_size}), flush=True)
            delivered = server.delivered.wait(timeout)
            server.shutdown()
    print("已送达，服务与临时压缩包都已清除" if delivered else "超时未送达，服务与临时压缩包都已清除", flush=True)
    return delivered


def fetch(url: str, digest: str, dist: Path, source: str | None = None) -> int:
    """`source` 指定从本机哪个地址发出，用来绕开把局域网流量也接管的虚拟网卡。不经过系统代理。"""
    target = urlsplit(url)
    if target.scheme != "http" or not target.hostname:
        raise ValueError(f"不是 serve 给出的地址：{url}")
    with tempfile.TemporaryDirectory(prefix="lf2-stress-") as scratch:
        archive = Path(scratch) / "assets.tar.gz"
        start = time.monotonic()
        connection = http.client.HTTPConnection(
            target.hostname, target.port, timeout=60, source_address=(source, 0) if source else None)
        try:
            connection.request("GET", target.path)
            response = connection.getresponse()
            if response.status != 200:
                raise ValueError(f"对方返回 {response.status}，请核对地址，以及 serve 端打印的来源地址")
            with archive.open("wb") as out:
                while chunk := response.read(1 << 20):
                    out.write(chunk)
        finally:
            connection.close()
        actual = sha256_of(archive)
        if actual != digest:
            raise ValueError(f"SHA-256 不符：期望 {digest}，实际 {actual}")
        count = unpack(archive, dist)
        print(json.dumps({"files": count, "bytes": archive.stat().st_size,
                          "seconds": round(time.monotonic() - start, 1), "dist": str(dist)}), flush=True)
    return count


def main(argv=None) -> int:
    use_utf8_output()
    # 被终止时也要走到清理临时包的那一步。
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dist", type=Path, default=ROOT / "dist")
    commands = parser.add_subparsers(dest="command", required=True)
    server = commands.add_parser("serve", help="在有资源的机器上打包并临时提供下载")
    server.add_argument("--bind", required=True, help="本机的局域网地址，不接受通配地址")
    server.add_argument("--client", help="只允许这个地址下载")
    server.add_argument("--timeout", type=float, default=900)
    client = commands.add_parser("fetch", help="在压测机上拉取、校验并解包")
    client.add_argument("url")
    client.add_argument("sha256")
    client.add_argument("--source", help="从本机的这个地址发出请求")
    args = parser.parse_args(argv)
    if args.command == "serve":
        if args.bind in ("", "0.0.0.0", "::"):
            parser.error("--bind 需要具体的局域网地址")
        return 0 if serve(args.dist.resolve(), args.bind, args.client, args.timeout) else 1
    fetch(args.url, args.sha256, args.dist.resolve(), args.source)
    return 0


if __name__ == "__main__":
    sys.exit(main())
