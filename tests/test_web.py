"""Run the real build and server in an isolated tree without private game files."""
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
from urllib.request import ProxyHandler, build_opener

ROOT = Path(__file__).resolve().parents[1]
EDITIONS = ("vanilla", "ntsd", "ver1", "ver2", "ver3")


class WebTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.dist = self.root / "dist"
        self.resources = self.root / "inputs"
        (self.root / "tools").mkdir()
        for script in ("build_assets.py", "server.py", "move_guide.py", "move_names.py", "music.py", "refresh_guides.py"):
            shutil.copy(ROOT / "tools" / script, self.root / "tools")

    def test_web_scripts(self):
        html = (ROOT / "web/index.html").read_text(encoding="utf-8")
        self.assertIn('src="lf2_kate.js', html)
        scripts = re.findall(r"<script>(.*?)</script>", html, re.S)
        self.assertTrue(scripts)
        for script in scripts:
            subprocess.run(["node", "--check"], input=script.encode(), check=True)

    def test_function_keys(self):
        html = (ROOT / "web/index.html").read_text(encoding="utf-8")
        rules = re.findall(r"^  function (?:functionNumber|functionEnabled|functionWarning)\(.*?^  }", html, re.S | re.M)
        self.assertEqual(len(rules), 3)
        checks = """
        const assert = require('node:assert/strict');
        const aliases = [...'1234567890'].map(d => 'Digit' + d).concat('Minus', 'Equal');
        aliases.forEach((code, i) => {
          assert.equal(functionNumber({code, altKey: true}), i + 1);
          assert.equal(functionNumber({code: 'F' + (i + 1)}), i + 1);
          assert.equal(functionNumber({code}), 0);
        });
        for (const key of ['ctrlKey', 'metaKey', 'shiftKey', 'isComposing']) {
          assert.equal(functionNumber({code:'Digit1', altKey:true, [key]:true}), 0);
        }
        assert.equal(functionNumber({code:'F4', altKey:true}), 0);
        const battle = {inBattle:true, functionUnlocked:true};
        const enabled = st => aliases.map((_, i) => i+1).filter(n => functionEnabled(n, st));
        assert.deepEqual(enabled({}), [10,11,12]);
        assert.deepEqual(enabled({inBattle:true}), [10,11,12]);  // Older Wasm.
        assert.equal(enabled(battle).length, 12);
        assert.deepEqual(enabled({...battle, functionUnlocked:false}), [1,2,3,4,5,10,11,12]);
        assert.deepEqual(enabled({...battle, functionLocked:true}), [1,2,4,5,10,11,12]);
        assert.deepEqual(enabled({...battle, roundEnding:true}), [1,2,3,4,5,6,10,11,12]);
        const result = {...battle, roundEnding:true, canRematch:true};
        assert.deepEqual(enabled(result), [1,2,3,4,5,6,7,10,11,12]);
        for (const flag of ['functionLocked', 'playback', 'online']) {
          assert.ok(!enabled({...result, [flag]:true}).includes(7));
        }
        assert.ok(!enabled({...result, functionUnlocked:false}).includes(7));
        assert.deepEqual(enabled({...battle, playback:true, paused:true}), [1,2,4,6,10,11,12]);
        assert.ok(functionWarning(3, battle) && functionWarning(4, battle));
        assert.ok(functionWarning(9, {...battle, stageMode:true}));
        assert.equal(functionWarning(9, battle), '');
        """
        subprocess.run(["node"], input="\n".join(rules) + checks, text=True, check=True, timeout=10)

    def build_assets(self):
        return subprocess.run(
            [sys.executable, self.root / "tools/build_assets.py"],
            env={**os.environ, "LF2_RESOURCES": str(self.resources)},
            capture_output=True, encoding="utf-8", timeout=30,
        )

    def test_missing_inputs_preserve_previous_build(self):
        old = self.dist / "cas/previous.bin"
        old.parent.mkdir(parents=True)
        old.write_bytes(b"keep")
        result = self.build_assets()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("docs/resources.md", result.stderr)
        self.assertEqual(old.read_bytes(), b"keep")
        self.assertFalse((self.dist / "manifests").exists())

    def test_manifests_share_identical_files(self):
        # One 24-bit pixel and a padded row, generated entirely in memory.
        bmp = struct.pack("<2sIHHI", b"BM", 58, 0, 0, 54)
        bmp += struct.pack("<IiiHHIIiiII", 40, 1, 1, 1, 24, 0, 4, 0, 0, 0, 0)
        bmp += bytes((18, 52, 86, 0))
        ui = [self.root / "LF2-decomp/lifted/data/ui", self.resources / "ntsd-ui"]
        ui.extend(self.resources / f"kate-ui/rsrc_ver{i}" for i in (1, 2, 3))
        for path in ui:
            path.mkdir(parents=True)
            (path / "TEST.bmp").write_bytes(bmp)
        games = ["vanilla", "ntsd"] + [f"kate/LF2_Kate_Ver{i}" for i in (1, 2, 3)]
        for name in games:
            data = self.resources / name / "data"
            data.mkdir(parents=True)
            (data / "data.txt").write_bytes(b"<object>\nid: 7 type: 0 file: DATA\\test.dat\n<object_end>")
            (data / "TEST.dat").write_bytes(
                b"<bmp_begin>\nname: Example\n<bmp_end>\n"
                b"<frame> 0 standing\n hit_Fa: 251\n<frame_end>\n"
                b"<frame> 251 ball\n mp: 120\n<frame_end>"
            )
            (data / "broken.wav").write_bytes(b"invalid")
        result = self.build_assets()
        self.assertEqual(result.returncode, 0, result.stderr)
        manifests = self.dist / "manifests"
        self.assertEqual({p.stem for p in manifests.glob("*.json")}, set(EDITIONS))
        urls = set()
        for key in EDITIONS:
            manifest = json.loads((manifests / f"{key}.json").read_text(encoding="utf-8"))
            self.assertEqual(manifest["edition"], key)
            self.assertNotIn("data/broken.wav", manifest["files"])
            url = manifest["files"]["data/ui/test.bmp"]["url"]
            self.assertEqual((self.dist / url).read_bytes(), bmp)
            hero = manifest["characters"][0]
            self.assertEqual(hero["name"], "Example")
            self.assertEqual(hero["moves"][0]["input"], "防+前+攻")
            if key.startswith("ver"):
                self.assertEqual(hero["nameZh"], "凯特")
                self.assertEqual(hero["moves"][0]["skill"], "雷电球")
            urls.add(url)
        self.assertEqual(len(urls), 1)

        # Re-derive from CAS alone. A missing input must not partially update other editions.
        before = {p: p.read_bytes() for p in manifests.glob("*.json")}
        cmd = [sys.executable, self.root / "tools/refresh_guides.py", self.dist]
        subprocess.run(cmd, capture_output=True, check=True, timeout=30)
        self.assertEqual(before, {p: p.read_bytes() for p in before})
        bad = manifests / "ver3.json"
        changed = json.loads(before[bad])
        del changed["files"]["data/test.dat"]
        before[bad] = json.dumps(changed).encode()
        bad.write_bytes(before[bad])
        first = manifests / "ver1.json"
        before[first] = before[first].replace(b"Example", b"Other")
        first.write_bytes(before[first])
        result = subprocess.run(cmd, capture_output=True, timeout=30)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(before, {p: p.read_bytes() for p in before})

    def test_local_server(self):
        (self.dist / "cas").mkdir(parents=True)
        (self.dist / "index.html").write_bytes(b"index")
        (self.dist / "test.wasm").write_bytes(b"wasm")
        (self.dist / "cas/test.bmp").write_bytes(b"image")
        local = build_opener(ProxyHandler({}))
        with subprocess.Popen(
            [sys.executable, self.root / "tools/server.py", "0"],
            stdout=subprocess.PIPE, text=True,
        ) as server:
            try:
                url = server.stdout.readline().strip().split()[-1]
                self.assertTrue(url.startswith("http://127.0.0.1:"))
                with local.open(url, timeout=5) as response:
                    self.assertEqual(response.read(), b"index")
                    self.assertIn("no-store", response.headers["Cache-Control"])
                with local.open(url + "test.wasm", timeout=5) as response:
                    self.assertEqual(response.headers["Content-Type"], "application/wasm")
                with local.open(url + "cas/test.bmp", timeout=5) as response:
                    self.assertIn("immutable", response.headers["Cache-Control"])
            finally:
                server.terminate()
