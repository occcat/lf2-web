#!/usr/bin/env python3
"""Compile the original battle loop to wasm32 from a local decompilation.

Nothing from the game is stored here: this file only names functions by address and says how to fill
in what the decompiler lost (the `this` register, x87 leftovers, arguments passed on the stack). The
sources it reads and everything it writes come from the game program and must never be committed.

    python3 tools/original_parity/build.py <LF2-decomp> <output dir> [--computers]

--computers adds the original's computer players (computers.py) and writes original-computers.wasm.
See docs/original-parity.md for the steps and for what the result can and cannot prove.
"""

import re
import subprocess
import sys
from pathlib import Path

# Functions compiled exactly as decompiled, apart from the lost operands restored below.
REAL = """
004034e0 004171c0 004061d0 0040e490 0040d960 0040e2d0 00417200 00417400 004196f0 0042e100
00413080 0040e170 0040e450 00412800 004128f0 004129e0 00412ac0 00412ba0 00412c90 00412d80
00412e60 00412f40 00418c30 004187b0 00417f80 00406a20 00406ba0 00403270 004064d0 00419380
00419a60 0041b5d0 00417170 0041bc90 00437400 00437860 00436fc0
""".split()

SLOT = "*(int *)(in_ECX + 0x194 + ({}) * 4)"  # the object pointer in a slot


def field(obj, offset):
    """`_ftol` of a double field: the decompiler dropped the operand left on the x87 stack."""
    return f"(int)*(double *)({obj} + {offset:#x})"


def slot(index):
    return SLOT.format(index)


