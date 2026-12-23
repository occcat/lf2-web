#!/usr/bin/env python3
"""Content-addressed LF2 streaming character/mod pack builder.

Produces `<output_dir>/pack.json` (schema v1 with canonical `manifest_root_sha256`
matching `lf2-stream::PackManifest::compute_root_sha256`) and content-addressed
blobs under `<output_dir>/blobs/<sha256>`.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import pathlib
import struct
import sys
import zlib
from typing import Any

PACK_SCHEMA_VERSION = 1
DAT_CIPHER_KEY = b"SiuHungIsAGoodBearBecauseHeIsVeryGood"
DAT_HEADER_SIZE = 123

try:
    import zstandard as zstd  # type: ignore
except ImportError:
    zstd = None


def sanitize_vfs_path(rel_path: str) -> str:
    if not rel_path:
        raise ValueError("empty path")
    if any(ord(c) < 0x20 for c in rel_path):
        raise ValueError(f"control byte in path: {rel_path!r}")
    replaced = rel_path.replace("\\", "/")
    if replaced.startswith("/"):
        raise ValueError(f"absolute path rejected: {rel_path!r}")
    if len(replaced) >= 2 and replaced[1] == ":":
        raise ValueError(f"drive letter rejected: {rel_path!r}")
    parts: list[str] = []
    for seg in replaced.split("/"):
        if not seg:
            continue
        if seg in (".", "..") or ":" in seg:
            raise ValueError(f"invalid path segment {seg!r} in {rel_path!r}")
        parts.append(seg.lower())
    if not parts:
        raise ValueError(f"empty normalized path from {rel_path!r}")
    return "/".join(parts)


def decrypt_lf2_dat_if_needed(raw: bytes) -> bytes:
    """Decrypts standard LF2 123B-header ciphered `.dat` blobs when not already plaintext."""
    if len(raw) <= DAT_HEADER_SIZE:
        return raw
    head = raw[:256]
    if b"<bmp_begin>" in head or b"<frame>" in head or b"<stage>" in head or b"<object>" in head:
        return raw
    out = bytearray(len(raw) - DAT_HEADER_SIZE)
    klen = len(DAT_CIPHER_KEY)
    for i, b in enumerate(raw[DAT_HEADER_SIZE:]):
        out[i] = (b - DAT_CIPHER_KEY[i % klen]) & 0xFF
    return bytes(out)


def encode_wav_delta_pcm(wav: bytes) -> bytes:
    """Lossless 1st-order Delta-PCM forward transform matching `lf2_stream::encode_wav_delta_pcm`."""
    if len(wav) < 44 or wav[:4] != b"RIFF" or wav[8:12] != b"WAVE":
        return wav
    buf = bytearray(wav)
    off = 12
    bits = 16
    while off + 8 <= len(buf):
        cid = bytes(buf[off : off + 4])
        size = struct.unpack_from("<I", buf, off + 4)[0]
        off += 8
        end = min(off + size, len(buf))
        if cid == b"fmt " and end - off >= 16:
            bits = struct.unpack_from("<H", buf, off + 14)[0]
        elif cid == b"data":
            if bits == 16:
                prev = 0
                for p in range(off, end - 1, 2):
                    v = struct.unpack_from("<h", buf, p)[0]
                    d = ((v - prev + 0x8000) & 0xFFFF) - 0x8000
                    prev = v
                    struct.pack_into("<h", buf, p, d)
            elif bits == 8:
                prev = 0
                for p in range(off, end):
                    v = buf[p]
                    buf[p] = (v - prev) & 0xFF
                    prev = v
            break
        off = end + (size & 1)
    return bytes(buf)


def compute_root_sha256(
    pack_id: str,
    schema_version: int,
    dependencies: list[str],
    entries: list[dict[str, Any]],
) -> str:
    h = hashlib.sha256()
    h.update(f"lf2.pack.v{schema_version}\n{pack_id}\n".encode("utf-8"))
    for dep in sorted(dependencies):
        h.update(f"dep:{dep}\n".encode("utf-8"))
    for e in sorted(entries, key=lambda x: x["logical_path"]):
        line = (
            f"{e['logical_path']}|{e['sha256'].lower()}|{e['codec']}|"
            f"{e['compressed_bytes']}|{e['raw_bytes_cap']}\n"
        )
        h.update(line.encode("utf-8"))
    return h.hexdigest()


def encode_asset(logical_path: str, raw: bytes, force_codec: str | None = None) -> tuple[str, bytes, int]:
    """Encodes a single asset using Zstd (if available) or pure-stdlib Zlib/Raw fallback."""
    use_zstd = zstd is not None and force_codec != "zlib" and force_codec != "raw"
    cctx = zstd.ZstdCompressor(level=6) if use_zstd else None

    if logical_path.endswith(".lua"):
        if cctx is not None:
            return "lua", cctx.compress(raw), len(raw)
        return "lua", raw, len(raw)
    if logical_path.endswith(".wav"):
        if cctx is not None:
            delta = encode_wav_delta_pcm(raw)
            return "dpcm-zstd-wav", cctx.compress(delta), len(raw)
        if force_codec == "raw":
            return "raw", raw, len(raw)
        return "zlib", zlib.compress(raw, level=9), len(raw)
    if logical_path.endswith(".bmp"):
        if cctx is not None:
            return "zstd-bmp", cctx.compress(raw), len(raw)
        if force_codec == "raw":
            return "raw", raw, len(raw)
        return "zlib", zlib.compress(raw, level=9), len(raw)
    if logical_path.endswith(".dat"):
        plain = decrypt_lf2_dat_if_needed(raw)
        if cctx is not None:
            return "plain-zstd-dat", cctx.compress(plain), len(plain)
        if force_codec == "raw":
            return "raw", plain, len(plain)
        return "zlib", zlib.compress(plain, level=9), len(plain)

    if cctx is not None:
        return "zstd", cctx.compress(raw), len(raw)
    if force_codec == "raw":
        return "raw", raw, len(raw)
    return "zlib", zlib.compress(raw, level=9), len(raw)


def build_pack(
    input_dir: pathlib.Path,
    output_dir: pathlib.Path,
    pack_id: str,
    dependencies: list[str] | None = None,
    force_codec: str | None = None,
) -> dict[str, Any]:
    deps = list(dependencies or [])
    blobs_dir = output_dir / "blobs"
    blobs_dir.mkdir(parents=True, exist_ok=True)

    entries: list[dict[str, Any]] = []
    files = sorted(p for p in input_dir.rglob("*") if p.is_file())
    for fp in files:
        if fp.name.startswith("."):
            continue
        rel = fp.relative_to(input_dir).as_posix()
        logical_path = sanitize_vfs_path(rel)
        raw = fp.read_bytes()
        codec, wire, raw_len = encode_asset(logical_path, raw, force_codec=force_codec)
        sha = hashlib.sha256(wire).hexdigest()
        (blobs_dir / sha).write_bytes(wire)
        entries.append(
            {
                "logical_path": logical_path,
                "sha256": sha,
                "codec": codec,
                "compressed_bytes": len(wire),
                "raw_bytes_cap": max(raw_len, 1),
            }
        )

    entries.sort(key=lambda e: e["logical_path"])
    root_sha = compute_root_sha256(pack_id, PACK_SCHEMA_VERSION, deps, entries)
    manifest = {
        "pack_id": pack_id,
        "schema_version": PACK_SCHEMA_VERSION,
        "manifest_root_sha256": root_sha,
        "dependencies": deps,
        "entries": entries,
    }
    (output_dir / "pack.json").write_text(
        json.dumps(manifest, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    return manifest


def main(argv: list[str] | None = None) -> int:
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(encoding="utf-8", errors="replace")
    parser = argparse.ArgumentParser(
        description="Build a content-addressed LF2 streaming character/mod pack (`pack.json` + `blobs/<sha256>`)."
    )
    parser.add_argument("input_dir", type=pathlib.Path, help="Source character/mod asset directory")
    parser.add_argument("output_dir", type=pathlib.Path, help="Destination pack directory")
    parser.add_argument("--pack-id", required=True, help="Unique pack identifier, e.g. mod.shadow_blade.v1")
    parser.add_argument(
        "--dep",
        action="append",
        default=[],
        help="Optional dependency pack ID (repeatable)",
    )
    parser.add_argument(
        "--codec",
        choices=["auto", "zlib", "raw"],
        default="auto",
        help="Force codec override (default: auto Zstd/Zlib)",
    )
    args = parser.parse_args(argv)

    if not args.input_dir.is_dir():
        print(f"error: input_dir does not exist: {args.input_dir}", file=sys.stderr)
        return 2

    force = None if args.codec == "auto" else args.codec
    manifest = build_pack(
        args.input_dir,
        args.output_dir,
        pack_id=args.pack_id,
        dependencies=args.dep,
        force_codec=force,
    )
    print(
        f"Built pack '{manifest['pack_id']}' ({len(manifest['entries'])} entries, root={manifest['manifest_root_sha256'][:16]}...) -> {args.output_dir}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
