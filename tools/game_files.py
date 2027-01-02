"""Which files of `dist/` an app needs for some editions. Used by everything that puts them into an app."""

from __future__ import annotations

import json
from dataclasses import dataclass, field
from pathlib import Path

ASSETS_HINT = "python tools/build_assets.py"
GUESTS_HINT = "python tools/build_assets.py --guests-only"
# In the order in which they are offered. The names are those of the web page.
EDITION_LABELS = {
    "vanilla": "官方原版",
    "ver1": "凯特原版模式",
    "ver2": "凯特隐藏模式 I",
    "ver3": "凯特隐藏模式 II",
    "ntsd": "NTSD 2.4",
}
KATE_EDITIONS = ("ver1", "ver2", "ver3")


class GameFilesError(Exception):
    """Something the user has to put right before there can be an app."""


@dataclass
class GameFiles:
    editions: list[str]
    files: dict[str, Path] = field(default_factory=dict)
    """Where they are, by where they belong below the folder of the app."""
    cas_files: int = 0
    without_guests: list[str] = field(default_factory=list)
    """Editions whose fighters cannot play along in the others."""
    missing_music: list[str] = field(default_factory=list)


def read_manifest(dist: Path, edition: str) -> dict:
    path = dist / "manifests" / f"{edition}.json"
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except OSError as err:
        raise GameFilesError(f"找不到 {edition} 的清单 {path}，先运行 {ASSETS_HINT}") from err
    except ValueError as err:
        raise GameFilesError(f"{path} 不是有效的清单：{err}") from err


def manifest_needs(manifest: dict) -> tuple[set[str], set[str]]:
    """The files in `cas/` and the folders in `bgm/` that an edition reads."""
    cas = set()
    for logical, entry in manifest.get("files", {}).items():
        folder, _, name = str(entry.get("url", "")).partition("/")
        if folder != "cas" or not name or "/" in name or name in (".", ".."):
            raise GameFilesError(f"清单里 {logical} 的地址不在 cas/ 下：{entry.get('url')!r}")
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


def collect(dist: Path, editions: list[str]) -> GameFiles:
    """What belongs into an app with these editions."""
    editions = [ed for ed in EDITION_LABELS if ed in editions]
    if not editions:
        raise GameFilesError(f"至少选一个版本：{' '.join(EDITION_LABELS)}")
    cas: set[str] = set()
    families: set[str] = set()
    for edition in editions:
        needed_cas, needed_families = manifest_needs(read_manifest(dist, edition))
        cas |= needed_cas
        families |= needed_families
    missing = sorted(file for file in cas if not (dist / "cas" / file).is_file())
    if missing:
        raise GameFilesError(
            f"清单列出的 {len(missing)} 个文件不在 {dist / 'cas'}，例如 {missing[0]}，先运行 {ASSETS_HINT}"
        )

    found = GameFiles(editions, cas_files=len(cas))
    names = [f"manifests/{edition}.json" for edition in editions]
    # Which files the fighters of an edition need elsewhere. They play along in the other editions of
    # the app, and the others in an online room can have them from here.
    for edition in editions:
        if (dist / "guests" / f"{edition}.json").is_file():
            names.append(f"guests/{edition}.json")
        else:
            found.without_guests.append(edition)
    names += [f"cas/{file}" for file in sorted(cas)]
    # A missing folder only costs the music, as it does when playing from dist/.
    for family in sorted(families):
        folder = dist / "bgm" / family
        if folder.is_dir():
            tracks = sorted(path for path in folder.rglob("*") if path.is_file())
            names += [path.relative_to(dist).as_posix() for path in tracks]
        else:
            found.missing_music.append(family)
    found.files = {name: dist / name for name in names}
    return found


def print_gaps(found: GameFiles, tag: str) -> None:
    """Says what the app will be without."""
    if found.without_guests:
        print(f"[{tag}] 没有客方名单，这些版本的角色不能到别的版本里出场，联机时也不能单独借给别人："
              f"{' '.join(found.without_guests)}。需要的话先运行 {GUESTS_HINT}，再重来一次", flush=True)
    if found.missing_music:
        print(f"[{tag}] 没有找到这些配乐目录，对应的音乐不会播放：{' '.join(found.missing_music)}", flush=True)
