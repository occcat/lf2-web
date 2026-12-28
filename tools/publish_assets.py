#!/usr/bin/env python3
"""Moves game files from dist/ to an S3-compatible object storage. See docs/resources.md.

    python tools/publish_assets.py publish --out DIR [--min-size 65536] [--dry-run]
    python tools/publish_assets.py check   --origin https://game.example.com
    python tools/publish_assets.py cors    --origin https://game.example.com
    python tools/publish_assets.py cleanup [--confirm BUCKET]

The files go first and the manifests last, so that no manifest ever names a file that is not there. dist/ stays as it
is: the manifests with links to the storage are written to DIR, and the website serves them in place of its own.
Credentials come from where boto3 looks for them, which is the environment or the configuration files of AWS.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timedelta, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import sys
from urllib.error import HTTPError, URLError
from urllib.parse import urlsplit
from urllib.request import Request, urlopen

from console import use_utf8_output
from server import DIST, Handler

FOREVER = "public, max-age=31536000, immutable"  # A file in cas/ is named after its content.
ASK_AGAIN = "no-cache"
ASSET = re.compile(r"(?:cas|bgm)/(?:[\w-][\w.-]*/)*[\w-][\w.-]*")
MANIFEST = re.compile(r"(?:.*/)?manifests/[^/]+\.json")
JOBS = 8


def content_type(name):
    types = {**Handler.extensions_map, ".txt": "text/plain"}
    return types.get(Path(name).suffix.lower(), "application/octet-stream")


def digest(data):
    return hashlib.sha256(data).hexdigest()


def summary(sizes):
    return f"{len(sizes)} 个文件，{sum(sizes) / 1e6:.2f} MB（{sum(sizes)} 字节）"


def asset_path(link):
    """Where in dist/ the file is that a manifest links to, whatever the storage adds before and after that."""
    found = re.fullmatch(r"(?:.*/)?((?:cas|bgm)/.+)", re.split("[?#]", link)[0])
    if not found:
        raise ValueError(link)
    return found[1]


def links_of(manifest):
    """Every link in a manifest. The silent tracks are keys, with what is played instead."""
    silent = manifest.get("silentBgm") or {}
    links = [file["url"] for file in manifest["files"].values()]
    return [link for link in (*links, *(manifest.get("bgm") or {}).values(), *silent, *silent.values()) if link]


def relink(manifest, link):
    """The manifest with every link replaced by `link(link)`."""
    def new(url):
        return url and link(url)

    silent = manifest.get("silentBgm") or {}
    return {
        **manifest,
        "files": {path: {**file, "url": new(file["url"])} for path, file in manifest["files"].items()},
        "bgm": {track: new(url) for track, url in (manifest.get("bgm") or {}).items()},
        "silentBgm": {new(track): new(url) for track, url in silent.items()},
    }


class Storage:
    """The part of a bucket below a prefix."""

    def __init__(self, client, bucket, prefix=""):
        self.client = client
        self.bucket = bucket
        self.prefix = f"{prefix.strip('/')}/" if prefix.strip("/") else ""

    def everything(self, start=""):
        """All objects of the bucket whose keys begin with `start`. This does not add the prefix."""
        more = {}
        while True:
            page = self.client.list_objects_v2(Bucket=self.bucket, Prefix=start, **more)
            yield from page.get("Contents", ())
            if not page.get("IsTruncated"):
                return
            more = {"ContinuationToken": page["NextContinuationToken"]}

    def sizes(self, folder):
        found = self.everything(self.prefix + folder)
        return {entry["Key"].removeprefix(self.prefix): entry["Size"] for entry in found}

    def has_content(self, name, sha256):
        """Whether an object is what `put` stored with this digest. Other tools leave none, and so count as different."""
        head = self.client.head_object(Bucket=self.bucket, Key=self.prefix + name)
        return head.get("Metadata", {}).get("sha256") == sha256

    def put(self, name, data):
        self.client.put_object(
            Bucket=self.bucket, Key=self.prefix + name, Body=data, ContentType=content_type(name),
            CacheControl=FOREVER if name.startswith("cas/") else ASK_AGAIN, Metadata={"sha256": digest(data)},
        )


def connect(options):
    if not options.bucket:
        sys.exit("没有给出存储桶，用 --bucket 或环境变量 LF2_S3_BUCKET 指定。")
    for name, link in (("--endpoint", options.endpoint), ("--base-url", getattr(options, "base_url", None))):
        if link and (urlsplit(link).scheme not in ("http", "https") or "@" in urlsplit(link).netloc):
            sys.exit(f"{name} 应是不含账号密码的 http 或 https 地址。")
    try:
        import boto3
        from botocore.config import Config
    except ImportError:
        sys.exit("访问对象存储需要 Python 包 boto3，请运行 python -m pip install -r requirements-publish.txt。")
    client = boto3.client("s3", endpoint_url=options.endpoint or None, region_name=options.region or None, config=Config(
        # Many compatible services reject the checksums that newer versions of boto3 add to every request.
        request_checksum_calculation="when_required", response_checksum_validation="when_required",
        retries={"mode": "standard", "max_attempts": 5}, max_pool_connections=JOBS,
        s3={"addressing_style": options.addressing},
    ))
    return Storage(client, options.bucket, options.prefix)


def read_manifests(dist):
    manifests = {path.name: json.loads(path.read_text(encoding="utf-8")) for path in sorted(dist.glob("manifests/*.json"))}
    if not manifests:
        sys.exit(f"{dist} 里没有清单，先运行 python tools/build_assets.py。")
    return manifests


def read_assets(dist, manifests):
    """The size and digest of every file the manifests name. Exits if one is missing, damaged or not from dist/."""
    expected = {}
    for manifest in manifests.values():
        expected.update((file["url"], file.get("sha256")) for file in manifest["files"].values())
    assets, wrong = {}, []
    for link in sorted({link for manifest in manifests.values() for link in links_of(manifest)}):
        file = dist / link
        if not ASSET.fullmatch(link) or not file.is_file():
            wrong.append(link)
            continue
        data = file.read_bytes()
        sha256 = digest(data)
        # Manifests from before there was compression have no digest, but the name begins with it.
        want = expected.get(link) or (file.name.split(".")[0] if link.startswith("cas/") else "")
        if sha256.startswith(want):
            assets[link] = (len(data), sha256)
        else:
            wrong.append(link)
    if wrong:
        sys.exit(f"有 {len(wrong)} 个文件缺失、损坏或不是 dist/ 里的相对地址，什么都没有上传：\n  " + "\n  ".join(wrong[:10]))
    return assets


def upload(storage, dist, assets):
    """Uploads what is not there yet. Returns the names of what was."""
    there = {**storage.sizes("cas/"), **storage.sizes("bgm/")}

    def send(name):
        size, sha256 = assets[name]
        # A name in cas/ stands for the content. A track keeps its name when the music changes.
        if there.get(name) == size and (name.startswith("cas/") or storage.has_content(name, sha256)):
            return None
        data = (dist / name).read_bytes()
        if digest(data) != sha256:
            raise RuntimeError(f"{name} 在发布期间被改动")
        storage.put(name, data)
        return name

    with ThreadPoolExecutor(JOBS) as pool:
        return [name for name in pool.map(send, assets) if name]  # The first failure cancels the rest.


def publish(dist, out, storage, base_url="", min_size=0):
    """Uploads the files from `min_size` bytes on, then the manifests. `storage` is None to leave everything here.

    With a `base_url` the manifests link to it. Without one they stay as they are, and the website redirects.
    """
    manifests = read_manifests(dist)
    assets = read_assets(dist, manifests)
    moved = {name: asset for name, asset in assets.items() if storage and asset[0] >= min_size}
    if base_url:
        base = base_url.rstrip("/")
        manifests = {name: relink(manifest, lambda url: f"{base}/{url}" if url in moved else url)
                     for name, manifest in manifests.items()}
    texts = {name: json.dumps(manifest, ensure_ascii=False).encode() for name, manifest in manifests.items()}
    if storage:
        sent = upload(storage, dist, moved)
        print(f"已上传 {summary([moved[name][0] for name in sent])}，其余 {len(moved) - len(sent)} 个已经在桶里。")
        for name, text in texts.items():
            storage.put(f"manifests/{name}", text)
    out.mkdir(parents=True, exist_ok=True)
    for name, text in texts.items():
        part = out / f"{name}.part"
        part.write_bytes(text)
        part.replace(out / name)
    print(f"{len(texts)} 份清单已写到 {out}，用它们代替网站上的 manifests/。")


def unused(storage, min_age, now):
    """The objects in cas/ and bgm/ below the prefix that no manifest anywhere in the bucket names, with their sizes.

    Leaves out those from the last `min_age`, which a publication in progress may be about to name.
    """
    ours, used = {}, set()
    found = False
    for entry in storage.everything():
        key = entry["Key"]
        if key.startswith((f"{storage.prefix}cas/", f"{storage.prefix}bgm/")):
            ours[key] = entry
        elif MANIFEST.fullmatch(key):
            text = storage.client.get_object(Bucket=storage.bucket, Key=key)["Body"].read()
            try:
                manifest = json.loads(text)
                if not isinstance(manifest, dict) or "files" not in manifest:
                    continue  # It belongs to something else.
                used.update(map(asset_path, links_of(manifest)))
            except (ValueError, TypeError, KeyError, AttributeError):
                sys.exit(f"读不懂清单 {key}，不能确定哪些文件还在用，没有删除任何东西。")
            found = found or key.startswith(f"{storage.prefix}manifests/")
    if not found:
        sys.exit(f"桶里没有 {storage.prefix}manifests/ 的清单，不能确定哪些文件还在用，没有删除任何东西。")
    return {key: entry["Size"] for key, entry in ours.items()
            if key.removeprefix(storage.prefix) not in used and now - entry["LastModified"] >= min_age}


def cleanup(storage, confirm, min_age=timedelta(days=1), now=None):
    keys = unused(storage, min_age, now or datetime.now(timezone.utc))
    print(f"没有清单引用：{summary(keys.values())}")
    for key in list(keys)[:20]:
        print(f"  {key}")
    if len(keys) > 20:
        print(f"  ……还有 {len(keys) - 20} 个")
    if not keys:
        return
    if confirm is None:
        print(f"这是试运行，没有删除。确认要永久删除时，加上 --confirm {storage.bucket}。")
        return
    if confirm != storage.bucket:
        sys.exit(f"--confirm 与桶名 {storage.bucket} 不同，没有删除。")
    with ThreadPoolExecutor(JOBS) as pool:
        list(pool.map(lambda key: storage.client.delete_object(Bucket=storage.bucket, Key=key), keys))
    print("已删除。")


def allow_origins(storage, origins):
    """Lets pages from `origins` read the bucket, and leaves the other rules alone."""
    try:
        rules = storage.client.get_bucket_cors(Bucket=storage.bucket)["CORSRules"]
    except Exception as error:
        if getattr(error, "response", {}).get("Error", {}).get("Code") != "NoSuchCORSConfiguration":
            raise
        rules = []
    allowed = {origin for rule in rules if "GET" in rule["AllowedMethods"] for origin in rule["AllowedOrigins"]}
    missing = [origin for origin in origins if not allowed & {origin, "*"}]
    if not missing:
        print("桶的跨源规则已经允许这些来源，没有改动。")
        return
    rule = {"AllowedMethods": ["GET", "HEAD"], "AllowedOrigins": missing, "MaxAgeSeconds": 86400}
    storage.client.put_bucket_cors(Bucket=storage.bucket, CORSConfiguration={"CORSRules": [*rules, rule]})
    print(f"已允许 {'、'.join(missing)} 读取，原有的 {len(rules)} 条规则没有改动。")


def problems_of(link, data, origin):
    """What keeps a page at `origin` from using the file at `link`, which should contain `data`."""
    request = Request(link, headers={"Origin": origin, "User-Agent": "lf2-web-publish"})
    try:
        with urlopen(request, timeout=30) as response:
            body, headers = response.read(), response.headers
    except HTTPError as error:
        with error:
            return [f"服务器返回 {error.code}" + ("，桶没有允许公开读取" if error.code in (401, 403) else "")]
    except (URLError, TimeoutError) as error:
        return [f"连接不上：{error}"]
    problems = []
    if headers.get("Access-Control-Allow-Origin") not in (origin, "*"):
        problems.append(f"没有允许 {origin} 跨源读取")
    if headers.get("Content-Encoding"):
        problems.append(f"多了 Content-Encoding: {headers['Content-Encoding']}，浏览器会先解压一遍")
    elif body != data:
        problems.append("内容与 dist/ 里的不同")
    if "immutable" not in headers.get("Cache-Control", ""):
        problems.append("没有长期缓存的 Cache-Control")
    return problems


def check(dist, base_url, origins, min_size=0):
    """Reads the smallest published file the way a page does. Returns whether everything is right."""
    sizes = {name: size for name, (size, _) in read_assets(dist, read_manifests(dist)).items()
             if name.startswith("cas/") and size >= min_size}
    if not sizes:
        sys.exit("没有文件达到 --min-size，不需要对象存储。")
    # A compressed file also shows whether the storage unpacks it on the way.
    name = min(sizes, key=lambda name: (not name.endswith(".zst"), sizes[name], name))
    link = f"{base_url.rstrip('/')}/{name}"
    print(f"读取 {link}")
    fine = True
    for origin in origins:
        problems = problems_of(link, (dist / name).read_bytes(), origin)
        fine = fine and not problems
        print(f"  {origin}：{'；'.join(problems) or '正常'}")
    return fine


def main(argv=None):
    use_utf8_output()
    env = os.environ.get
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    bucket = argparse.ArgumentParser(add_help=False)
    bucket.add_argument("--bucket", default=env("LF2_S3_BUCKET"), help="存储桶，或 LF2_S3_BUCKET")
    bucket.add_argument("--prefix", default=env("LF2_S3_PREFIX", ""), help="桶里的目录，或 LF2_S3_PREFIX，默认放在最上层")
    bucket.add_argument("--endpoint", default=env("LF2_S3_ENDPOINT"), help="服务地址，或 LF2_S3_ENDPOINT，默认 AWS")
    bucket.add_argument("--region", default=env("LF2_S3_REGION"), help="区域，或 LF2_S3_REGION，默认用 AWS 的配置")
    bucket.add_argument("--addressing", choices=("auto", "path", "virtual"), default=env("LF2_S3_ADDRESSING", "auto"),
                        help="桶名写在路径里还是域名里，或 LF2_S3_ADDRESSING")
    files = argparse.ArgumentParser(add_help=False)
    files.add_argument("--dist", type=Path, default=DIST, help="打包好的目录")
    files.add_argument("--min-size", type=int, default=env("LF2_ASSET_MIN_SIZE", "0"),
                       help="从多少字节起放到对象存储，或 LF2_ASSET_MIN_SIZE，默认 0，即全部")
    files.add_argument("--base-url", default=env("LF2_ASSET_BASE_URL"),
                       help="浏览器读取时的地址，对应桶里的 --prefix，或 LF2_ASSET_BASE_URL")
    origins = argparse.ArgumentParser(add_help=False)
    origins.add_argument("--origin", action="append", required=True, help="网站的来源，例如 https://game.example.com，可以写多次")

    command = commands.add_parser("publish", parents=[bucket, files], help="上传文件，再发布清单")
    command.add_argument("--out", type=Path, help="改写后的清单写到这个目录，不能在 dist/ 里")
    command.add_argument("--redirect", action="store_true", help="清单保持相对地址，由网站返回 302")
    command.add_argument("--dry-run", action="store_true", help="只列出哪些会上传，不连接对象存储")
    commands.add_parser("check", parents=[files, origins], help="像浏览器那样读取一个文件，检查跨源、编码和缓存")
    commands.add_parser("cors", parents=[bucket, origins], help="允许网站跨源读取这个桶")
    command = commands.add_parser("cleanup", parents=[bucket], help="列出没有清单引用的文件，确认后删除")
    command.add_argument("--confirm", metavar="BUCKET", help="重复一遍桶名，真的删除")
    command.add_argument("--min-age-days", type=float, default=1, help="留下最近几天上传的文件，默认 1")
    options = parser.parse_args(argv)

    if options.command == "check":
        if not options.base_url:
            sys.exit("没有给出 --base-url。")
        sys.exit(0 if check(options.dist, options.base_url, options.origin, options.min_size) else 1)
    try:
        if options.command == "publish":
            run_publish(options)
        elif options.command == "cors":
            allow_origins(connect(options), options.origin)
        else:
            cleanup(connect(options), options.confirm, timedelta(days=options.min_age_days))
    except Exception as error:
        # Messages of boto3 name the operation and the reason, never the keys.
        if not type(error).__module__.startswith(("boto3", "botocore")):
            raise
        sys.exit(f"对象存储出错：{error}")


def run_publish(options):
    if not options.bucket and (options.base_url or options.redirect):
        sys.exit("给了 --base-url 或 --redirect，却没有给出存储桶。")
    if options.bucket and bool(options.base_url) == options.redirect:
        sys.exit("用 --base-url 给出浏览器读取的地址，或用 --redirect 表示由网站转到对象存储，二者选一。")
    if options.dry_run:
        assets = read_assets(options.dist, read_manifests(options.dist)).items()
        for label, there in (("上传", True), ("留在服务端", False)):
            for folder in ("cas", "bgm"):
                print(f"{label} {folder}/：" + summary([size for name, (size, _) in assets if name.startswith(folder)
                                                      and bool(options.bucket and size >= options.min_size) == there]))
        return
    if not options.out:
        sys.exit("用 --out 指定改写后的清单放在哪里。")
    if options.out.resolve().is_relative_to(options.dist.resolve()):
        sys.exit("--out 不能在 dist/ 里，那里的清单始终使用相对地址。")
    storage = connect(options) if options.bucket else None
    publish(options.dist, options.out, storage, "" if options.redirect else options.base_url, options.min_size)


if __name__ == "__main__":
    main()
