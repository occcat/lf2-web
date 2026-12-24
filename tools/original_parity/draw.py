#!/usr/bin/env python3
"""Compile the original drawing of fighters and objects to wasm32 from a local decompilation.

Calls that put a picture on the screen are written down instead. As with build.py, everything this
reads and writes comes from the game program and must never be committed.

    python3 tools/original_parity/draw.py <LF2-decomp> <output dir>

See docs/original-parity.md.
"""

import re
import sys
from pathlib import Path

import build

# Order and shadows, one object, cell of a frame, width of a cell.
REAL = ["0040bf30", "0040be70", "0040de30", "0041a5a0"]
# The surface a picture comes from was in a register, so each call says which one it is. They are in
# source order. Texts are not compared.
SITES = {
    "0040be70": ["RECORD(BODY_FLIPPED, in_ECX, iVar1,", "RECORD(BODY, in_ECX, iVar1,"],
    "0041a5a0": ["RECORD(SHADOW, 0, 0,"]
    + ["RECORD(TEXT, 0, 0,"] * 3
    + ["RECORD(SPARK, 0, 0,"] * 3,
}

DECLARATIONS = r"""
enum { SHADOW, BODY, BODY_FLIPPED, BLOOD, SPARK, TEXT };
static int DAT_0044eea4, DAT_0044d024, DAT_00450bc4, DAT_00455608, DAT_00450b4c[16];
static char DAT_0044fcc0_[256];
#define DAT_0044fcc0 DAT_0044fcc0_[0]
#define DAT_00450b4c DAT_00450b4c[0]
static struct { char field_0x28567; } Rsrc_Bitmap_MENU_CLIP7_404;
static int records[4096][7], count, slot_now;
static void RECORD(int kind, int file, int sheet, int x, int y, int cell, ...) {
  int r[] = {kind, slot_now, file, sheet, x, y, cell};
  if (kind != TEXT && count < 4096) memcpy(records[count++], r, sizeof r);
}
"""

INTERFACE = r"""
#define EXPORT(name) __attribute__((export_name(name)))
static char world_[0x800] __attribute__((aligned(16)));
static char pool_[400][0x420] __attribute__((aligned(16)));
static int shadow_[2];
EXPORT("records") int records_(void) { return (int)records; }
EXPORT("objects") int objects(void) { return (int)pool_; }
EXPORT("exists") int exists(void) { return (int)world_ + 4; }
EXPORT("clear") void clear(void) {
  memset(world_, 0, sizeof world_); memset(pool_, 0, sizeof pool_);
  for (int i = 0; i < 400; i++) *(int *)(world_ + 0x194 + i * 4) = (int)pool_[i];
}
EXPORT("draw") int draw(int shake, int camera, int shadow_w, int shadow_h) {
  shadow_[0] = shadow_w; shadow_[1] = shadow_h;
  *(int *)(world_ + 0x7d4) = (int)shadow_ - 0x4d45dc4; /* where the first background keeps them */
  DAT_00450bc4 = camera; count = 0; ECX = (int)world_;
  FUN_0041a5a0(0, shake);
  return count;
}
"""


def prepare(root, address):
    text = build.load(root, address)
    text, found = re.subn(r"^(\s+)int in_ECX;", r"\1int in_ECX = ECX;", text, count=1, flags=re.M)
    assert found == 1, address
    if address in SITES:
        text = build.in_order(text, r"FUN_0043f010\(", SITES[address], f"{address} pictures")
    if address == "0040de30":
        text = build.in_order(text, r"FUN_0043f310\(0,0x14,1,3,", ["RECORD(BLOOD, 0, 0,"], f"{address} blood")
        # Both functions it calls work on the object's file.
        text = text.replace("  local_4 = 0;", "  local_4 = 0; ECX = *(int *)(in_ECX + 0x368);", 1)
    if address == "0041a5a0":
        this = "*(int *)(in_ECX + 0x194 + iVar7 * 4)"
        call = r"FUN_0040de30\((.*?)\);"
        text, found = re.subn(call, rf"slot_now = iVar7; THIS({this}, FUN_0040de30(\1));", text)
        assert found == 1
        # The object is known before its shadow is drawn.
        text, found = re.subn(r"(iVar7 = aiStack_658\[local_66c\];)", r"\1 slot_now = iVar7;", text)
        assert found == 1
        # Only used for texts, as a pointer to one and as the characters of another.
        text = text.replace("undefined4 local_674;", "char *local_674;", 1)
        text, found = re.subn(r"^\s*local_674\._0_2_ = .*$", "", text, flags=re.M)
        assert found == 1
    return text


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    root, out = Path(sys.argv[1]), Path(sys.argv[2]) / "draw"
    out.mkdir(parents=True, exist_ok=True)
    body = "\n".join(prepare(root, address) for address in REAL)
    left = set(re.findall(r"FUN_[0-9a-f]+", body)) - {f"FUN_{address}" for address in REAL}
    assert not left, left
    source = out / "original.c"
    source.write_text(build.PRELUDE + DECLARATIONS + body + INTERFACE)
    build.compile_wasm(source, out)


if __name__ == "__main__":
    main()