POS = (0x58, 0x60, 0x68)
# Operands of `_ftol` (0x004450d0), in source order.
FTOL = {
    "0040e490": [field("in_ECX", o) for o in POS],
    "00417f80": [field("iVar3", 0x68)],
    "0041b5d0": [field("iVar5", 0x68), field("iVar5", 0x58)],
    # The first one, which turns a knockdown that would end below the floor into a bounce, is taken
    # from the port: nothing else in the decompilation says what it converts.
    "0042e100": [f"(int)((double)*(int *)({slot('iVar8')} + 0x14) + *(double *)({slot('iVar8')} + 0x30))"]
    + [field(slot("iVar8"), 0x58), field(slot("param_1"), 0x58)] * 2,
    "0041bc90": [field("iVar15", o) for o in POS]
    + [field(slot("iVar20"), o) for o in POS]
    + [field("iVar15", o) for o in POS],
    # The factor is not in the decompilation; 1.5 for -1 and 0.75 for 2 are the port's.
    "00437400": ["(int)((double)(int)param_1 * (_DAT_00450c30 == -1 ? 1.5 : 0.75))"],
    # `ratio:` per player, first times `times:`. That it is multiplied by the players who joined is
    # the port's. So is that nothing comes of the first one, which only runs in difficulty -1.
    "00437860": ["0"]
    + [f"(int)({times}*(double *)(puVar12 + 0x34) * joined_players)" for times in ("(double)(int)puVar12[0x2e] * ", "")],
}
# Ranges of the random draws whose arguments were lost, in source order. They were matched with the
# port draw by draw, so they are the one input here that is not independent evidence.
RANDOM = {
    "00406ba0": ["21", "24", "24", "iVar9", "7", "24", "iVar9", "2", "4", "21", "40"],
    "0041bc90": [int(n) for n in """
        51 31  200 2 30 30 30 30 30  7 7 4 4 4 4 7 4 2
        7 7 11 11 11  4 4 4 4 4 4  2 2 2  4 4 4 4  2 2  2  4  4 4 4 11  4 4 4 11  4
        81 81  29 39 4 29 59  2 30 30
    """.split()],
}
# Which of its own sounds the game plays. The callee takes it in ECX, so the decompiled calls do not
# say. Read from the machine code of 2.0a, where every call follows `mov ecx, <sound>`: the arrow at
# 0x004383a5 and "STAGE CLEAR!" at 0x004385ed, the end of a match at 0x0041ddef. The numbers are those
# of `UiSoundId`, in the order in which 0x0043cf40 loads them.
JOIN, OK, CANCEL, PASS, END = range(700, 705)
SOUNDS = {"00437860": [OK, PASS], "0041bc90": [END]}
# Calls that say what a stage shows and plays. They only leave a note, see `note` below.
NOTED = {
    "0043f010": "(x, y, picture, ...) note(1, x, y, picture)",
    "00415160": "(x, y, w, h, color) note(2, x, y, h)",
    "00401a30": "(sound) note(3, sound, 0, 0)",  # one of the game's own sounds
    "00402020": "(path) note(4, 0, 0, 0)",  # music
    "00402100": "(...) note(5, 0, 0, 0)",  # silence
}
# x87 registers that survive a call, by function.
LEFTOVER = {
    "0042e100": {r"extraout_ST0(_\d+)?": "fVar12"},
    "00406ba0": {r"extraout_ST0(_\d+)?": "fVar10", r"extraout_ECX": "iVar5", r"extraout_ECX_00": "distance_z"},
    "004064d0": {r"extraout_ST0(_\d+)?": "fVar10", r"extraout_ECX(_\d+)?": "piVar6"},
    "00403270": {r"extraout_ECX(_\d+)?": "in_ECX"},
    # The next two come from the port: only their use, not their value, survives in the decompilation.
    "00417f80": {r"extraout_ST0_01": "((float10)5)", r"extraout_ST0(_00)?": "fVar11", r"extraout_ST1": "((float10)-2)"},
    "0041b5d0": {r"extraout_ST0": "((float10)1)", r"extraout_ST1": "((float10)0)", r"extraout_ST1_00": "((float10)100)"},
    "0041bc90": {r"extraout_ST0(_00)?": f"(float10)*(double *)({slot('iVar15')} + 0x60)"},
}
# `this` and lost arguments of the calls in the main loop.
CALLS = {
    "0040e490": [("*(int *)(in_ECX + 0x194 + (int)pcVar21 * 4)", "")],
    "0040d960": [("*(int *)(in_ECX + 0x194 + iVar15 * 4)", "DAT_00451160,iVar15")],
    "00413080": [("*piVar12", "DAT_00451160,(int)local_608")],
    "00403270": [("in_ECX", "(int)local_608,(int *)1"), ("in_ECX", "(int)local_608,(int *)2")],
    "0041b5d0": [("in_ECX", "0,DAT_00451160")],
    "00437860": [("in_ECX", "0,&no_menu")],  # reached in stage mode only
}


def load(root, address):
    found = sorted((root / "decompiled" / "RAW").glob(f"*/func_{address}_*.c"))
    if len(found) != 1:
        sys.exit(f"expected one decompiled function at {address}, found {found}")
    return re.sub(r"//.*", "", found[0].read_text())


def in_order(text, pattern, replacements, what):
    """Replaces every match of `pattern` with the next replacement and insists on using them all."""
    queue = list(replacements)

    def take(_):
        if not queue:
            sys.exit(f"{what}: more sites than operands")
        return str(queue.pop(0))

    text = re.sub(pattern, take, text)
    if queue:
        sys.exit(f"{what}: {len(queue)} operands left over")
    return text


def edit_uses(text, name, value):
    """Replaces a leftover register everywhere but in its declaration."""
    lines = text.split("\n")
    for i, line in enumerate(lines):
        if not re.match(r"\s*(float10|int \*?|uint|undefined4)\s*" + name + ";$", line):
            lines[i] = re.sub(r"\b" + name + r"\b", value, line)
    return "\n".join(lines)


