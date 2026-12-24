"""Refresh derived metadata in an existing local build without repacking game files."""
import argparse
import json
from pathlib import Path

from console import use_utf8_output
from move_guide import build_characters
from music import silent_tracks


def refresh(root):
    manifests = {p: json.loads(p.read_text(encoding="utf-8")) for p in (root / "manifests").glob("*.json")}
    if not manifests:
        raise SystemExit("未找到版本清单，请先运行 tools/build_assets.py")
    music = {m["family"]: m.get("bgm", {}) for m in manifests.values()}
    silence = silent_tracks(root, music.get("kate", {}), music.get("vanilla", {}))
    for path, manifest in manifests.items():
        manifest["silentBgm"] = silence if manifest["family"] == "kate" else {}
        chars = build_characters(manifest["files"], manifest["family"], root)
        if not chars or {c["id"] for c in manifest["characters"]} - {c["id"] for c in chars}:
            raise SystemExit(f"{path.name} 缺少角色数据，保留原有清单")
        manifest["characters"] = chars
    for path, manifest in manifests.items():
        temp = path.with_suffix(".json.tmp")
        temp.write_text(json.dumps(manifest, ensure_ascii=False), encoding="utf-8")
        temp.replace(path)
        print(f"{path.name} 已更新")


if __name__ == "__main__":
    use_utf8_output()
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dist", nargs="?", type=Path, default=Path(__file__).resolve().parents[1] / "dist")
    refresh(parser.parse_args().dist)
