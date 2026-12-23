import concurrent.futures
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time

t0 = time.time()
ROOT = Path(__file__).resolve().parents[1]
LIFTED = ROOT / "LF2-decomp" / "lifted"
OBJ_DIR = ROOT / "build_wasm_obj"
DIST_DIR = ROOT / "dist"

if not (LIFTED / "src/app/main_web.cpp").is_file():
    sys.exit("请先运行 python tools/apply_wasm_patches.py 准备 Web 源码。")
empp = shutil.which("em++")
if not empp:
    sys.exit("找不到 em++，请在当前终端加载 emsdk_env 后重试。")
print("Using em++:", empp)
OBJ_DIR.mkdir(exist_ok=True)
DIST_DIR.mkdir(exist_ok=True)

SRCS = [
    "src/core/random.cpp",
    "src/core/joystick.cpp",
    "src/core/ad_stubs.cpp",
    "src/core/replay.cpp",
    "src/gameplay/teleport.cpp",
    "src/gameplay/attack.cpp",
    "src/gameplay/entity.cpp",
    "src/gameplay/grapple.cpp",
    "src/gameplay/weapon.cpp",
    "src/gameplay/ai.cpp",
    "src/data/cipher.cpp",
    "src/data/data_txt.cpp",
    "src/data/dat_loader.cpp",
    "src/graphics/background.cpp",
    "src/graphics/display.cpp",
    "src/graphics/renderer.cpp",
    "src/graphics/frame_debugger.cpp",
    "src/graphics/embedded_ui_web.cpp",
    "src/audio/audio.cpp",
    "src/audio/bgm.cpp",
    "src/net/network.cpp",
    "src/app/menu.cpp",
    "src/app/stage.cpp",
    "src/app/tournament.cpp",
    "src/app/battle.cpp",
    "src/app/survival.cpp",
    "src/app/options.cpp",
    "src/app/hud_overlays.cpp",
    "src/app/app.cpp",
    "src/app/main_web.cpp",
]

INCLUDES = [
    f"-I{os.path.join(LIFTED, 'src')}",
    f"-I{os.path.join(LIFTED, 'src/core')}",
    f"-I{os.path.join(LIFTED, 'src/gameplay')}",
    f"-I{os.path.join(LIFTED, 'src/data')}",
    f"-I{os.path.join(LIFTED, 'src/graphics')}",
    f"-I{os.path.join(LIFTED, 'src/app')}",
    f"-I{LIFTED}",
]

COMMON_FLAGS = ["-std=c++20", "-O2", "-sUSE_SDL=2", "-sUSE_ZLIB=1", "-Wno-unused-parameter"] + INCLUDES

def compile_one(rel):
    src_p = os.path.join(LIFTED, rel)
    obj_name = rel.replace("/", "_").replace(".cpp", ".o")
    obj_p = os.path.join(OBJ_DIR, obj_name)
    cmd = [empp] + COMMON_FLAGS + ["-c", src_p, "-o", obj_p]
    r = subprocess.run(cmd, capture_output=True, text=True)
    return (rel, obj_p, r.returncode, r.stderr)

objs = []
errors = []
with concurrent.futures.ThreadPoolExecutor(max_workers=min(10, os.cpu_count() or 1)) as ex:
    for rel, obj_p, code, err in ex.map(compile_one, SRCS):
        if code != 0:
            errors.append((rel, err))
            print(f"[FAIL] {rel}\n{err}")
        else:
            objs.append(obj_p)
            print(f"[CC] {rel}")

if errors:
    sys.exit(2)

EXPORTED = [
    "_main",
    "_lf2_web_unlock_lf2net",
    "_lf2_web_toggle_hitbox_debug",
    "_lf2_web_set_sprite_smoothing",
    "_lf2_web_set_clean_bgm",
    "_lf2_web_set_edition_index",
    "_lf2_web_reload_edition",
    "_lf2_web_set_p1_preset",
    "_lf2_web_set_master_volume",
    "_lf2_web_test_sound",
    "_lf2_web_refill_mp",
    "_lf2_web_trigger_p1_frame",
    "_lf2_web_send_vk",
    "_lf2_web_quick_vs",
    "_lf2_web_quick_stage",
    "_lf2_web_get_state_json",
    "_lf2_web_online_options",
    "_lf2_web_online_begin",
    "_lf2_web_online_input",
    "_lf2_web_online_clear_input",
    "_lf2_web_online_step",
    "_lf2_web_online_hash",
    "_lf2_web_online_catchup",
    "_lf2_web_online_end",
]

out_js = os.path.join(DIST_DIR, "lf2_kate.js")
link_cmd = [
    empp, "-std=c++20", "-O2",
    "-sUSE_SDL=2", "-sUSE_ZLIB=1",
    "-sALLOW_MEMORY_GROWTH=1",
    "-sINITIAL_MEMORY=268435456",
    "-sMAXIMUM_MEMORY=1073741824",
    "-sINVOKE_RUN=0",
    "-sEXIT_RUNTIME=0",
    "-sEXPORTED_FUNCTIONS=[" + ",".join(f'"{fn}"' for fn in EXPORTED) + "]",
    '-sEXPORTED_RUNTIME_METHODS=["FS","callMain","ccall","cwrap","UTF8ToString"]',
] + objs + ["-o", out_js]

print("Linking Wasm...")
lr = subprocess.run(link_cmd, capture_output=True, text=True)
if lr.returncode != 0:
    print("[LINK FAIL]\n", lr.stderr)
    sys.exit(3)

for name in ("index.html", "online.js"):
    shutil.copyfile(ROOT / "web" / name, DIST_DIR / name)
wasm_sz = os.path.getsize(os.path.join(DIST_DIR, "lf2_kate.wasm"))
js_sz = os.path.getsize(out_js)
print(f"[SUCCESS] Built lf2_kate.wasm ({wasm_sz / 1024:.1f} KB) + lf2_kate.js ({js_sz / 1024:.1f} KB) in {time.time() - t0:.1f}s")