def constructors(text, address):
    """0x004061d0 runs on the object whose data pointer (+0x368) is stored right after the call."""
    lines = text.split("\n")
    for i, line in enumerate(lines):
        if line.strip() == "FUN_004061d0();":
            after = " ".join(lines[i + 1 : i + 5])
            target = re.search(r"\*\(\w+ \**\)\((?:\(int\))?(\w+) \+ 0x368\)|(\w+)\[0xda\]", after)
            if not target:
                sys.exit(f"{address}: no object after the constructor call in line {i + 1}")
            lines[i] = line.replace("FUN_004061d0()", f"THIS((int){target[1] or target[2]}, FUN_004061d0())")
    return "\n".join(lines)


def prepare(root, address):
    text = load(root, address)
    text = re.sub(
        r"^(\s+)([A-Za-z_]\w*)( \**)in_ECX;", r"\1\2\3in_ECX = (\2\3)ECX;", text, count=1, flags=re.M
    )
    if address != "004061d0":
        text = constructors(text, address)
    text = in_order(text, r"FUN_004450d0\(\)", FTOL.get(address, []), f"{address} _ftol")
    text = in_order(
        text, r"FUN_00417170\(\)", [f"FUN_00417170(0,{r})" for r in RANDOM.get(address, [])], f"{address} random"
    )
    text = in_order(
        text, r"FUN_00401a30\(0\)", [f"FUN_00401a30({s})" for s in SOUNDS.get(address, [])], f"{address} sounds"
    )
    # Some draws carry stack slots of an earlier call behind their two arguments.
    text = re.sub(r"(FUN_00417170\(\w+,\w+),[^()]*\)", r"\1)", text)
    for name, value in LEFTOVER.get(address, {}).items():
        text = edit_uses(text, name, value)
    # 0x004034e0 (abs) and 0x0040e170 keep ECX and EDX, and the callers rely on it.
    if address == "00406a20":
        text = text.replace("undefined8", "double")
    if address == "00406ba0":
        # The velocities it hands to 0x00406a20 are doubles, some of them computed on the spot.
        text = re.sub(
            r"FUN_00406a20\([^;]*;", lambda call: call[0].replace("undefined8", "double"), text
        )
        text = absolute_values_in_chase(text)
    if address == "00403270":
        text = re.sub(r"uVar5 = FUN_004034e0\(", "uVar5 = KEEP_EDX(param_1, ", text)
    if address == "004064d0":
        text = re.sub(r"uVar11 = FUN_004034e0\(", "uVar11 = KEEP_EDX(*piVar6, ", text)
    text = re.sub(r"uVar3 = FUN_0040e170\(([^,]+),uVar2\)", r"uVar3 = CONCAT44(uVar2,FUN_0040e170(\1,uVar2))", text)
    if address == "00413080":
        text = text.replace("FUN_00412f40(param_2)", "FUN_00412f40()")
    if address == "00419a60":
        # The table of eight input sources ends at a fixed address of the game's own memory layout.
        text = text.replace("0x450b6c", "(int)&DAT_00450b4c + 0x20")
    if address == "0041b5d0":
        text = stage_bounds(text)
    if address == "0042e100":
        text = whole_record(text, 0x58, 20)
    if address == "0041bc90":
        text = re.sub(r"undefined4 local_608;", "char *local_608;", text)
        for callee, sites in CALLS.items():
            text = in_order(
                text,
                rf"FUN_{callee}\(\);",
                [f"THIS({this}, FUN_{callee}({args}));" for this, args in sites],
                f"{address} calls {callee}",
            )
    return text


def absolute_values_in_chase(text):
    """The four abs calls of 0x00406ba0: EDX still holds the projectile, ECX the other object."""
    calls = iter([
        "uVar13 = KEEP_EDX(*(int *)(in_ECX + 0x194 + param_1 * 4), *(int *)(iVar5 + 8))",
        "uVar13 = KEEP_EDX(iVar5, *(int *)(iVar8 + 8))",
        "int distance_z = ABS(*(int *)(iVar8 + 0x18) - *(int *)(iVar5 + 0x18))",
        "uVar13 = KEEP_EDX(iVar5, *(int *)(iVar8 + 0x10) - *(int *)(iVar5 + 0x10))",
    ])
    text = re.sub(r"(?:uVar13 = )?FUN_004034e0\([^;]*\)(?=;)", lambda _: next(calls), text)
    if next(calls, None) is not None:
        sys.exit("00406ba0: fewer abs calls than expected")
    return text


