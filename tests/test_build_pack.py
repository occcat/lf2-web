import hashlib
import json
import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / "tools"))
import build_pack


class BuildPackTest(unittest.TestCase):
    def test_builds_canonical_pack_manifest_and_blobs(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            src = root / "src"
            out = root / "out"
            (src / "scripts").mkdir(parents=True)
            (src / "sprite" / "mods").mkdir(parents=True)

            lua_code = (
                b'lf2.register_character({ id = "mod:pack_hero", name = "Pack Hero", '
                b"frames = { [0] = { pic = 0, state = 0, wait = 5, next = 0 } } })\n"
            )
            bmp_stub = b"BM\x10\x00\x00\x00\x00\x00\x00\x00"
            (src / "scripts" / "PackHero.lua").write_bytes(lua_code)
            (src / "sprite" / "mods" / "Hero_0.BMP").write_bytes(bmp_stub)

            manifest = build_pack.build_pack(
                src,
                out,
                pack_id="mod.pack_hero.v1",
                dependencies=["core.base.v1"],
            )
            self.assertEqual(manifest["schema_version"], 1)
            self.assertEqual(manifest["pack_id"], "mod.pack_hero.v1")
            self.assertEqual(len(manifest["entries"]), 2)

            paths = [e["logical_path"] for e in manifest["entries"]]
            self.assertEqual(paths, ["scripts/packhero.lua", "sprite/mods/hero_0.bmp"])

            for e in manifest["entries"]:
                blob = (out / "blobs" / e["sha256"]).read_bytes()
                self.assertEqual(len(blob), e["compressed_bytes"])
                self.assertEqual(hashlib.sha256(blob).hexdigest(), e["sha256"])

            recomputed = build_pack.compute_root_sha256(
                manifest["pack_id"],
                manifest["schema_version"],
                manifest["dependencies"],
                manifest["entries"],
            )
            self.assertEqual(manifest["manifest_root_sha256"], recomputed)

            disk_manifest = json.loads((out / "pack.json").read_text(encoding="utf-8"))
            self.assertEqual(disk_manifest, manifest)


if __name__ == "__main__":
    unittest.main()
