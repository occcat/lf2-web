"""The original's computer players, for build.py --computers.

Five functions decide what a computer does. The decompiler lost more in them than elsewhere: nearly
every comparison leaves an operand in ECX or EDX and picks it up after a call. Each rule below says
whose register it was. In all of them the computer looks at one target; which variable holds which
differs from function to function.
"""

import re

from build import edit_uses, in_order, load, slot

# What to do next, special moves, the way to the target, the choice of a target, and a helper.
REAL = "004034f0 00403a40 00408cb0 004094b0 004061a0".split()

EDX = r"\(int\)\(\(ulonglong\)uVar\d+ >> 0x20\)"  # the upper half of a 64-bit result
X_SPEED = 0x40

INTERFACE = r"""
/* The stage plays itself: phases, exits and the end of a round as in the game. */
EXPORT("play_stage") void play_stage(void) { DAT_00451160 = 1; }
EXPORT("set_phase") void set_phase(int phase) { DAT_0044fb6c = phase; }
/* Place in the code and range of every random draw since the last call. */
EXPORT("draws") int draws(void) { int n = draw_n; draw_n = 0; return n; }
EXPORT("draw_log") int draw_log_(void) { return (int)draw_log; }
"""


def once(text, old, new):
    assert text.count(old) == 1, (text.count(old), old)
    return text.replace(old, new)


def uses(text, value, *names):
    """Replaces every use of registers that hold the same value."""
    for name in names:
        before = text
        text = edit_uses(text, name, value)
        assert before != text, name
    return text


def ecx(first, last):
    return [f"extraout_ECX_{n:02d}" for n in range(first, last + 1)]


def speeds(text, objects, what):
    """`_ftol` of the speed along x of these objects, in source order."""
    return in_order(text, r"FUN_004450d0\(\)", [f"(int)*(double *)({o} + {X_SPEED:#x})" for o in objects], what)


def next_action(text):
    me, target = slot("param_2"), slot("param_1")
    text = speeds(text, [me] + [target] * 6, "004034f0")
    text = uses(text, target, "extraout_ECX")
    text = once(text, "((int)((ulonglong)uVar5 >> 0x20) + 0xc9)", f"({me} + 0xc9)")
    return once(text, "(int)((ulonglong)uVar5 >> 0x20) * 4", "param_1 * 4")


def special_moves(text):
    me, target = slot("iVar7"), slot("param_1")
    text = speeds(text, [me] * 5, "00403a40")
    text = once(text, "(int)((ulonglong)uVar8 >> 0x20) < extraout_ECX_77",
                "*(int *)(iVar7 + 0x10) < *(int *)(iVar2 + 0x10)")
    text = once(text, "iVar4 = (int)((ulonglong)uVar8 >> 0x20);\n      if (((int)uVar8 < 0x78)",
                f"iVar4 = *(int *)({me} + 0x10);\n      if (((int)uVar8 < 0x78)")
    text = re.sub(EDX, target, text)
    for name in sorted(set(re.findall(r"extraout_ECX(?:_\d+)?", text))):
        text = edit_uses(text, name, me)
    return re.sub(r"extraout_EDX(?!;)", target, text)


def way_to_target(text):
    me, target = slot("iVar2"), slot("param_1")
    text = speeds(text, [me, me], "00408cb0")
    text = uses(text, "*param_2", "extraout_ECX")
    text = uses(text, me, *ecx(0, 7))
    text = once(text, "iVar9 < (int)((ulonglong)uVar10 >> 0x20)", f"iVar9 < *(int *)({target} + 0x10)")
    return re.sub(EDX, target, text)