def stage_bounds(text):
    """0x0041b5d0 keeps its limits on the x87 stack, where the decompiler shifts their names by one.

    The names are therefore set at the head of each iteration to what each use means: -300 and
    width+300 for projectiles, -100 and width+100 for characters in slots 20 and up.

    The camera follows the seats of human players, a table that it reads from the second one. Here it
    has one of its own, because 0x00419a60 would take a human's keys from a keyboard that is not there
    and clear those that the driver has given.
    """
    second = "piVar11 = &DAT_00450b50;"
    if second not in text:
        sys.exit("0041b5d0: the table of human players is not where it was")
    text = text.replace(second, "piVar11 = &DAT_00450b50 + 1;")
    head = "do {\n    fVar15 = 1; fVar12 = -300; fVar13 = -100; fVar16 = 100;"
    return text.replace("do {", head, 1)


def whole_record(text, first, count):
    """A local copy of one record that the decompiler split into neighbouring variables."""
    base = f"local_{first:x}"
    text, n = re.subn(rf"  int {base} \[\d+\];", f"  int {base} [{count}];", text)
    if n != 1:
        sys.exit(f"{base} not found")
    for i in range(4, count):
        name = f"local_{first - 4 * i:x}"
        text = re.sub(rf"^\s*\w+ {name};\n", "", text, flags=re.M)
        text = re.sub(rf"\b{name}\b", f"{base}[{i}]", text)
    return text


PRELUDE = r"""
typedef unsigned char undefined1, byte; typedef unsigned short undefined2;
typedef unsigned int undefined4, uint, uint3, size_t; typedef unsigned long u_long;
typedef unsigned long long undefined8, ulonglong; typedef long long longlong;
typedef double float10; typedef _Bool bool; typedef void *HWND; typedef const char *LPCSTR; typedef int code();
#define true 1
#define false 0
#define NAN(x) ((x) != (x))
#define CONCAT44(a, b) ((((undefined8)(uint)(a)) << 32) | (uint)(b))
#define CONCAT13(a, b) (((uint)(byte)(a) << 24) | ((b) & 0xffffff))
#define CONCAT12(a, b) (((uint)(byte)(a) << 16) | ((b) & 0xffff))
#define CONCAT11(a, b) (((uint)(byte)(a) << 8) | ((b) & 0xff))
#define THIS(object, call) do { int saved = ECX; ECX = (int)(object); call; ECX = saved; } while (0)
#define ABS(v) FUN_004034e0(v)
#define KEEP_EDX(edx, v) CONCAT44(edx, FUN_004034e0(v))
static int overflows(int a, int b) { int r; return __builtin_sub_overflow(a, b, &r); }
#define SBORROW4(a, b) overflows((int)(a), (int)(b))
#define rand() 1
#define sprintf(...) 0
#define __security_check_cookie(...) 0
#define WSAAsyncSelect(...) 0
#define ioctlsocket(...) 0
#define send(...) 0
#define recv(...) 0
#define MessageBoxA(...) 0
#define PostMessageA(...) 0
#define timeGetTime() 0
#define operator_new(n) ((void *)0)
static int ECX;
static int nothing() { return 0; }
static int no_menu, joined_players, notes_[1 + 4 * 64];
static int note(int kind, int a, int b, int c) {
  int at = notes_[0];
  if (at < 64) { int *n = notes_ + 1 + 4 * at; n[0] = kind; n[1] = a; n[2] = b; n[3] = c; notes_[0] = at + 1; }
  return 0;
}
static code *PostMessageA_exref = nothing, *sprintf_exref = nothing;
static void *ExceptionList; static int LAB_00445eba;
static struct { char field_0xe3f8, field_0xe3fc; } Rsrc_Bitmap_MENU_CLIP3_404;
void *memset(void *p, int c, size_t n) { char *q = p; while (n--) *q++ = c; return p; }
void *memcpy(void *d, const void *s, size_t n) { char *q = d; const char *r = s; while (n--) *q++ = *r++; return d; }
"""

