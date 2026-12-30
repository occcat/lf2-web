#!/usr/bin/env python3
"""Install the desktop client and the game files of some editions as one macOS app.

The app holds its own copy of the client and of the files those editions need, so it keeps working
when `dist/` or `target/` change. It asks which edition to play when it holds more than one, because
the desktop client loads one edition per run.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import plistlib
import re
import shlex
import shutil
import subprocess
import sys
from pathlib import Path

from console import use_utf8_output

ROOT = Path(__file__).resolve().parent.parent
BINARY_NAME = "lf2-desktop"
LAUNCHER_NAME = "lf2-launcher"
BUNDLE_ID_PREFIX = "com.github.occcat.lf2-web."
# In the order of the dialog. The names are those of the web page.
EDITION_LABELS = {
    "vanilla": "官方原版",
    "ver1": "凯特原版模式",
    "ver2": "凯特隐藏模式 I",
    "ver3": "凯特隐藏模式 II",
    "ntsd": "NTSD 2.4",
}
KATE_EDITIONS = ("ver1", "ver2", "ver3")
BUILD_HINT = "python tools/build_engine.py --release --no-web --desktop"
ASSETS_HINT = "python tools/build_assets.py"


class InstallError(Exception):
    """Something the user has to put right before the app can be installed."""


def bundle_id(name: str) -> str:
    """An identifier that differs between apps of different names, also for names without ASCII."""
    slug = re.sub(r"[^A-Za-z0-9]+", "-", name).strip("-").lower()
    return BUNDLE_ID_PREFIX + (slug or hashlib.sha256(name.encode("utf-8")).hexdigest()[:12])


def check_name(name: str) -> None:
    """The name goes into a path, a shell script and an AppleScript string."""
    if not name.strip() or name != name.strip() or name.startswith("."):
        raise InstallError(f"应用名不能为空、以点开头或带首尾空格：{name!r}")
    if any(ch in "/\\\"'" or ord(ch) < 0x20 for ch in name):
        raise InstallError(f"应用名不能含斜杠、引号或控制字符：{name!r}")


def read_manifest(dist: Path, edition: str) -> dict:
    path = dist / "manifests" / f"{edition}.json"
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except OSError as err:
        raise InstallError(f"找不到 {edition} 的清单 {path}，先运行 {ASSETS_HINT}") from err
    except ValueError as err:
        raise InstallError(f"{path} 不是有效的清单：{err}") from err


def manifest_needs(manifest: dict) -> tuple[set[str], set[str]]:
    """The files in `cas/` and the folders in `bgm/` that an edition reads."""
    cas = set()
    for logical, entry in manifest.get("files", {}).items():
        folder, _, name = str(entry.get("url", "")).partition("/")
        if folder != "cas" or not name or "/" in name or name in (".", ".."):
            raise InstallError(f"清单里 {logical} 的地址不在 cas/ 下：{entry.get('url')!r}")
        cas.add(name)
    # Silent tracks are replaced by those of another family, so that family is needed as well.
    silent = manifest.get("silentBgm", {})
    tracks = [*manifest.get("bgm", {}).values(), *silent.keys(), *silent.values()]
    families = set()
    for track in tracks:
        parts = str(track).split("/")
        if len(parts) == 3 and parts[0] == "bgm" and parts[1] not in ("", ".", ".."):
            families.add(parts[1])
    return cas, families


def launcher_script(name: str, editions: list[str], game_args: list[str]) -> str:
    """The shell script that macOS starts. `LF2_EDITION` skips the dialog."""
    lines = [
        "#!/bin/sh",
        "# Written by tools/install_mac_app.py. Starts the game with the files inside this app.",
        'here="$(cd "$(dirname "$0")/.." && pwd)"',
    ]
    if len(editions) == 1:
        lines.append(f'ed="${{LF2_EDITION:-{editions[0]}}}"')
    else:
        labels = [EDITION_LABELS[ed] for ed in editions]
        listed = ", ".join(f'"{label}"' for label in labels)
        lines += [
            'ed="${LF2_EDITION:-}"',
            'if [ -z "$ed" ]; then',
            "  choice=$(/usr/bin/osascript \\",
            f"    -e 'set modes to {{{listed}}}' \\",
            f"    -e 'set picked to choose from list modes with title \"{name}\" with prompt \"选择要玩的版本\""
            f' default items {{"{labels[0]}"}} OK button name "开始" cancel button name "取消"\' \\',
            "    -e 'if picked is false then return \"\"' \\",
            "    -e 'return item 1 of picked')",
            '  case "$choice" in',
            *(f'    "{label}") ed={ed} ;;' for ed, label in zip(editions, labels)),
            "    *) exit 0 ;;",
            "  esac",
            "fi",
        ]
    extra = "".join(f" {shlex.quote(arg)}" for arg in game_args)
    lines.append(f'exec "$here/MacOS/{BINARY_NAME}" --assets "$here/Resources/dist" --edition "$ed"{extra} "$@"')
    return "\n".join(lines) + "\n"


def is_ours(app: Path) -> bool:
    """Whether an earlier run of this script made the app, so that it may be replaced."""
    try:
        with open(app / "Contents" / "Info.plist", "rb") as src:
            return str(plistlib.load(src).get("CFBundleIdentifier", "")).startswith(BUNDLE_ID_PREFIX)
    except (OSError, ValueError):
        return False


def install_app(
    *,
    dist: Path,
    binary: Path,
    dest: Path,
    name: str,
    editions: list[str],
    game_args: list[str] | None = None,
    version: str = "0",
) -> dict:
    """Builds `<dest>/<name>.app` and returns what went into it. An app that this script made
    earlier is replaced, anything else under that name is left alone."""
    check_name(name)
    editions = [ed for ed in EDITION_LABELS if ed in editions]
    if not editions:
        raise InstallError(f"至少选一个版本：{' '.join(EDITION_LABELS)}")
    if not binary.is_file():
        raise InstallError(f"找不到桌面端 {binary}，先运行 {BUILD_HINT}")

    cas: set[str] = set()
    families: set[str] = set()
    for edition in editions:
        needed_cas, needed_families = manifest_needs(read_manifest(dist, edition))
        cas |= needed_cas
        families |= needed_families
    missing = sorted(file for file in cas if not (dist / "cas" / file).is_file())
    if missing:
        raise InstallError(
            f"清单列出的 {len(missing)} 个文件不在 {dist / 'cas'}，例如 {missing[0]}，先运行 {ASSETS_HINT}"
        )

    app = dest / f"{name}.app"
    if app.exists() and not is_ours(app):
        raise InstallError(f"{app} 已经存在，而且不是这个脚本装的。换一个应用名，或先自行移走它")

    dest.mkdir(parents=True, exist_ok=True)
    partial = dest / f".{name}.app.partial"
    if partial.exists():
        shutil.rmtree(partial)
    try:
        macos = partial / "Contents" / "MacOS"
        assets = partial / "Contents" / "Resources" / "dist"
        macos.mkdir(parents=True)
        (assets / "manifests").mkdir(parents=True)
        (assets / "cas").mkdir()

        shutil.copy2(binary, macos / BINARY_NAME)
        (macos / BINARY_NAME).chmod(0o755)
        launcher = macos / LAUNCHER_NAME
        launcher.write_text(launcher_script(name, editions, game_args or []), encoding="utf-8", newline="\n")
        launcher.chmod(0o755)

        for edition in editions:
            shutil.copy2(dist / "manifests" / f"{edition}.json", assets / "manifests" / f"{edition}.json")
        for file in cas:
            shutil.copy2(dist / "cas" / file, assets / "cas" / file)
        # A missing folder only costs the music, as it does when playing from dist/.
        copied_families = sorted(family for family in families if (dist / "bgm" / family).is_dir())
        for family in copied_families:
            shutil.copytree(dist / "bgm" / family, assets / "bgm" / family)

        info = {
            "CFBundleName": name,
            "CFBundleDisplayName": name,
            "CFBundleIdentifier": bundle_id(name),
            "CFBundleExecutable": LAUNCHER_NAME,
            "CFBundlePackageType": "APPL",
            "CFBundleShortVersionString": version,
            "CFBundleVersion": version,
            "LSApplicationCategoryType": "public.app-category.action-games",
            "LSMinimumSystemVersion": "11.0",
            "NSHighResolutionCapable": True,
        }
        with open(partial / "Contents" / "Info.plist", "wb") as out:
            plistlib.dump(info, out)

        size = sum(path.stat().st_size for path in partial.rglob("*") if path.is_file())
        if app.exists():
            shutil.rmtree(app)
        partial.rename(app)
    finally:
        if partial.exists():
            shutil.rmtree(partial)

    return {
        "app": app,
        "editions": editions,
        "casFiles": len(cas),
        "bgmFamilies": copied_families,
        "missingBgmFamilies": sorted(families - set(copied_families)),
        "bytes": size,
    }


def source_version() -> str:
    """The commit of this checkout, to tell later which build an app holds."""
    try:
        done = subprocess.run(
            ["git", "-C", str(ROOT), "rev-parse", "--short", "HEAD"],
            capture_output=True, text=True, encoding="utf-8", check=False,
        )
    except OSError:
        return "0"
    return done.stdout.strip() if done.returncode == 0 and done.stdout.strip() else "0"


def main(argv=None) -> int:
    use_utf8_output()
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--editions", nargs="+", choices=list(EDITION_LABELS), default=list(KATE_EDITIONS),
                        metavar="ED", help="Editions to put into the app (default: ver1 ver2 ver3).")
    parser.add_argument("--name", default="LF2 Kate", help="Name of the app (default: LF2 Kate).")
    parser.add_argument("--dest", type=Path, default=Path.home() / "Applications",
                        help="Folder to install into (default: ~/Applications).")
    parser.add_argument("--dist", type=Path, default=ROOT / "dist",
                        help="Folder with manifests/, cas/ and bgm/ (default: dist/ of this checkout).")
    parser.add_argument("--binary", type=Path, default=ROOT / "target" / "desktop" / BINARY_NAME,
                        help="The desktop client to install (default: target/desktop/lf2-desktop).")
    parser.add_argument("--game-args", default="", metavar="ARGS",
                        help='Options the app passes to the client at every start, e.g. "--scale 2 --interpolate".')
    args = parser.parse_args(argv)

    if sys.platform != "darwin":
        print("这个脚本只在 macOS 上安装应用。其他系统直接运行 target/desktop/ 里的桌面端。", file=sys.stderr)
        return 1
    try:
        report = install_app(
            dist=args.dist, binary=args.binary, dest=args.dest.expanduser(), name=args.name,
            editions=args.editions, game_args=shlex.split(args.game_args), version=source_version(),
        )
    except InstallError as err:
        print(f"[MAC-APP] {err}", file=sys.stderr)
        return 1

    labels = "、".join(EDITION_LABELS[ed] for ed in report["editions"])
    print(f"[MAC-APP] 已安装 {report['app']}", flush=True)
    print(f"[MAC-APP] 版本：{labels}；{report['casFiles']} 个资源文件，共 {report['bytes'] / 1e6:.1f} MB", flush=True)
    if report["missingBgmFamilies"]:
        print(f"[MAC-APP] 没有找到这些配乐目录，对应的音乐不会播放：{' '.join(report['missingBgmFamilies'])}", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