def choice_of_target(text):
    me, target = slot("iVar11"), slot("param_1")
    text = speeds(text, [me] * 3, "004094b0")
    text = uses(text, f"*(int *)({me} + 0x10)", "extraout_ECX")
    text = uses(text, "(float10)0", "extraout_ST0", "extraout_ST0_00")

    # Distances are sums of two parts. The first part waits in a register for the second.
    text, n = re.subn(r"FUN_004034e0\(\*\(int \*\)\(" + EDX + r" \+ 0x18\) -",
                      "int near_z = FUN_004034e0(*(int *)(iVar10 + 0x18) -", text)
    assert n == 1
    text = once(text, "extraout_EDX + 0x10", "iVar10 + 0x10")
    text = uses(text, "near_z", "extraout_ECX_00")
    text = uses(text, "0", "extraout_ECX_01")
    text = uses(text, "iVar10", "extraout_ECX_02", "extraout_ECX_03")
    depth = "FUN_004034e0(*(int *)(iVar10 + 0x18) - *(int *)(iVar9 + 0x18));"
    text = once(text, f"{depth}\n              lVar17 = FUN_004034e0(*(int *)(iVar10 + 0x10) - *(int *)(iVar9 + 0x10));",
                f"int far_z = {depth}\n              "
                "lVar17 = CONCAT44(far_z, FUN_004034e0(*(int *)(iVar10 + 0x10) - *(int *)(iVar9 + 0x10)));")
    text = uses(text, "*local_3c", *ecx(4, 11))
    text = once(text, "lVar17 = FUN_004034e0(*(int *)(*local_3c + 0x10) - iVar5);",
                "lVar17 = CONCAT44(iVar4, FUN_004034e0(*(int *)(*local_3c + 0x10) - iVar5));")
    text = uses(text, "-1000", "extraout_ECX_12")

    # Flames on the ground: EDX is the computer.
    start = f"uVar16 = FUN_004034e0(iVar7 - *(int *)({me.replace('(iVar11)', 'iVar11')} + 0x10));"
    head, tail = text.split(start, 1)
    flames, tail = tail.split("if (local_1c == 0) {", 1)
    flames = once(flames, "iVar10 = (int)((ulonglong)uVar16 >> 0x20);", f"iVar10 = {me};")
    text = head + start.replace("+ iVar11 *", "+ (iVar11) *") + re.sub(EDX, me, flames) + "if (local_1c == 0) {" + tail

    # Standing over a weapon: EDX is the computer, ECX the weapon.
    head, tail = text.split("LAB_0040bb51:", 1)
    pick, tail = tail.split("LAB_0040aca4:", 1)
    pick = re.sub(EDX, me, uses(pick, target, "extraout_ECX_32"))
    # Away from somebody who lies on the ground: EDX is where they are.
    flee, tail = tail.split("LAB_0040ad29:", 1)
    flee = once(flee, "iVar7 = (int)((ulonglong)uVar16 >> 0x20);", f"iVar7 = {target};")
    flee, n = re.subn(r"iVar9 = " + EDX + ";", ";", flee)
    assert n == 2
    text = head + "LAB_0040bb51:" + pick + "LAB_0040aca4:" + flee + "LAB_0040ad29:" + tail

    # Defending against a blow: EDX is the computer, ECX the target.
    at = text.index("FUN_00417170(0x1e,")
    end = text.index("if (*(int *)(iVar2 + 0x404) == 0) {", at)
    defend = once(text[at:end], "iVar2 = (int)((ulonglong)uVar16 >> 0x20);", f"iVar2 = {me};")
    text = text[:at] + uses(defend, target, "extraout_ECX_18") + text[end:]

    # Archers use EDX as the slot of the target.
    text = once(text, "iVar6 = (int)((ulonglong)uVar16 >> 0x20);\n          if (((0x15d",
                "iVar6 = param_1;\n          if (((0x15d")
    text = uses(text, me, *ecx(13, 17), *ecx(19, 31))
    at = text.index("if (param_1 != -1) {\n    return;")
    text = text[:at] + re.sub(EDX, slot("local_14"), text[at:])
    return re.sub(EDX, target, text)


RULES = {
    "004034f0": next_action,
    "00403a40": special_moves,
    "00408cb0": way_to_target,
    "004094b0": choice_of_target,
    "004061a0": lambda text: text,
}


def prepare(root, address):
    text = load(root, address)
    text = re.sub(r"^(\s+)([A-Za-z_]\w*)( \**)in_ECX;", r"\1\2\3in_ECX = (\2\3)ECX;", text, count=1, flags=re.M)
    text = in_order(RULES[address](text), r"FUN_00417170\(\)", [], address)
    declared = re.compile(r"\s*(int \*?|undefined4|float10|undefined8) *extraout_\w+;")
    left = [line for line in text.split("\n") if "extraout_" in line and not declared.match(line)]
    assert not left and not re.search(EDX, text), (address, left[:10], re.findall(EDX, text)[:3])
    return re.sub(r"^undefined4\n(?=FUN_)", "undefined4 ", text, flags=re.M)


def log_draws(text):
    """Notes the arguments of every random draw, to tell which decision differs from the port."""
    text = once(text, "int FUN_00417170(", "int draw_log[4096]; int draw_n;\nint FUN_00417170(")
    note = "if (draw_n < 2048) { draw_log[draw_n * 2] = param_1; draw_log[draw_n * 2 + 1] = param_2; draw_n++; }"
    return once(text, "if (param_2 < 1) {", f"{note}\n    if (param_2 < 1) {{")