# Globals that the code indexes as arrays, with room for every index it uses.
ARRAYS = {
    "DAT_0044ff90": ("byte", 3000), "DAT_00451b60": ("int", 64), "DAT_00451b68": ("int", 64),
    "DAT_00457588": ("int", 400), "DAT_00453e10": ("int", 80), "DAT_00450b4c": ("int", 16),
    "DAT_00455378": ("char", 512), "DAT_00453ff0": ("char", 512), "DAT_00453ff1": ("char", 512),
    "DAT_00453ff2": ("char", 512), "DAT_00453ff3": ("char", 512), "DAT_00453ff4": ("char", 512),
    "DAT_00450b50": ("int", 16), "DAT_004514e0": ("int", 400), "DAT_0044d324": ("int", 10),
}

# Globals whose comparisons are unsigned: a phase of -1 is beyond every other one, for example.
UNSIGNED = {"DAT_0044fb6c", "DAT_00450ba4"}

INTERFACE = r"""
static char data_[0x4d82400] __attribute__((aligned(16)));
static char global_[0x800] __attribute__((aligned(16)));
static char pool_[400][0x420] __attribute__((aligned(16)));
#define EXPORT(name) __attribute__((export_name(name)))
#define I(p, o) (*(int *)((int)(p) + (o)))
#define D(p, o) (*(double *)((int)(p) + (o)))
EXPORT("data") int data(void) { return (int)data_; }
EXPORT("random_table") int random_table(void) { return (int)DAT_0044ff90; }
EXPORT("add_file") void add_file(int f) { int n = I(data_, 0x4d82380); I(data_, n * 4) = f; I(data_, 0x4d82380) = n + 1; }
EXPORT("reset") void reset(int width, int z0, int z1) {
  I(data_, 0x4d45db0) = width; I(data_, 0x4d45db4) = z0; I(data_, 0x4d45db8) = z1;
  for (int i = 0; i < 400; i++) {
    int o = (int)pool_[i]; memset(pool_[i], 0, 0x420); ECX = o; FUN_004061d0();
    I(o, 0x368) = I(data_, 0); I(global_, 0x194 + i * 4) = o; global_[4 + i] = 0;
  }
  I(global_, 0x7d4) = (int)data_;
  DAT_0044d034 = 1; /* moves cost mp */
}
EXPORT("spawn") int spawn(int slot, int file, int x, int y, int z, int frame, int facing, int team) {
  int o = (int)pool_[slot]; ECX = o; FUN_004061d0();
  I(o, 0x368) = file; I(o, 0x31c) = I(file, 0x90);
  I(o, 0x10) = x; I(o, 0x14) = y; I(o, 0x18) = z; D(o, 0x58) = x; D(o, 0x60) = y; D(o, 0x68) = z;
  for (int k = 0x28; k < 0x58; k += 8) D(o, k) = 0;
  I(o, 0x70) = frame; *(char *)(o + 0x80) = facing; I(o, 0x364) = team; I(o, 0x354) = slot;
  global_[4 + slot] = 1; return o;
}
EXPORT("keys") void keys(int slot, int mask) { /* up, down, left, right, attack, jump, defend = bits 0..6 */
  char *o = pool_[slot];
  for (int k = 0; k < 7; k++) { o[0xc6 + k] = o[0xcd + k]; o[0xcd + k] = (mask >> k) & 1; }
}
EXPORT("tick") void tick(void) { ECX = (int)global_; FUN_0041bc90(0); }
/* A phase of a stage: its `bound:`, the difficulty, where the random draws stand, and an unshuffled
   bag of heroes, which the original wants shuffled when a chapter starts. */
EXPORT("phase") int phase(int bound, int difficulty, int index_i, int index_j) {
  DAT_00450bb4 = bound; _DAT_00450c30 = difficulty; DAT_0044d34c = -1;
  DAT_00450c34 = index_i; DAT_00450bcc = index_j; return (int)&DAT_0044d324;
}
/* Brings on one entry of a phase, 0xe0 bytes as the stage loader leaves them. Returns its slot. */
EXPORT("enter") int enter(int entry) { ECX = (int)global_; FUN_00437400((int *)entry, 0); return I(entry, 0xc); }
/* A match in stage mode, as 0x00429730 leaves it before the first tick. DAT_00451160 is the mode. */
EXPORT("begin_stage") void begin_stage(int stage, int difficulty, int players, int index_i, int index_j) {
  DAT_00450b94 = stage; _DAT_00450c30 = difficulty; joined_players = players;
  DAT_00450c34 = index_i; DAT_00450bcc = index_j;
  DAT_0044fb6c = DAT_0044f880 = DAT_0044d34c = -1; DAT_00450b9c = 70; DAT_00451160 = 1;
  for (int seat = 0; seat < 8; seat++) (&DAT_00450b50)[seat] = seat < players;  /* for the camera */
}
/* The part of a tick that directs a stage. Everything else is up to the driver. */
EXPORT("tick_stage") int tick_stage(void) {
  int menu = 0; notes_[0] = 0; ECX = (int)global_; FUN_00437860(0, &menu); return (int)notes_;
}
EXPORT("heroes") int heroes(void) { return (int)&DAT_0044d324; }
/* Stage, phase, clear, exit, counter, shutter, ending, boss, camera bound, player bound, camera, round. */
EXPORT("stage_state") int stage_state(void) {
  static int s[12];
  s[0] = DAT_00450b94; s[1] = DAT_0044fb6c; s[2] = DAT_00451b34; s[3] = DAT_00450bac; s[4] = DAT_00450b9c;
  s[5] = DAT_00450ba4; s[6] = DAT_00450ba8; s[7] = DAT_00451b30; s[8] = DAT_00450bb0; s[9] = DAT_00450bb4;
  s[10] = DAT_00450bc4; s[11] = DAT_00450bdc; return (int)s;
}
EXPORT("set_round") void set_round(int ended, int counter) { DAT_00450ba8 = ended; DAT_00450bdc = counter; }
EXPORT("exists") int exists(int slot, int value) { if (value >= 0) global_[4 + slot] = value; return global_[4 + slot]; }
EXPORT("object") int object(int slot) { return (int)pool_[slot]; }
/* One 96-byte record per object, the layout read by crates/lf2-gameplay/examples/original_parity. */
EXPORT("snapshot") int snapshot(char *p) {
  static const short ints[] = {0x2fc, 0x300, 0x308, 0x31c, 0xb4, 0x88, 0xb0, 0xb8, 0x8};
  char *start = p;
  for (int i = 0; i < 400; i++) if (global_[4 + i]) {
    int o = I(global_, 0x194 + i * 4);
    *(short *)p = i; *(short *)(p + 2) = I(I(o, 0x368), 0x6f4); I(p, 4) = I(o, 0x70);
    for (int k = 0; k < 3; k++) { D(p, 8 + k * 8) = D(o, 0x58 + k * 8); D(p, 32 + k * 8) = D(o, 0x40 + k * 8); }
    for (int k = 0; k < 9; k++) I(p, 56 + k * 4) = I(o, ints[k]);
    p[92] = *(char *)(o + 0x80); p[93] = I(o, 0x364); p[94] = p[95] = 0; p += 96;
  }
  return p - start;
}
EXPORT("random_count") int random_count(void) { return DAT_00450bcc; }
EXPORT("globals_begin") int globals_begin(void) { return (int)&globals; }
EXPORT("globals_size") int globals_size(void) { return sizeof globals; }
"""


