#!/usr/bin/env python3
"""Pure-Rust cross-platform build orchestrator for LF2 Web (Wasm, Headless QA, and 64-bit Desktop)."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time

from build_icons import IconError, load, write_web
from console import use_utf8_output

ROOT = Path(__file__).resolve().parents[1]
WASM_TARGET = "wasm32-unknown-unknown"
WASM_LIB = "lf2_wasm.wasm"
# QA 版另用一个继承 release 的 profile。两版输出目录不同，交替构建时不会互相触发全量 LTO。
WASM_QA_PROFILE = "wasm-qa"
DESKTOP_PROFILE = "desktop"
# 原样复制进 dist/ 的网页文件。加载器另外改名为 lf2_kate.js。
WEB_FILES = ("index.html", "app.webmanifest", "assets.js", "share.js", "direct.js", "online.js", "gamepads.js")
WASM_OPT_FLAGS = [
    "-Oz",
    "--enable-bulk-memory",
    "--enable-sign-ext",
    "--enable-mutable-globals",
    "--enable-nontrapping-float-to-int",
]
# 决定产物内容的文件，有未提交的改动时会记进 target/builds.json。
SOURCES = ["Cargo.toml", "Cargo.lock", ".cargo", "rust-toolchain.toml", "crates", "web", "tools/build_engine.py"]

QA_CJS_TEMPLATE = r"""'use strict';
// Auto-generated pure-Rust headless & visual QA Wasm loader (CommonJS).
const fs = require('node:fs');
const path = require('node:path');

const enc = new TextEncoder();
const dec = new TextDecoder('utf-8');
const compiledCache = new Map();

function normalizePath(p) {
  let s = String(p || '').replace(/\\/g, '/').replace(/\/+/g, '/');
  if (!s.startsWith('/')) s = '/' + s;
  if (s.length > 1 && s.endsWith('/')) s = s.slice(0, -1);
  return s;
}

function fsError(code, errno, p) {
  const err = new Error(`${code}: ${p}`);
  err.code = code;
  err.errno = errno;
  return err;
}

