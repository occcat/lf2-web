#!/usr/bin/env python3
"""Build the game as Android apps, one for the Kate editions and one for NTSD.

Each of them holds its own game files and needs nothing else on the phone. Two apps can be installed next
to each other. They are signed with the debug key of this computer, so an app that was built on another
one has to be removed before this one can take its place.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import shutil
import subprocess
import sys
import zipfile
from dataclasses import dataclass
from pathlib import Path

from build_icons import IconError, load, write_android
from console import use_utf8_output
from game_files import EDITION_LABELS, KATE_EDITIONS, GameFilesError, collect, print_gaps

ROOT = Path(__file__).resolve().parents[1]
ANDROID = ROOT / "android"
MIN_SDK = 26
# What phones have, and what the emulator on a PC has.
ABIS = ("arm64-v8a", "x86_64")
GUIDE = "docs/android.md"


@dataclass(frozen=True)
class App:
    name: str
    editions: tuple[str, ...]


# By the names of the flavors in android/app/build.gradle.kts, which are also those of the icons.
APPS = {"lf2": App("LF2 Kate", KATE_EDITIONS), "ntsd": App("LF2 NTSD", ("ntsd",))}


class BuildError(Exception):
    """Something the user has to put right before the apps can be built."""


def pack(files: dict[str, Path], folder: Path) -> Path:
    """Puts files into the only archive of `folder`. Its name tells what is in it."""
    digest = hashlib.sha256()
    for name, source in sorted(files.items()):
        digest.update(f"{name}\0{source.stat().st_size}\0".encode())
        digest.update(source.read_bytes())
    path = folder / f"{digest.hexdigest()[:16]}.zip"
    if path.is_file():
        return path
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    partial = path.with_suffix(".partial")
    with zipfile.ZipFile(partial, "w") as out:
        for name, source in sorted(files.items()):
            # Always the same time, so that the archive is always the same.
            out.writestr(zipfile.ZipInfo(name), source.read_bytes(), zipfile.ZIP_DEFLATED, 9)
    partial.replace(path)
    return path


def make_icon(name: str, res: Path, icons: Path | None) -> str:
    """Returns why there is none, if so. The app has an icon of the system then."""
    shutil.rmtree(res, ignore_errors=True)
    try:
        if icons:
            shutil.copytree(icons / "android" / name / "res", res)
        else:
            write_android(load(name), res)
    except FileNotFoundError as err:
        return f"找不到 {err.filename}"
    except IconError as err:
        return str(err)
    return ""


def tool(name: str) -> str:
    path = shutil.which(name)
    if not path:
        raise BuildError(f"找不到 {name}，安装方法见 {GUIDE}")
    return path


def run(command: list[str], cwd: Path) -> None:
    print(f"[ANDROID] {' '.join(command)}", flush=True)
    try:
        code = subprocess.run(command, cwd=cwd, check=False).returncode
    except OSError as err:
        raise BuildError(f"{command[0]} 无法运行：{err}") from err
    if code:
        raise BuildError(f"{Path(command[0]).name} 失败，返回 {code}")


def git(*args: str) -> str:
    try:
        done = subprocess.run(["git", "-C", str(ROOT), *args], capture_output=True, text=True, encoding="utf-8",
                              check=False)
    except OSError:
        return ""
    return done.stdout.strip() if done.returncode == 0 else ""


def cargo_ndk(abis: list[str], jobs: int | None, *rest: str) -> None:
    for variable in ("ANDROID_HOME", "ANDROID_NDK_HOME"):
        if not Path(os.environ.get(variable) or "/nonexistent").is_dir():
            raise BuildError(f"环境变量 {variable} 没有指向一个目录，安装方法见 {GUIDE}")
    targets = [part for abi in abis for part in ("-t", abi)]
    if jobs:
        os.environ["CARGO_BUILD_JOBS"] = str(jobs)
    run([tool("cargo"), "ndk", *targets, "-P", str(MIN_SDK), *rest], ROOT)


def build_library(abis: list[str], out: Path, jobs: int | None) -> None:
    shutil.rmtree(out, ignore_errors=True)
    cargo_ndk(abis, jobs, "-o", str(out), "build", "-p", "lf2-android", "--profile", "desktop", "--locked")


def check(abis: list[str], jobs: int | None = None) -> None:
    """Looks at the code that is compiled for Android only."""
    cargo_ndk(abis, jobs, "clippy", "-p", "lf2-android", "-p", "lf2-desktop", "--locked", "--", "-D", "warnings")


def build(
    apps: list[str], abis: list[str], dist: Path, out: Path, icons: Path | None = None, jobs: int | None = None
) -> list[Path]:
    """Returns where the finished apps are."""
    parts = out / "parts"
    for name in apps:
        game = collect(dist, list(APPS[name].editions))
        archive = pack(game.files, parts / name / "assets" / "game")
        labels = "、".join(EDITION_LABELS[edition] for edition in game.editions)
        print(f"[ANDROID] {APPS[name].name}：{labels}；{len(game.files)} 个游戏文件，"
              f"共 {archive.stat().st_size / 1e6:.1f} MB", flush=True)
        print_gaps(game, "ANDROID")
        if why := make_icon(name, parts / name / "res", icons):
            print(f"[ANDROID] 没有做出图标，用系统默认的：{why}", flush=True)
    build_library(abis, parts / "lib", jobs)

    # Later builds have larger numbers, so that they can be installed over this one.
    number = git("rev-list", "--count", "HEAD") or "1"
    commit = git("rev-parse", "--short", "HEAD") or "0"
    run([tool("gradle"), "--no-daemon", "--console=plain", f"-Plf2.parts={parts.resolve()}",
         f"-Plf2.build={number}", f"-Plf2.commit={commit}",
         *(f":app:assemble{name.capitalize()}Release" for name in apps)], ANDROID)
    done = []
    for name in apps:
        built = ANDROID / "app" / "build" / "outputs" / "apk" / name / "release" / f"app-{name}-release.apk"
        done.append(Path(shutil.copy2(built, out / f"{APPS[name].name}.apk")))
    return done


def main(argv=None) -> int:
    use_utf8_output()
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--apps", nargs="+", choices=list(APPS), default=list(APPS),
                        help="Apps to build (default: both).")
    parser.add_argument("--abis", nargs="+", choices=ABIS, default=["arm64-v8a"],
                        help="Processors to build for. Phones have arm64-v8a (default). The emulator on a PC "
                             "has x86_64.")
    parser.add_argument("--dist", type=Path, default=ROOT / "dist",
                        help="Folder with manifests/, cas/ and bgm/ (default: dist/ of this checkout).")
    parser.add_argument("--out", type=Path, default=ROOT / "target" / "android",
                        help="Folder for the apps (default: target/android/).")
    parser.add_argument("--icons", type=Path, metavar="DIR",
                        help="Folder that tools/build_icons.py --out has written elsewhere, for a computer "
                             "without the files of the original games.")
    parser.add_argument("--jobs", type=int, help="How many parts cargo may compile at the same time.")
    parser.add_argument("--check", action="store_true",
                        help="Only run clippy on the code for Android, without building an app.")
    args = parser.parse_args(argv)
    try:
        if args.check:
            check(args.abis, args.jobs)
            return 0
        done = build(args.apps, args.abis, args.dist, args.out.absolute(), args.icons, args.jobs)
    except (BuildError, GameFilesError) as err:
        print(f"[ANDROID] {err}", file=sys.stderr, flush=True)
        return 1
    for app in done:
        print(f"[ANDROID] {app}：{app.stat().st_size / 1e6:.1f} MB", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