def main():
    arguments = [a for a in sys.argv[1:] if a != "--computers"]
    if len(arguments) != 2:
        sys.exit(__doc__)
    root, out = map(Path, arguments)
    out.mkdir(parents=True, exist_ok=True)
    functions = {a: prepare(root, a) for a in REAL}
    interface, name = INTERFACE, "original"
    if "--computers" in sys.argv:
        import computers
        functions["00417170"] = computers.log_draws(functions["00417170"])
        functions.update((a, computers.prepare(root, a)) for a in computers.REAL)
        interface, name = INTERFACE + computers.INTERFACE, "original-computers"
    body = "\n".join(functions.values())
    signatures = re.findall(r"^((?:void|int \*|int|undefined4) +FUN_[0-9a-f]+\([^{]*?\))\s*\{", body, flags=re.M)
    defined = {re.search(r"FUN_[0-9a-f]+", s)[0] for s in signatures}
    noted = {"FUN_" + a for a in NOTED}
    stubs = sorted(set(re.findall(r"FUN_[0-9a-f]+", body)) - defined - noted)
    assert len(defined) == len(functions), sorted({"FUN_" + a for a in functions} - defined)
    scalars = sorted(set(re.findall(r"\b_?DAT_[0-9a-f]+", body)) - set(ARRAYS))
    # Every global lives in one struct, so that the driver can put them all back between scenes.
    chars = re.compile(r"DAT_004553|DAT_0045547|DAT_0044f1a|DAT_0044d04")
    glob = "static struct {\n"
    kinds = {d: "uint" if d in UNSIGNED else "char" if chars.match(d) else "int" for d in scalars}
    glob += "".join(f"  {kind} v{d};\n" for d, kind in kinds.items())
    glob += "".join(f"  {t} v{d}[{n}];\n" for d, (t, n) in ARRAYS.items()) + "} globals;\n"
    glob += "".join(f"#define {d} globals.v{d}\n" for d in scalars)
    glob += "".join(f"#define {d} globals.v{d}{'' if d == 'DAT_0044ff90' else '[0]'}\n" for d in ARRAYS)
    code = PRELUDE + glob
    code += "".join(f"#define {s}(...) 0\n" for s in stubs)
    code += "".join(f"#define FUN_{a}{definition}\n" for a, definition in NOTED.items())
    code += "".join(f"{s};\n" for s in signatures)
    body = body.replace("(&DAT_0044ff90)", "(DAT_0044ff90)")
    absolute = re.findall(r"(?<!_)\b0x4[45][0-9a-f]{4}\b", body)
    if absolute:
        sys.exit(f"addresses of the game's own memory layout are left: {absolute}")
    source = out / f"{name}.c"
    source.write_text(code + body + interface)
    print(f"{len(defined)} functions as decompiled, {len(stubs)} replaced by 0:")
    print(" ".join(s[4:] for s in stubs))
    compile_wasm(source)


def compile_wasm(source):
    clang = next((c for c in ("/opt/homebrew/opt/llvm@22/bin/clang", "/opt/homebrew/opt/llvm/bin/clang", "clang")
                  if c == "clang" or Path(c).exists()))
    sysroot = subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True, check=True).stdout.strip()
    lld = next(Path(sysroot).glob("lib/rustlib/*/bin/rust-lld"))
    objfile, wasm = source.with_suffix(".o"), source.with_suffix(".wasm")
    subprocess.run([clang, "--target=wasm32", "-std=gnu11", "-O1", "-ffreestanding", "-fno-strict-aliasing",
                    "-fwrapv", "-fno-builtin", "-w", "-Wno-int-conversion", "-Wno-implicit-function-declaration",
                    "-Wno-incompatible-pointer-types", "-c", source, "-o", objfile], check=True)
    subprocess.run([lld, "-flavor", "wasm", "--no-entry", "--export-memory", "--export=__heap_base",
                    "-z", "stack-size=1048576", objfile, "-o", wasm,
                    "--initial-memory=134217728"], check=True)
    objfile.unlink()  # 80 MB
    print(f"wrote {wasm}")


if __name__ == "__main__":
    main()
