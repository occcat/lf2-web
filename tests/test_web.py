"""Run the real build and server in an isolated tree without private game files."""
from contextlib import redirect_stdout
import hashlib
import importlib
import io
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
from unittest.mock import patch
from urllib.error import HTTPError
from urllib.request import ProxyHandler, Request, build_opener

import zstandard

ROOT = Path(__file__).resolve().parents[1]
EDITIONS = ("vanilla", "ntsd", "ver1", "ver2", "ver3")


def _build_synthetic_pe_with_bitmaps(named_dibs: list[tuple[str, bytes]], kind: int = 2) -> bytes:
    """Build a minimal valid Win32 PE32 binary embedding named DIB resources, by default RT_BITMAP (type 2)."""
    rsrc_rva = 0x2000
    rsrc_file_off = 0x200

    # Build .rsrc section layout:
    # - Level 1 directory (type=2 RT_BITMAP): 16 + 8 = 24 bytes
    # - Level 2 directory (N named bitmap entries): 16 + 8*N bytes
    # - Level 3 directories (1 lang entry each, 0x0409): N * (16 + 8) bytes
    # - Data entries (IMAGE_RESOURCE_DATA_ENTRY, 16 bytes each): N * 16 bytes
    # - UTF-16LE name strings (2-byte len + UTF-16LE, 4-byte aligned)
    # - Raw DIB payloads (4-byte aligned)
    n = len(named_dibs)
    lvl1_off = 0
    lvl2_off = lvl1_off + 24
    lvl3_base = lvl2_off + 16 + 8 * n
    data_entry_base = lvl3_base + 24 * n
    str_cursor = data_entry_base + 16 * n

    name_offsets = []
    name_blobs = bytearray()
    for name, _ in named_dibs:
        name_offsets.append(str_cursor + len(name_blobs))
        encoded = name.encode("utf-16-le")
        name_blobs += struct.pack("<H", len(name)) + encoded
        while len(name_blobs) & 3:
            name_blobs += b"\x00"

    dib_cursor = str_cursor + len(name_blobs)
    dib_offsets = []
    dib_blobs = bytearray()
    for _, dib in named_dibs:
        dib_offsets.append(dib_cursor + len(dib_blobs))
        dib_blobs += dib
        while len(dib_blobs) & 3:
            dib_blobs += b"\x00"

    rsrc = bytearray()
    # Level 1: 0 named, 1 ID entry (the type -> lvl2)
    rsrc += struct.pack("<IIHHHH", 0, 0, 0, 0, 0, 1)
    rsrc += struct.pack("<II", kind, 0x80000000 | lvl2_off)
    # Level 2: N named entries, 0 ID entries
    rsrc += struct.pack("<IIHHHH", 0, 0, 0, 0, n, 0)
    for i in range(n):
        rsrc += struct.pack("<II", 0x80000000 | name_offsets[i], 0x80000000 | (lvl3_base + i * 24))
    # Level 3: language 0x0409 -> data entry
    for i in range(n):
        rsrc += struct.pack("<IIHHHH", 0, 0, 0, 0, 0, 1)
        rsrc += struct.pack("<II", 0x0409, data_entry_base + i * 16)
    # IMAGE_RESOURCE_DATA_ENTRY records
    for i, (_, dib) in enumerate(named_dibs):
        rsrc += struct.pack("<IIII", rsrc_rva + dib_offsets[i], len(dib), 0, 0)
    rsrc += name_blobs
    rsrc += dib_blobs

    rsrc_raw_size = (len(rsrc) + 0x1FF) & ~0x1FF
    rsrc_padded = bytes(rsrc) + b"\x00" * (rsrc_raw_size - len(rsrc))

    # DOS header (64B) + PE header at 0x80
    pe_off = 0x80
    dos = bytearray(pe_off)
    dos[0:2] = b"MZ"
    struct.pack_into("<I", dos, 0x3C, pe_off)

    # COFF header (20B) + Optional header PE32 (224B) + 1 section header (40B)
    opt_size = 224
    coff = struct.pack("<4sHHIIIHH", b"PE\x00\x00", 0x014C, 1, 0, 0, 0, opt_size, 0x0102)
    opt = bytearray(opt_size)
    struct.pack_into("<H", opt, 0, 0x010B)   # PE32 magic
    struct.pack_into("<I", opt, 92, 16)      # NumberOfRvaAndSizes
    struct.pack_into("<II", opt, 96 + 16, rsrc_rva, len(rsrc))  # Resource Directory

    sec = struct.pack(
        "<8sIIIIIIHHI",
        b".rsrc\x00\x00\x00",
        len(rsrc),
        rsrc_rva,
        rsrc_raw_size,
        rsrc_file_off,
        0, 0, 0, 0,
        0x40000040,
    )
    headers = bytes(dos) + coff + bytes(opt) + sec
    assert len(headers) <= rsrc_file_off
    return headers + b"\x00" * (rsrc_file_off - len(headers)) + rsrc_padded


def import_tool(name: str):
    sys.path.insert(0, str(ROOT / "tools"))
    try:
        return importlib.import_module(name)
    finally:
        sys.path.pop(0)


def import_build_engine():
    return import_tool("build_engine")


def wav_file(samples: bytes, channels: int, bits: int, extra: bytes = b"") -> bytes:
    """A PCM WAV with `extra` chunks before its samples."""
    width = channels * bits // 8
    chunks = struct.pack("<4sIHHIIHH", b"fmt ", 16, 1, channels, 22050, 22050 * width, width, bits)
    chunks += extra + struct.pack("<4sI", b"data", len(samples)) + samples
    return struct.pack("<4sI4s", b"RIFF", 4 + len(chunks), b"WAVE") + chunks


def encrypt_dat(text: bytes) -> bytes:
    key = b"SiuHungIsAGoodBearBecauseHeIsVeryGood"
    return bytes((byte + key[i % len(key)]) & 0xFF for i, byte in enumerate(bytes(123) + text))


class WebTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.dist = self.root / "dist"
        self.resources = self.root / "inputs"
        (self.root / "tools").mkdir()
        for script in ("console.py", "build_assets.py", "server.py", "move_guide.py", "move_names.py", "music.py", "pe_resources.py", "refresh_guides.py"):
            shutil.copy(ROOT / "tools" / script, self.root / "tools")

    def test_web_scripts(self):
        html = (ROOT / "web/index.html").read_text(encoding="utf-8")
        self.assertIn('src="lf2_kate.js', html)
        self.assertIn("Module.audioContext", html)
        scripts = re.findall(r"<script>(.*?)</script>", html, re.S)
        self.assertTrue(scripts)
        for script in scripts:
            subprocess.run(["node", "--check"], input=script.encode(), check=True)
        subprocess.run(["node", "--check", str(ROOT / "web/lf2_loader.js")], check=True)

    def test_the_move_list_shows_the_face_of_the_character_selection(self):
        html = (ROOT / "web/index.html").read_text(encoding="utf-8")
        function = re.search(r"\n  function portrait\(character\) \{.*?\n  \}\n", html, re.S)[0]
        script = function + """
          const escapeText = text => String(text);
          const assetName = url => url.split('/').pop();
          const face = name => ({url: `cas/${name}.bmp`});
          const activeManifest = {files: {
            'sprite/sys/lee_f.bmp': face('aa01'), 'sprite/sys/naruto_f.bmp': face('aa02'),
            'sprite/sys/kyubi_f.bmp': face('aa03'), 'sprite/kate/kate_f.bmp': face('aa04'),
            'sprite/sys/packed_f.bmp': {url: 'cas/aa05-bb.bmp.zst'},
          }};
          const shown = character => (portrait(character).match(/src="([^"]*)"/) || [null, null])[1];
          console.log(JSON.stringify([
            // The file need not be called like the fighter.
            shown({name: 'Rock_Lee', head: 'sprite/sys/lee_f.bmp'}),
            // Two fighters with one name each get their own face.
            shown({name: 'Naruto', head: 'sprite/sys/naruto_f.bmp'}),
            shown({name: 'Naruto', head: 'sprite/sys/kyubi_f.bmp'}),
            // Manifests from before only know the name.
            shown({name: 'Kate'}), shown({name: 'Naruto'}),
            // A face the edition does not ship, and one a browser cannot show.
            shown({name: 'Rock_Lee', head: 'sprite/sys/missing_f.bmp'}),
            shown({name: 'Packed', head: 'sprite/sys/packed_f.bmp'}),
          ]));
        """
        result = subprocess.run(["node", "-e", script], capture_output=True, encoding="utf-8", check=True)
        self.assertEqual(json.loads(result.stdout), [
            "cas/aa01.bmp", "cas/aa02.bmp", "cas/aa03.bmp", "cas/aa04.bmp", "cas/aa02.bmp", None, None,
        ])

    def run_build_engine(self, *args, wasm_opt="/opt/wasm-opt", debug=False):
        """Run the build script on a fake checkout. cargo and wasm-opt are replaced by stand-ins."""
        build_engine = import_build_engine()
        shutil.copytree(ROOT / "web", self.root / "web")
        (self.root / "Cargo.toml").write_text("", encoding="utf-8")
        commands = []

        def fake_run(cmd, cwd=None):
            commands.append(cmd)
            if cmd[0] == "/bin/cargo" and "--target" in cmd:
                profile = cmd[cmd.index("--profile") + 1] if "--profile" in cmd else "debug"
                out = self.root / "target/wasm32-unknown-unknown" / profile
                out.mkdir(parents=True, exist_ok=True)
                (out / "lf2_wasm.wasm").write_bytes(b"cargo" * 1024)
            elif cmd[0] == "/opt/wasm-opt":
                Path(cmd[cmd.index("-o") + 1]).write_bytes(b"small" * 512)

        tools = {"cargo": "/bin/cargo", "wasm-opt": wasm_opt}
        output = io.StringIO()
        with (
            patch.object(build_engine, "ROOT", self.root),
            patch.object(import_tool("build_icons"), "ROOT", self.root),
            patch.object(build_engine, "run_cmd", fake_run),
            patch.object(build_engine, "use_utf8_output"),
            patch.object(build_engine.shutil, "which", tools.get),
            redirect_stdout(output),
        ):
            build_engine.main(
                ["--debug" if debug else "--release", *args, "--dist", str(self.dist), "--qa-dir", str(self.root / "qa")]
            )
        return commands, output.getvalue()

    def test_build_engine_separates_profiles_and_reports_sizes(self):
        commands, output = self.run_build_engine("--qa", "--desktop")
        cargo = [cmd[1:] for cmd in commands if cmd[0] == "/bin/cargo"]
        wasm = ["build", "-p", "lf2-wasm", "--target", "wasm32-unknown-unknown", "--profile"]
        self.assertEqual(
            cargo,
            [
                [*wasm, "release"],
                [*wasm, "wasm-qa", "--features", "qa"],
                ["build", "-p", "lf2-desktop", "--profile", "desktop"],
            ],
        )
        manifest = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
        for profile in ("wasm-qa", "desktop"):
            self.assertIn(f"[profile.{profile}]", manifest)
        for wasm_file in (self.dist / "lf2_kate.wasm", self.root / "qa/qa.wasm"):
            self.assertEqual(wasm_file.read_bytes(), b"small" * 512)
            self.assertRegex(output, rf"{wasm_file.name}：2\.5 KB，gzip 后 0\.0 KB，已执行 wasm-opt .*优化前 5\.0 KB")

    def test_build_engine_records_where_products_come_from(self):
        self.run_build_engine("--qa")
        record = self.root / "target/builds.json"
        builds = json.loads(record.read_text(encoding="utf-8"))
        self.assertEqual(set(builds), {"lf2_kate.wasm", "lf2_kate.js", "index.html", "app.webmanifest", "assets.js", "share.js", "direct.js", "online.js", "gamepads.js", "qa.wasm"})
        self.assertEqual(builds["qa.wasm"]["sha256"], hashlib.sha256((self.root / "qa/qa.wasm").read_bytes()).hexdigest())
        self.assertEqual([builds["qa.wasm"][key] for key in ("commit", "main", "changed")], [None, None, False])

        # In a repository of its own, whose main is one commit behind.
        def git(*args):
            identity = ["-c", "user.name=test", "-c", "user.email=test@localhost"]
            return subprocess.run(["git", "-C", self.root, *identity, *args], check=True, capture_output=True, encoding="utf-8").stdout.strip()

        git("init", "-q")
        git("add", "web", "Cargo.toml")
        git("commit", "-q", "-m", "main")
        git("update-ref", "refs/remotes/origin/main", "HEAD")
        main = git("rev-parse", "HEAD")
        git("commit", "-q", "--allow-empty", "-m", "branch")
        shutil.rmtree(self.root / "web")
        self.run_build_engine()
        builds = json.loads(record.read_text(encoding="utf-8"))
        page = builds["index.html"]
        self.assertEqual([page[key] for key in ("commit", "main", "changed")], [git("rev-parse", "HEAD"), main, False])
        self.assertIsNone(builds["qa.wasm"]["commit"], "it was not built again")

        shutil.rmtree(self.root / "web")
        (self.root / "crates").mkdir()
        (self.root / "crates/new.rs").write_text("", encoding="utf-8")
        self.run_build_engine()
        self.assertTrue(json.loads(record.read_text(encoding="utf-8"))["index.html"]["changed"])

    def test_the_page_is_built_with_and_without_an_icon(self):
        commands, output = self.run_build_engine()
        self.assertEqual(len(commands), 2)
        self.assertIn("[WEB] 没有更新网页图标：没有 ", output)
        self.assertFalse((self.dist / "icons").exists())
        self.assertEqual((self.dist / "index.html").read_bytes(), (ROOT / "web/index.html").read_bytes())

        icons = import_tool("build_icons")
        rows = [bytes((90, 140, 220)) * 32] * 32
        (self.root / "LF2-decomp/decompiled/resources/icon").mkdir(parents=True)
        (self.root / "LF2-decomp/decompiled/resources/icon/lf2.ico").write_bytes(icons.ico([rows]))
        shutil.rmtree(self.root / "web")
        _, output = self.run_build_engine()
        self.assertIn("[WEB] icons/：原版图标", output)
        # Everything that the page and its manifest name is there, and the page itself is the same.
        page = (self.dist / "index.html").read_text(encoding="utf-8")
        manifest = json.loads((self.dist / "app.webmanifest").read_text(encoding="utf-8"))
        named = re.findall(r'href="(icons/[^"]+)"', page) + [icon["src"] for icon in manifest["icons"]]
        self.assertEqual(sorted(named), sorted(f"icons/{file.name}" for file in (self.dist / "icons").iterdir()))
        for icon in manifest["icons"]:
            size = struct.unpack_from(">II", (self.dist / icon["src"]).read_bytes(), 16)
            self.assertEqual("{}x{}".format(*size), icon["sizes"])

    def test_build_engine_reports_missing_wasm_opt(self):
        _, output = self.run_build_engine(wasm_opt=None)
        self.assertIn("[WARN] PATH 中找不到 wasm-opt，lf2_kate.wasm 未经优化", output)
        self.assertRegex(output, r"lf2_kate\.wasm：5\.0 KB，.*未经 wasm-opt 优化（找不到 wasm-opt）")
        self.assertEqual((self.dist / "lf2_kate.wasm").read_bytes(), b"cargo" * 1024)

    def test_build_engine_debug_and_skipped_wasm_opt(self):
        commands, output = self.run_build_engine("--desktop-check", debug=True)
        self.assertEqual([cmd[1] for cmd in commands], ["build", "check"])
        self.assertFalse(any("--profile" in cmd for cmd in commands))
        self.assertIn("调试构建，未经优化", output)
        shutil.rmtree(self.root / "web")
        commands, output = self.run_build_engine("--no-wasm-opt")
        self.assertEqual(len(commands), 1)
        self.assertIn("未经 wasm-opt 优化（--no-wasm-opt）", output)

    def test_build_engine_qa_shims(self):
        build_engine = import_build_engine()
        qa_dir = self.root / "qa_out"
        build_engine.generate_qa_shims(qa_dir)
        for name in ("qa.cjs", "qa_skills.cjs"):
            p = qa_dir / name
            self.assertTrue(p.is_file())
            subprocess.run(["node", "--check", str(p)], check=True)
        # Verify both CommonJS modules export createModule function cleanly.
        subprocess.run(
            [
                "node", "-e",
                "const a = require(process.argv[1]); const b = require(process.argv[2]); "
                "if (typeof a !== 'function' || a !== b || a.createModule !== a) process.exit(1);",
                str(qa_dir / "qa.cjs"),
                str(qa_dir / "qa_skills.cjs"),
            ],
            check=True,
        )

    def test_random_seed(self):
        html = (ROOT / "web/index.html").read_text(encoding="utf-8")
        rule = re.search(r"^  function randomSeed\(.*?^  }", html, re.S | re.M).group()
        checks = """
        const assert = require('node:assert/strict');
        const seed = search => randomSeed(new URLSearchParams(search));
        assert.deepEqual(['?seed=7', '?ed=ver1&seed=0', '?seed=4294967295', '?seed=x'].map(seed), [7, 0, 4294967295, 0]);
        assert.ok(new Set(Array.from({length: 8}, () => seed('?ed=ver1'))).size > 1);
        """
        subprocess.run(["node"], input=rule + checks, encoding="utf-8", check=True, timeout=10)
        self.assertIn("Module._lf2_web_set_random_seed(randomSeed(params));", html)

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
        // Nothing is lost yet while the match waits for its files.
        const waiting = {inBattle: false, waitingForFiles: true, functionUnlocked: true};
        assert.deepEqual([enabled(waiting), functionWarning(4, waiting)], [[4, 10, 11, 12], '']);
        """
        subprocess.run(["node"], input="\n".join(rules) + checks, encoding="utf-8", check=True, timeout=10)

    def test_keys_are_kept_for_each_edition(self):
        html = (ROOT / "web/index.html").read_text(encoding="utf-8")
        names = "readKeySetting|writeKeySetting|storedPreset|storePreset|restoreKeys"
        rules = re.findall(rf"^  function (?:{names})\(.*?^  }}$", html, re.S | re.M)
        self.assertEqual(len(rules), 5)
        rules.insert(0, "const window = {};")
        for start in ("const EDITION_INDEX = ", "window.__lf2ControlsSaved = "):
            rules.append(re.search(rf"^  {re.escape(start)}.*?^  }};$", html, re.S | re.M)[0])
        checks = """
        const assert = require('node:assert/strict');
        const disk = new Map();
        let keySettings, full = false, blocked = false, engine;
        const localStorage = {
          getItem: name => { if (blocked) throw new Error('blocked'); return disk.get(name) ?? null; },
          setItem: (name, text) => { if (blocked || full) throw new Error('full'); disk.set(name, String(text)); },
          removeItem: name => { if (blocked) throw new Error('blocked'); disk.delete(name); },
        };
        const Module = {
          restoreControls: text => { engine.restored = text; return text !== 'damaged'; },
          _lf2_web_set_p1_preset: preset => { engine.preset = preset; },
        };
        const reload = () => { keySettings = new Map(); };
        const start = edition => {
          engine = {restored: null};
          restoreKeys(edition);
          return [engine.restored, engine.preset];
        };

        reload();
        assert.deepEqual(start('ver1'), [null, 0]);
        assert.equal(window.__lf2ControlsSaved(1, 'keys of ver1'), true);
        reload();
        assert.deepEqual(start('ver1'), ['keys of ver1', 2]);
        assert.deepEqual(start('ver2'), [null, 0], 'the others keep what they had');

        // A preset of the page is for every edition that does not use keys of its own.
        storePreset('ver2', 1);
        reload();
        assert.deepEqual([start('ver2'), start('ntsd')], [[null, 1], [null, 1]]);
        assert.deepEqual(start('ver1'), ['keys of ver1', 2]);
        storePreset('ver1', 0);
        reload();
        assert.deepEqual([start('ver1'), start('ntsd')], [['keys of ver1', 0], [null, 0]]);
        storePreset('ver1', 2);
        storePreset('vanilla', 2);
        reload();
        assert.deepEqual([start('ver1'), start('vanilla')], [['keys of ver1', 2], [null, 2]]);

        // Damaged text is reported once and does not come back.
        disk.set('lf2_controls_ver1', 'damaged');
        reload();
        assert.deepEqual(start('ver1'), ['damaged', 0]);
        reload();
        assert.deepEqual(start('ver1'), [null, 0]);

        // Without storage, everything lasts until the page is closed, and the engine hears about it.
        for (const trouble of ['full', 'blocked']) {
          full = trouble === 'full';
          blocked = trouble === 'blocked';
          assert.equal(window.__lf2ControlsSaved(4, 'keys of ntsd'), false);
          assert.deepEqual(start('ntsd'), ['keys of ntsd', 2]);
          reload();
          assert.deepEqual(start('ntsd'), [null, 0]);
        }
        """
        subprocess.run(["node"], input="\n".join(rules) + checks, encoding="utf-8", check=True, timeout=10)

    def test_the_engine_loads_the_edition_that_the_page_shows(self):
        html = (ROOT / "web/index.html").read_text(encoding="utf-8")
        rules = [
            re.search(r"^  const EDITION_INDEX = .*?^  };$", html, re.S | re.M)[0],
            re.search(r"^  function loadInEngine\(.*?^  }$", html, re.S | re.M)[0],
        ]
        checks = """
        const assert = require('node:assert/strict');
        // Like the real engine: it starts with the original game, and only loading applies the choice.
        let engineStarted, chosen, loaded, loads;
        let good = 1;
        const load = () => { loaded = [chosen, lent]; loads++; return good; };
        let lent;
        const Module = {_lf2_web_set_edition_index: index => { chosen = index; }, setBorrowed: borrowed => { lent = !!borrowed; },
          callMain: load, _lf2_web_reload_edition: load};
        assert.deepEqual(Object.keys(EDITION_INDEX), ['vanilla', 'ver1', 'ver2', 'ver3', 'ntsd']);
        for (const [first, index] of Object.entries(EDITION_INDEX)) {
          for (const [second, other] of Object.entries(EDITION_INDEX)) {
            [engineStarted, chosen, loaded, loads] = [false, 0, null, 0];
            loadInEngine(first);
            assert.deepEqual([engineStarted, loaded, loads], [true, [index, false], 1], `${first} opened directly`);
            loadInEngine(second, true);
            assert.deepEqual([loaded, loads], [[other, true], 2], `${first}, then ${second} from another player`);
          }
        }
        good = 0;
        assert.throws(() => loadInEngine('ver1'), /不能载入/);
        """
        subprocess.run(["node"], input="\n".join(rules) + checks, encoding="utf-8", check=True, timeout=10)

    def test_music_is_found_by_either_name(self):
        html = (ROOT / "web/index.html").read_text(encoding="utf-8")
        rules = [re.search(rf"^  function {name}\(.*?^  }}$", html, re.S | re.M)[0]
                 for name in ("canonicalBgmHref", "useMusicOf", "usingOriginal", "selectMusic")]
        rules += [re.search(r"^  const trackName = .*$", html, re.M)[0],
                  re.search(r"^  window\.__lf2BgmPlay = .*?^  };$", html, re.S | re.M)[0]]
        page = """
        const assert = require('node:assert/strict');
        const nothing = () => {};
        const window = {location: {href: 'http://here/'}}, bgmAudio = {src: ''};
        const bootOverlay = {classList: {contains: () => true}}, originalMusic = {classList: {toggle: nothing}, setAttribute: nothing};
        const [playMusic, syncBgmElementVolume] = [nothing, nothing];
        let currentBgmMap, silentBgm, requestedTrack, requestedKey, musicRenewed, musicError, bgmExplicitlyPaused;
        let desiredBgmUrl, desiredBgmLoop, engineBgmVol, preferOriginal = true;
        """
        checks = """
        const played = track => { window.__lf2BgmPlay(track, 80, 1); return bgmAudio.src; };
        useMusicOf({
          bgm: {'bgm/stage5.wma': 'bgm/kate/stage5.mp3', 'data/boss1.wma': 'https://files.example/bgm/kate/boss1.mp3?until=1'},
          silentBgm: {'bgm/kate/stage5.mp3': 'bgm/vanilla/stage5.mp3'},
        });
        // The files of the game say .wma. The script of a mod may say .mp3 too.
        for (const name of ['bgm/stage5.wma', 'bgm/stage5.mp3', 'BGM/Stage5.MP3']) {
          preferOriginal = true;
          assert.equal(played(name), 'http://here/bgm/vanilla/stage5.mp3', name);
          preferOriginal = false;
          assert.equal(played(name), 'http://here/bgm/kate/stage5.mp3', name);
        }
        assert.equal(played('data/boss1.mp3'), 'https://files.example/bgm/kate/boss1.mp3?until=1');
        // What the manifest does not list is asked for as it is.
        for (const name of ['bgm/ntsd/stage5.mp3', 'bgm/ntsd/stage5.wma']) assert.equal(played(name), 'http://here/bgm/ntsd/stage5.mp3');
        assert.equal(played('mods/song.ogg'), 'http://here/mods/song.ogg');
        """
        subprocess.run(["node"], input="\n".join([page, *rules, checks]), encoding="utf-8", check=True, timeout=10)

    def test_a_failed_download_is_explained(self):
        html = (ROOT / "web/index.html").read_text(encoding="utf-8")
        rules = [re.search(rf"^  (?:async )?function {name}\(.*?^  }}$", html, re.S | re.M)[0]
                 for name in ("renewLinks", "download", "fetchFile", "laterFiles", "expectFiles", "mountEdition")]
        rules += [re.search(rf"^  const {name} = .*$", html, re.M)[0] for name in ("siteFile", "engineId", "isSlow")]
        rules.append(re.search(r"^  const soon = .*?;$", html, re.S | re.M)[0])
        rules.append(re.search(r"^  const readList = .*?^  };$", html, re.S | re.M)[0])
        rules.append(re.search(r"^  const genuine = .*?^  };$", html, re.S | re.M)[0])
        cache = "const window = {};\n" + (ROOT / "web/assets.js").read_text(encoding="utf-8")
        page = """
        const assert = require('node:assert/strict');
        const nothing = () => {};
        const elements = {};
        const element = id => elements[id] ??= {classList: {add: nothing, remove: nothing}, style: {}, replaceChildren: nothing, focus: nothing};
        const document = {getElementById: element};
        const [bootOverlay, bootTitle, bootSub, bootBar, telemetryEl, canvas] =
          ['bootOverlay', 'bootTitle', 'bootSub', 'bootBar', 'telemetry', 'canvas'].map(element);
        let ready, waiting = false;
        bootOverlay.classList = {add: () => { ready = true; }, remove: () => { ready = false; }};
        Object.assign(window, {__lf2BgmStop: nothing, __lf2KateWeb: {getState: () => ({waitingForFiles: waiting}), isReady: () => ready}});
        const localStorage = {getItem: nothing, setItem: nothing};
        const EDITION_FAMILY = {ver1: 'kate'}, familyNames = {kate: 'Kate'}, BUILD_VER = '1';
        const [renderEditionChrome, setLoading, renderCombos, useMusicOf, selectMusic, renderCharacterMoves, restoreKeys, syncKeys, unlockAudio, showInterlink, showInterlinkInAddress, takeStock, showFaces] = Array(13).fill(nothing);
        const guestsFor = () => [], guestEditions = () => [], roster = () => [];
        let interlink = false;
        let mountingPromise, activeEdition, lastKateEdition, lastStatus, activeManifest, kateMusicActive, renewing, queue, steered, givenUp;
        let masterVolPct, engineStarted = false, loads = 0;
        const {assetName} = window, assets = window.createAssetCache({}), PORTRAIT = /^$/, gathering = new Set();
        let broken;
        const loadInEngine = () => { loads++; atLoad = [...written]; if (broken) throw broken; };
        let atLoad, atTitle, atStart, held, expected;
        const toasts = [], toast = text => toasts.push(text);
        const mountedNameByPath = new Map();
        const ensureFsDir = nothing;
        const written = [];
        const unlinked = [];
        // What the site does not have and others have given.
        let gone = [], lent = null;
        const forgotten = [];
        const brought = [], exchange = {
          isGone: async path => gone.includes(path), lend: of => lent, hasten: nothing, tidy: nothing,
          forget: async sets => { forgotten.push(...sets); },
          async bring(edition, path) {
            brought.push([edition, path]);
            if (path.endsWith('.bmp')) throw Object.assign(new Error('nobody'), {offline: true, lent: true});
            return new ArrayBuffer(1);
          },
        };
        let filesHere = 0;
        const network = {filesHere() { filesHere++; }};
        const Module = {
          FS: {writeFile: path => written.push(path), unlink: path => unlinked.push(path)},
          expectFiles(paths) { expected = paths; },
          setGuests: guests => guests,
          holdFrames(on) { held = on; if (!on) [atTitle, atStart] = [[...written], expected]; },
          assetLayers: () => ({late: ['sprite/1.bmp', 'sprite/2.bmp', 'sprite/3.bmp', 'bg/1.bmp'], early: ['sprite/1.bmp']}),
          battleAssets: (ids, arena, stage) => ({groups: stage === 0
            ? [{kind: 'wave', paths: ['sprite/3.bmp']}, {kind: 'jukebox', paths: ['data/m_1.wav']}]
            : [{kind: 'object', id: ids[0], paths: ['sprite/2.bmp']}]}),
        };
        let host = '', signature = '';
        let others = [];
        const manifest = () => ({files: Object.fromEntries([
          ...Array.from({length: 200}, (_, i) => [`data/${i}.dat`, `${i}`]), ...others,
        ].map(([path, name]) => [path, {url: `${host}cas/${name}${signature}`, size: 1}]))});

        // Every answer takes a moment. `answer` gives a status, or fails like a lost connection.
        let answer, asked;
        const wait = ms => new Promise(done => setImmediate(done, ms));
        const setTimeout = done => setImmediate(done);
        const fetch = async (url, {signal} = {}) => {
          asked.push(url);
          for (let i = 0; i < 3; i++) await wait();
          signal?.throwIfAborted();
          const status = answer(url);
          if (status === 'never') await new Promise((_, fail) => signal.addEventListener('abort', () => fail(signal.reason)));
          if (status === 'lost') throw new TypeError('Failed to fetch');
          const body = async value => { await wait(); if (status === 'cut') throw new TypeError('network error'); return value; };
          const headers = new Headers({'Content-Type': status === 'page' ? 'text/html; charset=utf-8' : 'application/json'});
          return {ok: !(status >= 400), status: Number(status) || 200, headers, json: () => body(manifest()), arrayBuffer: () => body(new ArrayBuffer(status === 'part' ? 0 : 1))};
        };
        const mount = async (rule, keep) => {
          [answer, asked, written.length, loads] = [rule, [], 0, 0];
          if (!keep) mountedNameByPath.clear();
          unlinked.length = 0;
          return mountEdition('ver1').then(() => true, () => false);
        };
        const again = '请检查网络，然后刷新页面重试。';
        """
        checks = """
        (async () => {
          for (const [status, reason] of [
            [404, '服务器没有提供游戏文件 data/20.dat（HTTP 404）。'],
            ['lost', '游戏文件 data/20.dat 下载失败。'],
            ['cut', '游戏文件 data/20.dat 下载失败。'],
            ['part', '游戏文件 data/20.dat 与资源清单不符。'],
          ]) {
            assert.equal(await mount(url => url === 'cas/20' ? status : 200), false);
            assert.deepEqual([bootTitle.textContent, bootSub.textContent, loads], ['资源挂载出错', reason + again, 0]);
            assert.equal(asked.filter(url => url === 'cas/20').length, 4);
            // The other downloads stop too: no more files, and nothing over the reason.
            const [files, requests] = [written.length, asked.length];
            assert.ok(files < 199);
            for (let i = 0; i < 100; i++) await wait();
            assert.deepEqual([written.length, asked.length, bootSub.textContent], [files, requests, reason + again]);
          }
          assert.equal(await mount(() => 'lost'), false);
          assert.equal(bootSub.textContent, '资源清单 manifests/ver1.json 下载失败。' + again);
          assert.equal(await mount(() => 404), false);
          assert.equal(bootSub.textContent, '服务器没有提供资源清单 manifests/ver1.json（HTTP 404）。' + again);
          assert.equal(await mount(() => 'page'), false); // Some sites answer like that instead of with an error.
          assert.equal(bootSub.textContent, '服务器没有提供资源清单 manifests/ver1.json。' + again);
          assert.equal(await mount(url => url.startsWith('cas/') ? 'lost' : 200), false);
          assert.match(bootSub.textContent, /^游戏文件 data\\/\\d+\\.dat 下载失败。/);

          // One bad answer is not the end.
          let bad = 3;
          assert.equal(await mount(url => url === 'cas/20' && bad-- > 0 ? 'cut' : 200), true);
          assert.deepEqual([written.length, loads], [200, 1]);

          // The same files somewhere else are the same files.
          host = 'https://files.example/';
          assert.equal(await mount(() => 200, true), true);
          assert.deepEqual([asked.length, written.length, loads], [1, 0, 1]);
          assert.equal(await mount(() => 200), true);
          assert.equal(asked.filter(url => url.startsWith(host)).length, 200);

          // Links that have expired are replaced, all of them by the same new manifest.
          for (const refusal of [403, 'lost']) {
            signature = '?until=1';
            assert.equal(await mount(url => {
              if (!url.startsWith('manifests/')) return url.endsWith('?until=1') ? refusal : 200;
              if (asked.length > 1) signature = '?until=2';
              return 200;
            }), true);
            assert.deepEqual([written.length, loads], [200, 1]);
            assert.ok(asked.filter(url => url.startsWith('manifests/')).length <= 3);
            assert.ok(asked.filter(url => url.endsWith('?until=1')).length <= 64);
          }
          host = signature = '';

          // The engine starts with the data alone, the title waits for its files, and the rest follows in the background.
          const all = async () => { for (let i = 0; i < 400 && queue.stats().here.files < queue.stats().total.files; i++) await wait(); };
          const name = path => path.replace(/\\W/g, '_');
          others = ['ui.bmp', 'replay.lfr', 'data/m_1.wav', 'bg/1.bmp', 'sprite/1.bmp', 'sprite/2.bmp', 'sprite/3.bmp', 'music.mid', 'words.txt'].map(path => [path, name(path)]);
          const title = ['/data/m_1.wav', '/sprite/1.bmp', '/ui.bmp'];
          assert.equal(await mount(() => 200), true);
          assert.equal(atLoad.length, 201);
          assert.ok(atLoad.every(path => /\\.(dat|txt)$/.test(path)));
          assert.deepEqual([atTitle.slice(201).sort(), held], [title, false]);
          assert.deepEqual(atStart, Object.keys(manifest().files)); // From now on, a match waits for its files.
          await all();
          assert.deepEqual(written.slice(204), ['/sprite/3.bmp', '/sprite/2.bmp', '/bg/1.bmp', '/replay.lfr']);
          assert.match(bootSub.textContent, /^正在下载标题画面 /);

          // Files of the edition before must not be taken for those of this one.
          others = others.map(([path, name]) => [path, path === 'sprite/2.bmp' ? 'other' : name]).filter(([path]) => path !== 'bg/1.bmp');
          assert.equal(await mount(() => 200, true), true);
          await all();
          assert.deepEqual([unlinked.sort(), written], [['/bg/1.bmp', '/sprite/2.bmp'], ['/sprite/2.bmp']]);

          // What fails behind the game does not stop it, and is told once.
          assert.equal(await mount(url => /sprite_3|other/.test(url) ? 404 : 200), true);
          for (let i = 0; i < 100; i++) await wait();
          assert.deepEqual([toasts, bootTitle.textContent, ready], [['部分游戏文件下载失败，稍后自动重试'], '正在启动游戏…', true]);

          // A match does without files that the server does not have, or does not hand out. While no server answers at
          // all, it waits.
          const without = () => { expectFiles(); return Object.keys(manifest().files).filter(path => !expected.includes(path)); };
          assert.deepEqual(without(), ['sprite/2.bmp', 'sprite/3.bmp']);
          for (const [status, manifests, lost] of [['part', 200, 1], ['lost', 200, 1], [500, 'lost', 1], ['lost', 500, 1], ['lost', 'lost', 0]]) {
            waiting = true;
            toasts.length = 0;
            assert.equal(await mount(url => /sprite_3/.test(url) ? status : ready && !url.startsWith('cas/') ? manifests : 200), true);
            let over = false;
            queue.gather(['sprite/3.bmp']).then(() => { over = true; });
            for (let i = 0; i < 400; i++) await wait();
            assert.deepEqual([without().length, over], [lost, !!lost], `${status} ${manifests}`);
            assert.deepEqual(toasts, [status === 'part' ? '部分游戏文件下载失败，稍后自动重试' : '对局需要的文件下载失败，正在重试，按 Esc 可以返回']);
          }
          answer = () => 200;
          await all();
          assert.deepEqual([without(), written.at(-1)], [[], '/sprite/3.bmp']);

          // Another edition does not wait for what is still on its way.
          assert.equal(await mount(url => /sprite_3|other/.test(url) ? 'never' : 200), true);
          assert.equal(await mount(() => 200), true);
          await all();
          assert.equal(written.length, 207);

          // An edition that another player has given starts without its pictures. They only come in a room.
          assert.equal(filesHere > 0, true);
          filesHere = toasts.length = 0;
          waiting = false;
          gone = ['manifests/ver1.json'];
          const given = (path, sha256) => [path, {url: 'cas/' + sha256, size: 1, sha256, borrowed: true}];
          lent = {paths: [], manifest: {borrowed: true, key: 'borrowed/ver1@7', files: Object.fromEntries([given('data/a.dat', 'a1'), given('ui.bmp', 'b2')])}};
          const keys = [], {begin} = assets;
          assets.begin = async (key, ...rest) => { keys.push(key); return begin(key, ...rest); };
          assert.equal(await mount(() => 200), true);
          for (let i = 0; i < 20; i++) await wait();
          assert.deepEqual([asked, written, ready], [[], ['/data/a.dat'], true]);
          assert.deepEqual([keys, brought[0], filesHere, toasts], [['borrowed/ver1@7'], ['ver1', 'data/a.dat'], 0, []]);

          // The engine may not be able to use what somebody has given. The same would happen every time.
          broken = new Error('unreachable');
          assert.equal(await mount(() => 200), false);
          assert.deepEqual(forgotten.splice(0), ['ver1']);
          [gone, lent] = [[], null];

          assert.equal(await mount(() => 200), false);
          assert.equal(bootSub.textContent, '游戏启动失败（unreachable）。请刷新页面重试。');
          assert.deepEqual(forgotten, []);
        })().catch(error => { console.error(error); process.exit(1); });
        """
        subprocess.run(["node"], input="\n".join([cache, page, *rules, checks]), encoding="utf-8", check=True, timeout=20)

    def test_files_of_the_fighters_and_the_match_come_first(self):
        html = (ROOT / "web/index.html").read_text(encoding="utf-8")
        steer = "\n".join(re.search(rf"^  {start}.*?^  }}$", html, re.S | re.M)[0]
                          for start in ("let givenUp = ", "const isSlow = ", r"function gatherBattle\("))
        opening = re.search(r"^window.isMusic = .*?^};$", (ROOT / "web/assets.js").read_text(encoding="utf-8"), re.S | re.M)[0]
        checks = """
        const assert = require('node:assert/strict');
        let calls, lost = [], missing = [];
        const activeManifest = {files: {f7: 0, bg: 0, w3: 0}};
        const queue = {
          lost: () => lost,
          gather: async (paths, progress) => { calls.push('gather ' + paths); return progress; },
          prefer: paths => calls.push('prefer ' + paths),
        };
        const Module = {
          battleAssets(ids, arena, stage, wave) {
            calls.push([ids, arena, stage, wave].join('/'));
            return {groups: [
              ...ids.map(id => ({kind: 'object', paths: ['f' + id]})),
              ...(arena < 0 ? [] : [{kind: 'arena', paths: ['bg']}]),
              ...(stage < 0 ? [] : [{kind: 'arena', paths: ['bg1']}, {kind: 'wave', stage, paths: ['w1', 'w2']}, {kind: 'arena', paths: ['bg2']}, {kind: 'wave', stage, paths: ['w3']}]),
              {kind: 'jukebox', paths: ['m']},
            ]};
          },
          expectFiles: paths => calls.push('expect ' + paths),
          wantedFiles: () => ({missing, next: [{kind: 'wave', paths: ['w3']}, {kind: 'arena', paths: ['bg2']}, {kind: 'jukebox', paths: ['m']}]}),
        };
        const steer = state => {
          calls = [];
          const st = {scene: 0, modeCursor: 0, activeBgId: 4, stageMode: false, stageId: 0, humanPlayers: [], fighters: [], armies: [], missingFiles: 0, ...state};
          steerLoading(st);
          return calls;
        };
        const player = charId => ({charId}), fighter = id => ({id});

        assert.deepEqual(steer({}), ['expect f7,bg,w3', '/-1/-1/0', 'prefer ']);
        // Choosing: the fighter under the cursor, and nothing for one drawn by lot.
        assert.deepEqual(steer({scene: 2, humanPlayers: [player(-1)]}), []);
        assert.deepEqual(steer({scene: 2, humanPlayers: [player(7)]}), ['7/4/-1/0', 'prefer f7,bg']);
        assert.deepEqual(steer({scene: 2, humanPlayers: [player(7)]}), []);
        assert.deepEqual(steer({scene: 2, humanPlayers: [player(7), player(9)]})[0], '7,9/4/-1/0');
        assert.deepEqual(steer({scene: 2, modeCursor: 1, humanPlayers: [player(7)]}), ['7/-1/0/0', 'prefer f7,bg1,w1,w2,bg2,w3']);
        assert.deepEqual(steer({scene: 7, armies: [{units: [{id: 30}, {id: 122}]}], humanPlayers: [player(7)]})[0], '7,30,122/4/-1/0');

        // Playing: the engine knows what holds the match up, and what comes next. Each file is asked for once.
        const stage = {scene: 3, stageMode: true, stageId: 12, fighters: [fighter(7), fighter(1), fighter(7)]};
        missing = ['f1', 'w1'];
        assert.deepEqual(steer({...stage, missingFiles: 2}), ['gather f1,w1', 'prefer w3,bg2']);
        missing = ['w1'];
        assert.deepEqual(steer({...stage, missingFiles: 1}), ['prefer w3,bg2']);
        missing = [];
        assert.deepEqual(steer({...stage, scene: 4}), []);
        assert.deepEqual(steer({...stage, scene: 4, stageId: 13}), ['prefer w3,bg2']);
        missing = ['w3'];
        assert.deepEqual(steer({...stage, stageId: 13, missingFiles: 1}), ['gather w3', 'prefer w3,bg2']);
        // The match does not wait for what cannot be had.
        lost = ['w3'];
        missing = [];
        assert.deepEqual(steer({...stage, stageId: 13}), ['expect f7,bg']);
        assert.deepEqual(steer({...stage, stageId: 13}), []);
        lost = [];
        assert.deepEqual(steer({...stage, stageId: 13}), ['expect f7,bg,w3']);

        // In a room, everybody gets what the match begins with. It will not wait.
        calls = [];
        gatherBattle([7, 1], -1, 12, 'progress').then(progress => {
          assert.deepEqual([calls, progress], [['7,1/-1/12/0', 'prefer f7,f1,bg1,w1,w2,bg2,w3', 'gather f7,f1,bg1,w1,w2'], 'progress']);
          // What the others have to give comes slowly: nobody begins without the whole chapter, and music comes last.
          for (const path of ['f7', 'w3', 'data/m_7.wav']) activeManifest.files[path] = {borrowed: 1};
          calls = [];
          return gatherBattle([7, 1, 8], -1, 12);
        }).then(() => {
          assert.deepEqual(calls.at(-1), 'gather f7,f1,f8,bg1,w1,w2,w3');
          assert.deepEqual(soon([{kind: 'object', paths: ['f7', 'data/m_7.wav', 'data/m_8.wav']}]), ['f7', 'data/m_8.wav']);
        }).catch(error => { console.error(error); process.exit(1); });
        """
        subprocess.run(["node"], input="\n".join(["const window = {};", opening, steer, checks]), encoding="utf-8", check=True, timeout=10)

    def test_quick_starts_do_what_they_say(self):
        html = (ROOT / "web/index.html").read_text(encoding="utf-8")
        rules = [re.search(rf"^  const {name} = .*?}};$", html, re.S | re.M)[0]
                 for name in ("EDITION_FAMILY", "editionActions", "familyNames", "guides")]
        rules.append(re.search(r"^  function renderEditionChrome\(.*?^  }$", html, re.S | re.M)[0])
        rules.append(re.search(r"^  function stageAt\(.*?^  }$", html, re.S | re.M)[0])
        checks = """
        const assert = require('node:assert/strict');
        const elements = new Map();
        const element = () => ({classList: {toggle() {}, remove() {}}, setAttribute() {}, dataset: {}});
        const document = {
          getElementById: id => elements.get(id) ?? elements.set(id, element()).get(id),
          querySelector: element,
          querySelectorAll: () => [],
        };
        const window = {__lf2KateWeb: {getState: () => ({fighters})}};
        const canvas = {focus() {}}, icon = () => '', unlockAudio = () => {}, engineStarted = true;
        let activeEdition, started, fighters;
        const start = (kind, ...choice) => {
          started = [activeEdition, kind, ...choice];
          fighters = [{slot: 0, id: choice[0]}];
        };
        const Module = {_lf2_web_quick_vs: start.bind(null, 'vs'), _lf2_web_quick_stage: start.bind(null, 'stage')};
        const mountEdition = async edition => { renderEditionChrome(activeEdition = edition); };
        const click = async (edition, id) => {
          await mountEdition(edition);
          await elements.get(id).onclick();
          return started;
        };

        // The edition that a button leads to, then the two fighters and the background, or the fighter and the stage.
        // Stage 1-1 is in the forest in ver1 and on the beach in ver2. In ver3 it is a small game. 34 is the sorcerer.
        const kate = (stage, boss) => ({
          ...stage,
          '凯特对战首领': [null, 'vs', 7, boss, 2],
          '巫师与冰人': [null, 'vs', 34, 8, 2],
          '隐藏关 5-7': ['ver2', 'stage', 7, 146],
        });
        const wanted = {
          vanilla: {
            '原版闯关第一关': [null, 'stage', 11, 0],
            '戴维斯对战冰火人': [null, 'vs', 11, 51, 2],
            '破甲路易斯对战邪鬼': [null, 'vs', 50, 52, 7],
          },
          ver1: kate({'森林第一关': [null, 'stage', 7, 0]}, 51),
          ver2: kate({'海滩第一关': [null, 'stage', 7, 0]}, 52),
          ver3: kate({'森林第一关': ['ver1', 'stage', 7, 0]}, 52),
          ntsd: {
            '疾风传第一关': [null, 'stage', 2, 0],
            '鸣人对战佐助': [null, 'vs', 2, 11, 14],
            '鼬对战佩恩': [null, 'vs', 9, 50, 5],
            '四尾鸣人对战咒印佐助': [null, 'vs', 52, 38, 14],
          },
        };
        (async () => {
          assert.deepEqual(Object.keys(EDITION_FAMILY).sort(), Object.keys(wanted).sort());
          for (const [edition, buttons] of Object.entries(wanted)) {
            await mountEdition(edition);
            const shown = [...elements.get('quickActionGroup').innerHTML.matchAll(/<button id="(\\w+)">(.*?)<\\/button>/g)];
            assert.deepEqual(shown.map(([, , label]) => label), Object.keys(buttons), edition);
            for (const [, id, label] of shown) {
              fighters = [];
              const [there, ...rest] = buttons[label];
              activeEdition = edition;
              assert.equal(stageAt(id), rest[0] === 'stage' ? there ?? edition : undefined, 'whether it is a stage, and of which edition');
              assert.deepEqual(await click(edition, id), [there ?? edition, ...rest], `${edition}: ${label}`);
            }
          }
          // Once the sorcerer plays, the same button gives the player the other one of the two.
          await mountEdition('ver1');
          fighters = [{slot: 0, id: 34}];
          assert.deepEqual(await click('ver1', 'qaSorcerer'), ['ver1', 'vs', 8, 1, 2]);
        })().catch(error => { console.error(error); process.exitCode = 1; });
        """
        subprocess.run(["node"], input="\n".join(rules) + checks, encoding="utf-8", check=True, timeout=10)

    def test_key_texts_follow_the_engine(self):
        html = (ROOT / "web/index.html").read_text(encoding="utf-8")
        names = "keyName|keyGroup|movementKeys|renderKeys|syncKeys|getPlayerKeySummary|commandKeys|escapeText"
        rules = re.findall(rf"^  function (?:{names})\(.*?^  }}$", html, re.S | re.M)
        self.assertEqual(len(rules), 8)
        rules.append(re.search(r"^  const KEY_NAMES = .*?^  };$", html, re.S | re.M)[0])
        rules += re.findall(r"^  (?:let player(?:Keys|Devices)|const (?:PAD_KEY_NAMES|padName)) = .*?;$", html, re.M)
        self.assertEqual(len(rules), 13)
        checks = """
        const assert = require('node:assert/strict');
        const elements = {keyGuide: {}, keyPresetSelect: {value: '0'}};
        const document = {getElementById: id => elements[id]};
        const EDITION_FAMILY = {}, activeEdition = 'ntsd', activeManifest = {characters: []}, search = {value: ''};
        const network = {localSlot: () => null};
        let redrawn = 0;
        function renderCombos() { redrawn++; }
        function renderCharacterMoves() { redrawn++; }
        const guide = () => elements.keyGuide.innerHTML.replace(/<kbd>(.*?)<\\/kbd>/g, '[$1]').replace(/<.*?>/g, '|');
        const wasd = [87, 83, 65, 68, 74, 75, 76];

        // The same preset loads different keys in each edition.
        const vanilla = [[104, 98, 100, 102, 101, 96, 107], [87, 88, 65, 68, 83, 9, 192],
          [38, 40, 37, 39, 13, 16, 17], [73, 188, 74, 76, 75, 32, 190]];
        syncKeys({p1Preset: 2, playerKeys: vanilla});
        assert.equal(elements.keyPresetSelect.value, 2);
        assert.equal(guide(), '|移动 小键盘 [8][4][2][6]||攻击 小键盘 [5]||跳跃 小键盘 [0]||防御 小键盘 [+]|');
        assert.deepEqual([0, 1, 2, 3, 4].map(getPlayerKeySummary), [
          '小键盘 8426 移动 ｜ 小键盘 5 攻 / 小键盘 0 跳 / 小键盘 + 防', 'WAXD 移动 ｜ S 攻 / Tab 跳 / ` 防',
          '↑←↓→ 移动 ｜ 回车 攻 / Shift 跳 / Ctrl 防', 'IJ,L 移动 ｜ K 攻 / 空格 跳 / . 防', '']);
        assert.equal(commandKeys('防 → 前 攻').replace(/<.*?>/g, ''), '小键盘 + → 小键盘 6 小键盘 5');
        assert.equal(redrawn, 2);

        // Nothing is redrawn until the keys change, for example on the controls screen.
        syncKeys({p1Preset: 2, playerKeys: vanilla.map(keys => [...keys])});
        assert.equal(redrawn, 2);
        syncKeys({p1Preset: 2, playerKeys: [wasd, ...vanilla.slice(1)]});
        assert.equal(redrawn, 4);
        assert.equal(guide(), '|移动 [W][A][S][D]||攻击 [J]||跳跃 [K]||防御 [L]|');
        syncKeys({p1Preset: 2, playerKeys: [[0, ...wasd.slice(1)], ...vanilla.slice(1)]});
        assert.equal(getPlayerKeySummary(0), '未设置 A S D 移动 ｜ J 攻 / K 跳 / L 防');

        // The buttons of a gamepad have the names that the controls screen has for them.
        const pad = [1012, 1013, 1014, 1015, 1002, 1000, 1005];
        const mixed = {p1Preset: 2, playerKeys: [pad, wasd], playerDevices: ['pad2', 'keyboard', 'keyboard', 'keyboard']};
        redrawn = 0;
        syncKeys(mixed);
        syncKeys(structuredClone(mixed));
        assert.equal(redrawn, 2);
        assert.equal(guide(), '|手柄 2||移动 [↑][←][↓][→]||攻击 [X]||跳跃 [A]||防御 [RB]|');
        assert.deepEqual([0, 1].map(getPlayerKeySummary), ['手柄 2：↑←↓→ 移动 ｜ X 攻 / A 跳 / RB 防', 'WASD 移动 ｜ J 攻 / K 跳 / L 防']);
        assert.equal(commandKeys('防 → 前 攻').replace(/<.*?>/g, ''), 'RB → → X');
        """
        subprocess.run(["node"], input="\n".join(rules) + checks, encoding="utf-8", check=True, timeout=10)

    def build_assets(self, *extra_args, env_override=None):
        env = {
            **os.environ,
            "LF2_RESOURCES": str(self.resources),
            "PYTHONUTF8": "1",
            "PYTHONIOENCODING": "utf-8",
        }
        if env_override:
            env.update(env_override)
        return subprocess.run(
            [sys.executable, self.root / "tools/build_assets.py", *extra_args],
            env=env,
            capture_output=True, encoding="utf-8", timeout=30,
        )

    def _populate_synthetic_editions(self, bmp: bytes, include_vanilla_ui: bool = True):
        ui = [self.resources / "ntsd-ui"]
        if include_vanilla_ui:
            ui.insert(0, self.resources / "vanilla-ui")
        ui.extend(self.resources / f"kate-ui/rsrc_ver{i}" for i in (1, 2, 3))
        for path in ui:
            path.mkdir(parents=True, exist_ok=True)
            (path / "TEST.bmp").write_bytes(bmp)
        games = ["vanilla", "ntsd"] + [f"kate/LF2_Kate_Ver{i}" for i in (1, 2, 3)]
        for name in games:
            data = self.resources / name / "data"
            data.mkdir(parents=True, exist_ok=True)
            (data / "data.txt").write_bytes(b"<object>\nid: 7 type: 0 file: DATA\\test.dat\n<object_end>")
            (data / "TEST.dat").write_bytes(
                b"<bmp_begin>\nname: Example\n<bmp_end>\n"
                b"<frame> 0 standing\n hit_Fa: 251\n<frame_end>\n"
                b"<frame> 251 ball\n mp: 120\n<frame_end>"
            )
            (data / "broken.wav").write_bytes(b"invalid")
            (data / "Thumbs.db").write_bytes(b"windows-thumb-cache")
            (self.resources / name / "bg/sys").mkdir(parents=True, exist_ok=True)
            (self.resources / name / "bg/sys/thumbs.db").write_bytes(b"windows-thumb-cache")
            (data / "tune.MID").write_bytes(b"MThd")
            (self.resources / name / "sprite/sys").mkdir(parents=True, exist_ok=True)
            for sheet in ("jack_b", "Jack_0_mirror", "mirror", "mirror2"):
                (self.resources / name / f"sprite/sys/{sheet}.bmp").write_bytes(bmp)

    def manifest(self, edition: str) -> dict:
        return json.loads((self.dist / f"manifests/{edition}.json").read_text(encoding="utf-8"))

    def unpack(self, entry: dict) -> bytes:
        """The bytes behind a manifest entry, checked against what the entry says about them."""
        blob = (self.dist / entry["url"]).read_bytes()
        self.assertEqual(len(blob), entry["compressedSize"])
        self.assertEqual(hashlib.sha256(blob).hexdigest(), entry["sha256"])
        self.assertEqual(entry["url"].endswith(".zst"), entry["codec"] != "raw")
        data = blob if entry["codec"] == "raw" else zstandard.ZstdDecompressor().decompress(blob)
        self.assertEqual(len(data), entry["size"])
        return data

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
        self._populate_synthetic_editions(bmp, include_vanilla_ui=True)
        result = self.build_assets()
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads((self.dist / "asset_report.json").read_text(encoding="utf-8"))
        self.assertEqual(report["stockUiSource"], "vanilla-ui")
        self.assertEqual(report["skippedGarbageCount"], 10)
        self.assertEqual(report["skippedMirrorsCount"], 5)
        manifests = self.dist / "manifests"
        self.assertEqual({p.stem for p in manifests.glob("*.json")}, set(EDITIONS))
        urls = set()
        for key in EDITIONS:
            manifest = json.loads((manifests / f"{key}.json").read_text(encoding="utf-8"))
            self.assertEqual(manifest["edition"], key)
            self.assertNotIn("data/broken.wav", manifest["files"])
            self.assertFalse([p for p in manifest["files"] if p.endswith((".db", ".mid"))])
            # Only copies of a sheet facing left are left out, not every name with "mirror" in it.
            sheets = {p for p in manifest["files"] if p.startswith("sprite/sys/")}
            self.assertEqual(sheets, {f"sprite/sys/{n}.bmp" for n in ("jack_b", "mirror", "mirror2")})
            entry = manifest["files"]["data/ui/test.bmp"]
            self.assertEqual(self.unpack(entry), bmp)
            hero = manifest["characters"][0]
            self.assertEqual(hero["name"], "Example")
            self.assertEqual(hero["moves"][0]["input"], "防+前+攻")
            if key.startswith("ver"):
                self.assertEqual(hero["nameZh"], "凯特")
                self.assertEqual(hero["moves"][0]["skill"], "雷电球")
            urls.add(entry["url"])
        self.assertEqual(len(urls), 1)

        # Re-derive from CAS alone. A missing input must not partially update other editions.
        before = {p: p.read_bytes() for p in manifests.glob("*.json")}
        cmd = [sys.executable, self.root / "tools/refresh_guides.py", self.dist]
        # A legacy Windows code page cannot represent the Chinese progress messages.
        legacy = {**os.environ, "PYTHONUTF8": "0", "PYTHONIOENCODING": "cp1252"}
        result = subprocess.run(cmd, env=legacy, capture_output=True, encoding="utf-8", check=True, timeout=30)
        self.assertEqual(result.stdout.count("已更新"), len(before))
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

    def test_pe_rt_bitmap_fallback(self):
        # 1x1 24bpp DIB (without 14-byte BM header) + 1x1 8bpp paletted DIB
        dib_24 = struct.pack("<IiiHHIIiiII", 40, 1, 1, 1, 24, 0, 4, 0, 0, 0, 0) + bytes((18, 52, 86, 0))
        expected_24 = struct.pack("<2sIHHI", b"BM", 14 + len(dib_24), 0, 0, 54) + dib_24

        pal_8 = bytes((0, 0, 0, 0, 90, 140, 220, 0))
        dib_8 = struct.pack("<IiiHHIIiiII", 40, 1, 1, 1, 8, 0, 4, 0, 0, 2, 0) + pal_8 + bytes((1, 0, 0, 0))

        self._populate_synthetic_editions(expected_24, include_vanilla_ui=False)
        pe_bytes = _build_synthetic_pe_with_bitmaps([("TEST", dib_24), ("MENU_CLIP", dib_8)])
        # Verify case-insensitive lookup of LF2.EXE when resources/vanilla-ui is absent.
        (self.resources / "vanilla/LF2.EXE").write_bytes(pe_bytes)

        result = self.build_assets()
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads((self.dist / "asset_report.json").read_text(encoding="utf-8"))
        self.assertEqual(report["stockUiSource"], "pe:LF2.EXE")

        vanilla = json.loads((self.dist / "manifests/vanilla.json").read_text(encoding="utf-8"))
        self.assertIn("data/ui/test.bmp", vanilla["files"])
        self.assertIn("data/ui/menu_clip.bmp", vanilla["files"])
        extracted_24 = self.unpack(vanilla["files"]["data/ui/test.bmp"])
        self.assertEqual(extracted_24, expected_24)
        extracted_8 = self.unpack(vanilla["files"]["data/ui/menu_clip.bmp"])
        self.assertTrue(extracted_8.startswith(b"BM"))
        self.assertEqual(struct.unpack_from("<H", extracted_8, 28)[0], 8)
        self.assertEqual(extracted_8[54 + 4:54 + 8], bytes((90, 140, 220, 0)))

    def test_sounds_are_packed_the_way_the_engine_unpacks_them(self):
        encode = import_tool("build_assets").delta_pcm_encode
        # The channels of a stereo sound are one sequence, and differences wrap around.
        stereo = wav_file(struct.pack("<4h", 100, -100, 32767, -32768), 2, 16)
        self.assertEqual(encode(stereo), b"DP1\0" + stereo[:44] + struct.pack("<4h", 100, -200, -32669, 1))
        # A chunk before the samples, an odd byte after them and unsigned samples.
        extra = struct.pack("<4sI", b"LIST", 3) + b"abc\0"
        mono = wav_file(bytes((10, 0, 255)), 1, 8, extra) + b"\0"
        self.assertEqual(encode(mono), b"DP1\0" + mono[:-4] + bytes((10, 246, 255)) + b"\0")
        # What the engine leaves alone must stay as it is, without the mark.
        for odd in (b"RIFF", wav_file(bytes(6), 1, 24), stereo[:36]):
            self.assertEqual(encode(odd), odd)

    def test_compression(self):
        # An 8 by 8 picture, big enough to become smaller.
        bmp = struct.pack("<2sIHHI", b"BM", 54 + 192, 0, 0, 54)
        bmp += struct.pack("<IiiHHIIiiII", 40, 8, 8, 1, 24, 0, 192, 0, 0, 0, 0) + bytes((18, 52, 86)) * 64
        self._populate_synthetic_editions(bmp)
        game = self.resources / "vanilla"
        wav = wav_file(struct.pack("<200h", *range(0, 20000, 100)), 1, 16)
        text = b"name: Example\n" * 20
        # The engine would decrypt this text once more, because it does not look like text.
        strange = bytes(range(128, 256)) * 4
        control = b"1 38 40 37 39 13 16 17\n" * 10
        (game / "data/hit.wav").write_bytes(wav)
        (game / "data/plain.dat").write_bytes(text)
        (game / "data/secret.dat").write_bytes(encrypt_dat(text))
        (game / "data/strange.dat").write_bytes(encrypt_dat(strange))
        (game / "data/control.txt").write_bytes(control)
        (game / "data/match.lfr").write_bytes(b"recording")
        (game / "sprite/sys/davis_f.bmp").write_bytes(bmp)

        result = self.build_assets()
        self.assertEqual(result.returncode, 0, result.stderr)
        manifest = self.manifest("vanilla")
        files = manifest["files"]
        delta = import_tool("build_assets").delta_pcm_encode
        for path, codec, content in (
            ("sprite/sys/mirror.bmp", "zstd-bmp", bmp),
            ("data/hit.wav", "dpcm-zstd-wav", delta(wav)),
            ("data/plain.dat", "plain-zstd-dat", text),
            ("data/secret.dat", "plain-zstd-dat", text),
            ("data/strange.dat", "plain-zstd-dat", encrypt_dat(strange)),
            # The engine reads the first as it is, and the page shows the last one itself.
            ("data/control.txt", "raw", control),
            ("data/match.lfr", "raw", b"recording"),
            ("sprite/sys/davis_f.bmp", "raw", bmp),
        ):
            with self.subTest(path):
                self.assertEqual(files[path]["codec"], codec)
                self.assertEqual(self.unpack(files[path]), content)
        self.assertLess(files["sprite/sys/mirror.bmp"]["compressedSize"], len(bmp))
        self.assertEqual(manifest["compression"], "zstd")
        self.assertEqual(manifest["totalBytes"], sum(f["size"] for f in files.values()))
        self.assertEqual(manifest["compressedBytes"], sum(f["compressedSize"] for f in files.values()))
        # The page only accepts such an address for a portrait.
        self.assertRegex(files["sprite/sys/davis_f.bmp"]["url"], r"^cas/[a-f0-9]+\.bmp$")
        packed = {path: Path(f["url"]).name for path, f in files.items()}

        # The name starts with the hash of the content before packing, in every kind of build.
        result = self.build_assets("--compress", "none")
        self.assertEqual(result.returncode, 0, result.stderr)
        manifest = self.manifest("vanilla")
        self.assertEqual(manifest["compression"], "none")
        for path, entry in manifest["files"].items():
            self.assertEqual(entry["codec"], "raw")
            self.assertEqual(Path(entry["url"]).stem, re.split("[-.]", packed[path])[0])
            self.unpack(entry)
        self.assertEqual(self.unpack(manifest["files"]["data/hit.wav"]), wav)
        self.assertEqual({p.name for p in (self.dist / "cas").iterdir()}, {
            Path(entry["url"]).name for edition in EDITIONS for entry in self.manifest(edition)["files"].values()
        })

    def packed_files(self) -> dict[str, bytes]:
        """Everything a build writes, except for its report."""
        return {
            path.relative_to(self.dist).as_posix(): path.read_bytes()
            for path in self.dist.rglob("*") if path.is_file() and path.name != "asset_report.json"
        }

    def test_packing_a_dist_again_equals_packing_the_original_files(self):
        # A picture whose rows run downwards, which the first build has to turn around.
        rows = b"".join(bytes((shade, 52, 86)) * 8 for shade in range(0, 240, 30))
        bmp = struct.pack("<2sIHHI", b"BM", 54 + len(rows), 0, 0, 54)
        bmp += struct.pack("<IiiHHIIiiII", 40, 8, -8, 1, 24, 0, len(rows), 0, 0, 0, 0) + rows
        self._populate_synthetic_editions(bmp)
        text = b"name: Example\n" * 20
        for name in ("vanilla", "ntsd", "kate/LF2_Kate_Ver3"):
            game = self.resources / name
            (game / "data/hit.wav").write_bytes(wav_file(struct.pack("<200h", *range(0, 20000, 100)), 2, 16))
            (game / "data/058.wav").write_bytes(b"MZ not a sound")
            (game / "data/secret.dat").write_bytes(encrypt_dat(text))
            (game / "data/strange.dat").write_bytes(encrypt_dat(bytes(range(128, 256)) * 4))
            (game / "data/control.txt").write_bytes(b"1 38 40 37 39 13 16 17\n")
            (game / "data/match.lfr").write_bytes(b"recording")
            (game / "data/readme").write_bytes(b"no extension")
            (game / "sprite/sys/davis_f.bmp").write_bytes(bmp)
            (game / "bgm").mkdir()
            (game / "bgm/Main.wma").write_bytes(b"not decoded, because the MP3 is newer")
            track = self.dist / "bgm" / name.partition("/")[0] / "main.mp3"
            track.parent.mkdir(parents=True)
            track.write_bytes(name.encode())

        def build(*args):
            result = self.build_assets(*args)
            self.assertEqual(result.returncode, 0, result.stderr)
            return self.packed_files()

        packed = build()
        self.assertTrue(any(name.endswith(".zst") for name in packed))
        self.assertIn("bgm/kate/main.mp3", packed)
        plain = build("--compress", "none")
        source = self.root / "old"
        self.dist.rename(source)
        self.assertEqual(build("--from-dist", str(source)), packed)
        shutil.rmtree(self.dist)
        self.assertEqual(build("--from-dist", str(source), "--compress", "none"), plain)
        shutil.rmtree(self.dist)

        # Older builds only noted the address and size of a file, and packed some garbage.
        for path in (source / "manifests").iterdir():
            manifest = json.loads(path.read_text(encoding="utf-8"))
            files = {name: {"url": f["url"], "size": f["size"]} for name, f in manifest["files"].items()}
            name = hashlib.sha256(b"garbage").hexdigest()[:20]
            for garbage in ("bg/sys/thumbs.db", "data/tune.mid"):
                blob = source / f"cas/{name}{Path(garbage).suffix}"
                blob.write_bytes(b"garbage")
                files[garbage] = {"url": f"cas/{blob.name}", "size": 7}
            for later in ("compression", "compressedBytes"):
                del manifest[later]
            path.write_text(json.dumps({**manifest, "files": files}), encoding="utf-8")
        before = {path: path.read_bytes() for path in source.rglob("*") if path.is_file()}
        self.assertEqual(build("--from-dist", str(source)), packed)
        self.assertEqual({path: path.read_bytes() for path in source.rglob("*") if path.is_file()}, before)

    def test_pictures_are_replaced_by_the_ones_kept_beside_the_resources(self):
        def picture(*colour):
            head = struct.pack("<2sIHHIIiiHHIIiiII", b"BM", 54 + 192, 0, 0, 54, 40, 8, 8, 1, 24, 0, 192, 0, 0, 0, 0)
            return head + bytes(colour) * 64

        old, new, sheet = picture(18, 52, 86), picture(200, 100, 50), picture(1, 2, 3)
        self._populate_synthetic_editions(old)
        for name in ("vanilla", "ntsd"):
            (self.resources / name / "sprite/sys/davis_f.bmp").write_bytes(old)
        overrides = self.resources / "overrides/ntsd"
        (overrides / "Sprite/SYS").mkdir(parents=True)
        (overrides / "Sprite/SYS/Davis_F.bmp").write_bytes(new)
        (overrides / "sprite/sys/mirror.bmp").write_bytes(sheet)
        # Notes may lie beside the pictures, and what an operating system leaves behind.
        (overrides / "SOURCES.md").write_text("where the pictures come from", encoding="utf-8")
        (overrides / "sprite/sys/Thumbs.db").write_bytes(b"cache")

        def build(*args):
            result = self.build_assets(*args)
            self.assertEqual(result.returncode, 0, result.stderr)
            return self.packed_files()

        def check(mode):
            ntsd, vanilla = self.manifest("ntsd")["files"], self.manifest("vanilla")["files"]
            # Packed like the picture it replaces: the page shows a face itself.
            self.assertEqual(ntsd["sprite/sys/davis_f.bmp"]["codec"], "raw")
            self.assertRegex(ntsd["sprite/sys/davis_f.bmp"]["url"], r"^cas/[a-f0-9]+\.bmp$")
            self.assertEqual(ntsd["sprite/sys/mirror.bmp"]["codec"], "raw" if mode == "none" else "zstd-bmp")
            self.assertEqual(self.unpack(ntsd["sprite/sys/davis_f.bmp"]), new)
            self.assertEqual(self.unpack(ntsd["sprite/sys/mirror.bmp"]), sheet)
            self.assertEqual(self.unpack(ntsd["sprite/sys/mirror2.bmp"]), old)
            self.assertNotIn("sources.md", ntsd)
            # Only that edition.
            self.assertEqual(self.unpack(vanilla["sprite/sys/davis_f.bmp"]), old)
            self.assertEqual(self.unpack(vanilla["sprite/sys/mirror.bmp"]), old)
            manifest = self.manifest("ntsd")
            self.assertEqual(manifest["totalBytes"], sum(f["size"] for f in ntsd.values()))
            self.assertEqual(manifest["compressedBytes"], sum(f["compressedSize"] for f in ntsd.values()))
            report = json.loads((self.dist / "asset_report.json").read_text(encoding="utf-8"))
            self.assertEqual(report["overriddenFiles"], {"ntsd": 2})
            # Nothing is left over, and nothing that is named is missing.
            self.assertEqual({path.name for path in (self.dist / "cas").iterdir()}, {
                Path(f["url"]).name for edition in EDITIONS for f in self.manifest(edition)["files"].values()
            })

        # From the original files, from an uncompressed build, and in the build that is there:
        # the result is the same.
        for mode in ("zstd", "none"):
            with self.subTest(mode):
                shutil.rmtree(self.dist, ignore_errors=True)
                packed = build("--compress", mode)
                check(mode)

                shutil.move(overrides, self.root / "aside")
                without = build("--compress", mode)
                self.assertNotEqual(without, packed)
                report = json.loads((self.dist / "asset_report.json").read_text(encoding="utf-8"))
                self.assertEqual(report["overriddenFiles"], {})
                shutil.move(self.root / "aside", overrides)
                self.assertEqual(build("--overrides-only"), packed)
                check(mode)
                # Doing it again changes nothing.
                self.assertEqual(build("--overrides-only"), packed)

        shutil.move(overrides, self.root / "aside")
        build("--compress", "none")
        source = self.root / "old"
        self.dist.rename(source)
        shutil.move(self.root / "aside", overrides)
        build("--from-dist", str(source), "--compress", "zstd")
        check("zstd")

    def test_pictures_that_cannot_be_replaced_are_refused(self):
        bmp = struct.pack("<2sIHHIIiiHHIIiiII", b"BM", 58, 0, 0, 54, 40, 1, 1, 1, 24, 0, 4, 0, 0, 0, 0)
        bmp += bytes((18, 52, 86, 0))
        self._populate_synthetic_editions(bmp)
        self.assertEqual(self.build_assets().returncode, 0)
        overrides = self.resources / "overrides/ntsd/sprite/sys"

        def refused(*args) -> str:
            before = self.packed_files()
            result = self.build_assets(*args)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(self.packed_files(), before)
            return result.stderr

        # Nothing to replace with.
        self.assertIn("没有可以替换的贴图", refused("--overrides-only"))
        overrides.mkdir(parents=True)
        (overrides.parent.parent / "data").mkdir()
        # Data would change how a match goes, so it is not even looked at.
        (overrides.parent.parent / "data/test.dat").write_bytes(b"other rules")
        self.assertIn("没有可以替换的贴图", refused("--overrides-only"))
        # A path that the edition does not have, most likely misspelled.
        (overrides / "miror.bmp").write_bytes(bmp)
        self.assertIn("sprite/sys/miror.bmp", refused("--overrides-only"))
        (overrides / "miror.bmp").unlink()
        (overrides / "mirror.bmp").write_bytes(b"\x89PNG not a bitmap")
        self.assertIn("不是 BMP 位图", refused("--overrides-only"))
        (overrides / "mirror.bmp").write_bytes(bmp)
        result = self.build_assets("--overrides-only", "--from-dist", str(self.root / "old"))
        self.assertNotEqual(result.returncode, 0)
        shutil.rmtree(self.dist / "manifests")
        result = self.build_assets("--overrides-only")
        self.assertIn("缺少清单", result.stderr)

    def test_an_unsuitable_dist_is_not_packed_again(self):
        bmp = struct.pack("<2sIHHIIiiHHIIiiII", b"BM", 58, 0, 0, 54, 40, 1, 1, 1, 24, 0, 4, 0, 0, 0, 0)
        self._populate_synthetic_editions(bmp + bytes((18, 52, 86, 0)))
        source = self.root / "old"

        def refused(folder: Path) -> str:
            before = self.packed_files()
            result = self.build_assets("--from-dist", str(folder))
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(self.packed_files(), before)
            return result.stderr

        self.assertIn("缺少清单", refused(source))
        self.assertEqual(self.build_assets().returncode, 0)
        self.assertIn("移到别处", refused(self.dist))
        self.dist.rename(source)
        self.assertIn("已经压缩过", refused(source))
        self.assertEqual(self.build_assets("--compress", "none").returncode, 0)
        shutil.rmtree(source)
        self.dist.rename(source)
        blob = source / json.loads((source / "manifests/ntsd.json").read_text(encoding="utf-8"))[
            "files"]["data/test.dat"]["url"]
        blob.write_bytes(b"damaged")
        self.assertIn("已损坏", refused(source))
        blob.unlink()
        self.assertIn("缺少资源", refused(source))

    def test_compression_is_never_left_out_silently(self):
        self._populate_synthetic_editions(b"BM")
        old = self.dist / "cas/previous.bin"
        old.parent.mkdir(parents=True)
        old.write_bytes(b"keep")
        blocker = self.root / "no_zstd"
        blocker.mkdir()
        (blocker / "zstandard.py").write_text("raise ImportError('blocked for test')\n", encoding="utf-8")
        without = {"PYTHONPATH": str(blocker)}
        result = self.build_assets(env_override=without)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("requirements.txt", result.stderr)
        self.assertIn("--compress none", result.stderr)
        result = self.build_assets(env_override={"LF2_ASSET_COMPRESS": "zst"})
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("'zst'", result.stderr)
        self.assertEqual(old.read_bytes(), b"keep")
        self.assertFalse((self.dist / "manifests").exists())
        result = self.build_assets("--compress", "none", env_override=without)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.manifest("ver1")["compression"], "none")

    def test_server_binds_loopback_without_name_lookup(self):
        sys.path.insert(0, str(ROOT / "tools"))
        try:
            import server
        finally:
            sys.path.pop(0)
        with patch("socket.getfqdn", side_effect=AssertionError("reverse lookup")):
            with server.ThreadingHTTPServer(("127.0.0.1", 0), server.Handler) as httpd:
                self.assertEqual(httpd.server_address, ("127.0.0.1", httpd.server_port))
                self.assertNotEqual(httpd.server_port, 0)

    def test_local_server(self):
        (self.dist / "cas").mkdir(parents=True)
        (self.dist / "index.html").write_bytes(b"index")
        (self.dist / "test.wasm").write_bytes(b"wasm")
        (self.dist / "cas/test.bmp").write_bytes(b"image")
        local = build_opener(ProxyHandler({}))
        with subprocess.Popen(
            [sys.executable, self.root / "tools/server.py", "0"],
            stdout=subprocess.PIPE, encoding="utf-8",
        ) as server:
            try:
                url = server.stdout.readline().strip().split()[-1]
                self.assertTrue(url.startswith("http://127.0.0.1:"))
                with local.open(url, timeout=5) as response:
                    self.assertEqual(response.read(), b"index")
                    self.assertEqual(response.headers["Cache-Control"], "no-cache")
                    first = {"If-None-Match": response.headers["ETag"]}
                with local.open(url + "test.wasm", timeout=5) as response:
                    self.assertEqual(response.headers["Content-Type"], "application/wasm")
                with local.open(url + "cas/test.bmp", timeout=5) as response:
                    self.assertIn("immutable", response.headers["Cache-Control"])

                def answer(path, headers={}):
                    try:
                        with local.open(Request(url + path, headers=headers), timeout=5) as response:
                            return response.status, response.read(), response.headers
                    except HTTPError as error:
                        with error:
                            return error.code, error.read(), error.headers

                # A program file is only sent again after it has changed, even to one that is older.
                self.assertEqual(answer("", first)[:2], (304, b""))
                (self.dist / "index.html").write_bytes(b"other")
                os.utime(self.dist / "index.html", (1, 1))
                self.assertEqual(answer("", first)[:2], (200, b"other"))
                # A missing file may be there after the next build.
                status, _, headers = answer("cas/missing.bmp")
                self.assertEqual((status, headers["Cache-Control"], headers["ETag"]), (404, "no-store", None))
                self.assertEqual(answer("", first)[0], 200)
            finally:
                server.terminate()