async function createModule(opts = {}) {
  const wasmPath = opts.wasmPath || path.join(__dirname, 'qa.wasm');
  let compiled;
  if (opts.wasmBinary) {
    compiled = await WebAssembly.compile(opts.wasmBinary);
  } else {
    compiled = compiledCache.get(wasmPath);
    if (!compiled) {
      compiled = await WebAssembly.compile(fs.readFileSync(wasmPath));
      compiledCache.set(wasmPath, compiled);
    }
  }

  let ex = null;
  // Always create a fresh Uint8Array view after any Wasm call (memory.grow safety).
  const memU8 = () => new Uint8Array(ex.memory.buffer);
  const readSlice = (ptr, len) => (ex && len ? dec.decode(memU8().subarray(ptr >>> 0, (ptr >>> 0) + (len >>> 0))) : '');

  const importObject = {
    env: {
      js_bgm_play(ptr, len, vol, loop_) {
        globalThis.window?.__lf2BgmPlay?.(readSlice(ptr, len), vol, Boolean(loop_));
      },
      js_bgm_stop() { globalThis.window?.__lf2BgmStop?.(); },
      js_bgm_pause(paused) { globalThis.window?.__lf2BgmPause?.(Boolean(paused)); },
      js_bgm_volume(vol) { globalThis.window?.__lf2BgmVolume?.(vol); },
      js_show_kate_modal() { globalThis.window?.__lf2ShowKateModal?.(); },
      js_open_online() { globalThis.window?.__lf2OpenOnline?.(); },
      js_toggle_fullscreen() {},
      js_controls_saved() { return 1; },
      js_now_ms() { return performance.now(); },
      js_log(_level, _ptr, _len) {},
    },
  };

  const instance = await WebAssembly.instantiate(compiled, importObject);
  ex = instance.exports;

  function withTempBytes(bytes, fn) {
    const len = bytes.length;
    const ptr = len ? ex.lf2_vfs_alloc(len) : 0;
    if (len) {
      if (!ptr) throw new Error(`lf2_vfs_alloc(${len}) failed`);
      memU8().set(bytes, ptr);
    }
    try {
      return fn(ptr, len);
    } finally {
      if (len) ex.lf2_vfs_free(ptr, len);
    }
  }

  const FS = {
    mkdir(p) {
      const norm = normalizePath(p);
      const rc = withTempBytes(enc.encode(norm), (pp, pn) => ex.lf2_vfs_mkdir(pp, pn));
      if (rc === -17) throw fsError('EEXIST', 20, norm);
    },
    mkdirTree(p) {
      const parts = normalizePath(p).split('/');
      let cur = '';
      for (const part of parts) {
        if (!part) continue;
        cur += '/' + part;
        try { FS.mkdir(cur); } catch (err) { if (err?.code !== 'EEXIST') throw err; }
      }
    },
    writeFile(p, data) {
      const norm = normalizePath(p);
      const bytes = typeof data === 'string'
        ? enc.encode(data)
        : (data instanceof Uint8Array ? data : new Uint8Array(data));
      const rc = withTempBytes(enc.encode(norm), (pp, pn) =>
        withTempBytes(bytes, (dp, dn) => ex.lf2_vfs_write(pp, pn, dp, dn))
      );
      if (rc < 0) throw fsError('EIO', 29, norm);
    },
    readFile(p) {
      const norm = normalizePath(p);
      return withTempBytes(enc.encode(norm), (pp, pn) => {
        const len = ex.lf2_vfs_read_len(pp, pn);
        if (len < 0) throw fsError('ENOENT', 44, norm);
        if (len === 0) return new Uint8Array(0);
        const ptr = ex.lf2_vfs_read_ptr(pp, pn);
        if (!ptr) throw fsError('ENOENT', 44, norm);
        return memU8().slice(ptr, ptr + len);
      });
    },
    unlink(p) {
      const norm = normalizePath(p);
      const rc = withTempBytes(enc.encode(norm), (pp, pn) => ex.lf2_vfs_unlink(pp, pn));
      if (rc !== 0) throw fsError('ENOENT', 44, norm);
    },
  };

  function UTF8ToString(ptr) {
    if (!ptr) return '';
    const u8 = memU8();
    let end = ptr >>> 0;
    while (end < u8.length && u8[end] !== 0) end++;
    return dec.decode(u8.subarray(ptr >>> 0, end));
  }

  const Module = {
    asm: ex,
    memory: ex.memory,
    FS,
    UTF8ToString,
    ccall(name, returnType, argTypes = [], args = []) {
      const fn = ex[name] || Module['_' + name];
      if (typeof fn !== 'function') throw new Error(`Missing QA Wasm export: ${name}`);
      const temps = [];
      const callArgs = [];
      try {
        for (let i = 0; i < args.length; i++) {
          const t = argTypes[i] || 'number';
          const v = args[i];
          if (t === 'string') {
            const encoded = enc.encode(String(v ?? ''));
            const n = encoded.length + 1;
            const ptr = ex.lf2_vfs_alloc(n);
            if (!ptr) throw new Error('lf2_vfs_alloc failed for string argument');
            const view = memU8();
            view.set(encoded, ptr);
            view[ptr + encoded.length] = 0;
            temps.push([ptr, n]);
            callArgs.push(ptr);
          } else if (t === 'array') {
            const arr = v instanceof Uint8Array ? v : new Uint8Array(v || []);
            const ptr = arr.length ? ex.lf2_vfs_alloc(arr.length) : 0;
            if (arr.length) {
              memU8().set(arr, ptr);
              temps.push([ptr, arr.length]);
            }
            callArgs.push(ptr);
          } else if (t === 'boolean') {
            callArgs.push(v ? 1 : 0);
          } else {
            callArgs.push(v == null ? 0 : Number(v));
          }
        }
        const ret = fn(...callArgs);
        if (returnType === 'string') return UTF8ToString(ret);
        if (returnType === 'boolean') return Boolean(ret);
        if (returnType === 'number') return ret;
        return undefined;
      } finally {
        for (let j = temps.length - 1; j >= 0; j--) {
          ex.lf2_vfs_free(temps[j][0], temps[j][1]);
        }
      }
    },
    cwrap(name, returnType, argTypes = []) {
      return (...args) => Module.ccall(name, returnType, argTypes, args);
    },
  };

  for (const [k, v] of Object.entries(ex)) {
    if (typeof v !== 'function') continue;
    if (k === 'lf2_web_online_begin') {
      Module._lf2_web_online_begin = (mode, map, diff, seed, local, s0, s1, s2, s3, s4, s5, s6, s7) =>
        v(mode | 0, map | 0, diff | 0, seed >>> 0, local | 0,
          s0 >>> 0, s1 >>> 0, s2 >>> 0, s3 >>> 0, s4 >>> 0, s5 >>> 0, s6 >>> 0, s7 >>> 0);
    } else {
      Module['_' + k] = v;
    }
  }
  return Module;
}

createModule.createModule = createModule;
module.exports = createModule;
"""

QA_SKILLS_CJS_TEMPLATE = """'use strict';
module.exports = require('./qa.cjs');
"""


def run_cmd(cmd: list[str], cwd: Path = ROOT):
    print("+", " ".join(str(c) for c in cmd), flush=True)
    # 产物从 ROOT/target 取。用户把 CARGO_TARGET_DIR 设到别处时，那里只有上一次的旧文件。
    env = {**os.environ, "CARGO_TARGET_DIR": str(ROOT / "target")}
    subprocess.run(cmd, cwd=str(cwd), env=env, check=True)


def ensure_cargo():
    cargo = shutil.which("cargo")
    if not cargo:
        sys.exit("找不到 cargo，请先安装 Rust 工具链并添加 wasm32-unknown-unknown 目标。")
    return cargo


def profile_args(release_profile: str, release: bool) -> list[str]:
    return ["--profile", release_profile] if release else []


def profile_dir(release_profile: str, release: bool) -> str:
    return release_profile if release else "debug"


def optimize_wasm(wasm_path: Path) -> str:
    """Run wasm-opt in place when it is installed and describe what happened."""
    wasm_opt = shutil.which("wasm-opt")
    if not wasm_opt:
        print(
            f"[WARN] PATH 中找不到 wasm-opt，{wasm_path.name} 未经优化，体积和速度都不是发布水平。"
            "请安装 Binaryen 后重新构建。",
            flush=True,
        )
        return "未经 wasm-opt 优化（找不到 wasm-opt）"
    before = wasm_path.stat().st_size
    tmp_out = wasm_path.with_suffix(".opt.wasm")
    run_cmd([wasm_opt, *WASM_OPT_FLAGS, str(wasm_path), "-o", str(tmp_out)])
    tmp_out.replace(wasm_path)
    return f"已执行 wasm-opt {WASM_OPT_FLAGS[0]}，优化前 {before / 1024:.1f} KB"


def describe_wasm(wasm_path: Path, optimization: str) -> str:
    data = wasm_path.read_bytes()
    packed = len(gzip.compress(data, compresslevel=9))
    return f"{len(data) / 1024:.1f} KB，gzip 后 {packed / 1024:.1f} KB，{optimization}"


def git_output(*args) -> str:
    """The output of a git command in this checkout, empty if it fails or there is no git."""
    try:
        result = subprocess.run(["git", "-C", str(ROOT), *args], capture_output=True, encoding="utf-8", errors="replace")
    except OSError:
        return ""
    return result.stdout.strip() if result.returncode == 0 else ""


def describe_source() -> dict:
    """The commit that is checked out, where it leaves main, and whether the sources differ from it."""
    commit = git_output("rev-parse", "HEAD")
    return {
        "commit": commit or None,
        "main": git_output("merge-base", "HEAD", "origin/main") or None,
        "changed": bool(commit and git_output("status", "--porcelain", "--", *SOURCES)),
    }


def record_build(source: dict, products):
    """Note where each product comes from. A checkout can move on without being built again, so tools that
    run a product look here to tell which commit they are testing."""
    record = ROOT / "target" / "builds.json"
    try:
        builds = json.loads(record.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        builds = {}
    for product in products:
        builds[product.name] = {"sha256": hashlib.sha256(product.read_bytes()).hexdigest(), **source}
    record.parent.mkdir(parents=True, exist_ok=True)
    record.write_text(json.dumps(builds, indent=1) + "\n", encoding="utf-8")


def generate_qa_shims(qa_dir: Path):
    qa_dir.mkdir(parents=True, exist_ok=True)
    (qa_dir / "qa.cjs").write_text(QA_CJS_TEMPLATE, encoding="utf-8")
    (qa_dir / "qa_skills.cjs").write_text(QA_SKILLS_CJS_TEMPLATE, encoding="utf-8")


def build_wasm(
    cargo: str, wasm_dst: Path, release_profile: str, release: bool, use_wasm_opt: bool, features: tuple[str, ...] = ()
) -> str:
    """Compile lf2-wasm into wasm_dst and return its size report."""
    cmd = [cargo, "build", "-p", "lf2-wasm", "--target", WASM_TARGET, *profile_args(release_profile, release)]
    if features:
        cmd += ["--features", ",".join(features)]
    run_cmd(cmd)

    wasm_src = ROOT / "target" / WASM_TARGET / profile_dir(release_profile, release) / WASM_LIB
    if not wasm_src.is_file():
        sys.exit(f"未找到编译产物 {wasm_src}")
    wasm_dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(wasm_src, wasm_dst)
    if not release:
        optimization = "调试构建，未经优化"
    elif not use_wasm_opt:
        optimization = "未经 wasm-opt 优化（--no-wasm-opt）"
    else:
        optimization = optimize_wasm(wasm_dst)
    return describe_wasm(wasm_dst, optimization)


def build_web(cargo: str, release: bool, use_wasm_opt: bool, dist_dir: Path):
    report = build_wasm(cargo, dist_dir / "lf2_kate.wasm", "release", release, use_wasm_opt)

    shutil.copyfile(ROOT / "web" / "lf2_loader.js", dist_dir / "lf2_kate.js")
    for name in WEB_FILES:
        shutil.copyfile(ROOT / "web" / name, dist_dir / name)

    print(f"[WEB] lf2_kate.wasm：{report}", flush=True)
    print(f"[WEB] lf2_kate.js：{(dist_dir / 'lf2_kate.js').stat().st_size / 1024:.1f} KB", flush=True)
    try:
        write_web(load("lf2"), dist_dir / "icons")
        print("[WEB] icons/：原版图标", flush=True)
    except IconError as err:
        # 图标属于游戏资源，没有它网页照常能用。之前生成过的留着不动。
        print(f"[WEB] 没有更新网页图标：{err}", flush=True)


def build_qa(cargo: str, release: bool, use_wasm_opt: bool, qa_dir: Path):
    report = build_wasm(cargo, qa_dir / "qa.wasm", WASM_QA_PROFILE, release, use_wasm_opt, features=("qa",))
    generate_qa_shims(qa_dir)
    print(f"[QA] qa.wasm：{report}", flush=True)


def build_desktop(cargo: str, release: bool, check_only: bool):
    subcmd = "check" if check_only else "build"
    run_cmd([cargo, subcmd, "-p", "lf2-desktop", *profile_args(DESKTOP_PROFILE, release)])
    label = "DESKTOP-CHECK" if check_only else "DESKTOP"
    print(f"[{label}] lf2-desktop ({profile_dir(DESKTOP_PROFILE, release)}) OK", flush=True)


def main(argv=None):
    use_utf8_output()
    t0 = time.time()
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", action="store_true", help="Build optimized release binaries (default unless --debug).")
    parser.add_argument("--debug", action="store_true", help="Build fast unoptimized debug binaries.")
    parser.add_argument("--no-wasm-opt", action="store_true", help="Skip the wasm-opt pass.")
    parser.add_argument("--no-web", action="store_true", help="Skip building Web dist/lf2_kate.* artifacts.")
    parser.add_argument("--qa", action="store_true", help="Build headless & visual QA Wasm + CommonJS shims into target/qa/.")
    parser.add_argument("--desktop", action="store_true", help="Build 64-bit native lf2-desktop binary.")
    parser.add_argument("--desktop-check", action="store_true", help="Run cargo check on 64-bit native lf2-desktop.")
    parser.add_argument("--dist", type=Path, default=ROOT / "dist", help="Output directory for Web artifacts.")
    parser.add_argument("--qa-dir", type=Path, default=ROOT / "target" / "qa", help="Output directory for QA artifacts.")
    args = parser.parse_args(argv)

    release = not args.debug
    if args.release:
        release = True

    cargo = ensure_cargo()
    if not (ROOT / "Cargo.toml").is_file():
        sys.exit("未找到工作区 Cargo.toml，请在纯 Rust 引擎工作区根目录运行。")

    source = describe_source()
    if not args.no_web:
        build_web(cargo, release=release, use_wasm_opt=not args.no_wasm_opt, dist_dir=args.dist)
        record_build(source, [args.dist / name for name in ("lf2_kate.wasm", "lf2_kate.js", *WEB_FILES)])
    if args.qa:
        build_qa(cargo, release=release, use_wasm_opt=not args.no_wasm_opt, qa_dir=args.qa_dir)
        record_build(source, [args.qa_dir / "qa.wasm"])
    if args.desktop:
        build_desktop(cargo, release=release, check_only=False)
    elif args.desktop_check:
        build_desktop(cargo, release=release, check_only=True)

    print(f"[DONE] Built in {time.time() - t0:.2f}s", flush=True)


if __name__ == "__main__":
    main()
