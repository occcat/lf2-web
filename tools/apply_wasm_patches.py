import os
from pathlib import Path
import subprocess

UPSTREAM = "https://github.com/0xd34db8/LF2-decomp.git"
REVISION = "b85ebd823f73ce7e5afe7f2978ef99484f945160"
ENGINE = Path(__file__).resolve().parents[1] / "LF2-decomp"
LIFTED = ENGINE / "lifted"

# Patches replace entire files as well as individual blocks. Never replay on local edits.
if not ENGINE.exists():
    subprocess.run(["git", "clone", "--no-checkout", UPSTREAM, ENGINE], check=True)
    subprocess.run(["git", "checkout", "--detach", REVISION], cwd=ENGINE, check=True)
if not (ENGINE / ".git").exists():
    raise SystemExit("LF2-decomp 已存在且不是独立检出，请先备份并移走该目录。")
head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ENGINE, text=True).strip()
if head != REVISION:
    raise SystemExit(f"补丁仅适用于 LF2-decomp {REVISION}，请在新目录中准备源码。")
if subprocess.check_output(["git", "status", "--porcelain", "-uall"], cwd=ENGINE):
    raise SystemExit("LF2-decomp 有本地变更，已停止。已打过补丁可直接运行 tools/build_wasm.py。")


def read_norm(rel):
    p = os.path.join(LIFTED, rel)
    with open(p, "r", encoding="utf-8", newline="") as f:
        return f.read().replace("\r\n", "\n")

def write_file(rel, content):
    p = os.path.join(LIFTED, rel)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "w", encoding="utf-8", newline="\n") as f:
        f.write(content)

def patch_once(rel, marker, old, new):
    txt = read_norm(rel)
    if marker in txt:
        print(f"[SKIP] {rel} already patched ({marker})")
        return
    assert old in txt, f"Failed to find patch target in {rel}:\n{old[:250]}"
    txt = txt.replace(old, new, 1)
    write_file(rel, txt)
    print(f"[OK] Patched {rel} ({marker})")

# 0. network.cpp POSIX SOCKET typedef for Emscripten
patch_once(
    "src/net/network.cpp",
    "typedef int SOCKET;",
    "#include <netdb.h>\n#define INVALID_SOCKET (-1)",
    "#include <netdb.h>\ntypedef int SOCKET;\n#define INVALID_SOCKET (-1)"
)

# 1. vfs_path.h
write_file("src/core/vfs_path.h", r"""#pragma once

#include <string>
#include <string_view>
#include <cctype>
#include <filesystem>

namespace lf2 {

inline std::string to_lower_posix_path(std::string_view p) {
    std::string out;
    out.reserve(p.size());
    for (char ch : p) {
        char c = (ch == '\\') ? '/' : ch;
        out.push_back(static_cast<char>(std::tolower(static_cast<unsigned char>(c))));
    }
    while (out.size() >= 2 && out[0] == '.' && out[1] == '/') {
        out.erase(0, 2);
    }
    return out;
}

inline std::string resolve_vfs_path(std::string_view p) {
    if (p.empty()) return {};
    std::string norm;
    norm.reserve(p.size());
    for (char ch : p) {
        norm.push_back((ch == '\\') ? '/' : ch);
    }
    while (norm.size() >= 2 && norm[0] == '.' && norm[1] == '/') {
        norm.erase(0, 2);
    }
    std::error_code ec;
    if (std::filesystem::exists(norm, ec)) {
        return norm;
    }
    std::string lower = to_lower_posix_path(norm);
    if (std::filesystem::exists(lower, ec)) {
        return lower;
    }
    return lower;
}

} // namespace lf2
""")

# 2. embedded_ui_web.cpp (load normalized 24bpp/8bpp UI BMPs from VFS)
write_file("src/graphics/embedded_ui_web.cpp", r"""#include "graphics/embedded_ui.h"

namespace lf2 {

const embedded_asset_t* find_embedded_ui_asset(const std::string&) {
    return nullptr;
}

} // namespace lf2
""")

# 3. constants.h & global.h (MAX_FILES = 512 for NTSD 2.4 137 objects + multi-mod support)
patch_once(
    "src/core/constants.h",
    "MAX_FILES = 512;",
    "constexpr uint32_t MAX_FILES = 65;",
    "constexpr uint32_t MAX_FILES = 512;"
)

patch_once(
    "src/core/global.h",
    "0x7D4 + MAX_FILES * sizeof(void*)",
    'static_assert(sizeof(global_t) == 0x8D8, "global_t size must be 0x8D8 (2264 bytes) on 32-bit");',
    'static_assert(sizeof(global_t) == 0x7D4 + MAX_FILES * sizeof(void*), "global_t size mismatch on 32-bit");'
)

# 4. dat_loader.h & dat_loader.cpp (512 sound slots + out-of-int32 sanitizer + duplicate frame & unclosed itr/bdy guard)
patch_once(
    "src/data/dat_loader.h",
    "SOUND_CACHE_PATH_STRIDE = 64;",
    "    static constexpr size_t SOUND_CACHE_MAX_SLOTS = 400;\n    static constexpr size_t SOUND_CACHE_PATH_STRIDE = 20; // 0x14 stride in DAT_00455638",
    "    static constexpr size_t SOUND_CACHE_MAX_SLOTS = 512;\n    static constexpr size_t SOUND_CACHE_PATH_STRIDE = 64;"
)

patch_once(
    "src/data/dat_loader.cpp",
    "core/vfs_path.h",
    '#include "dat_loader.h"',
    '#include "dat_loader.h"\n#include "core/vfs_path.h"'
)

patch_once(
    "src/data/dat_loader.cpp",
    "raw_sound_path",
    r"""void dat_loader_t::load_dat_sound_slot(const char* sound_path, int32_t* out_slot, audio_system_t* audio) {
    if (!sound_path || !out_slot) {
        return;
    }""",
    r"""void dat_loader_t::load_dat_sound_slot(const char* raw_sound_path, int32_t* out_slot, audio_system_t* audio) {
    if (!raw_sound_path || !out_slot) {
        return;
    }
    const std::string norm_snd = to_lower_posix_path(raw_sound_path);
    const char* sound_path = norm_snd.c_str();"""
)

patch_once(
    "src/data/dat_loader.cpp",
    "sanitize_dat_plaintext",
    r"""bool dat_loader_t::load_file(file_t* file, const std::string& path, uint32_t id, uint32_t type,
                             int32_t* inout_data_crc) {
    if (!file) return false;

    std::string plaintext;
    std::string lower_path = to_lower(path);""",
    r"""static std::string sanitize_dat_plaintext(const std::string& src) {
    std::string out;
    out.reserve(src.size());
    size_t i = 0;
    const size_t n = src.size();
    while (i < n) {
        // Clamp standalone >=10-digit integers (e.g. NTSD 4TK_ball.dat y: -6842487454687)
        // so std::istringstream >> int32_t never sets failbit and hitboxes never overflow int32
        const bool boundary_before = (i == 0) || std::isspace(static_cast<unsigned char>(src[i - 1])) || src[i - 1] == ':';
        if (boundary_before && (src[i] == '-' || src[i] == '+' || std::isdigit(static_cast<unsigned char>(src[i])))) {
            size_t j = i;
            bool neg = false;
            if (src[j] == '-' || src[j] == '+') {
                neg = (src[j] == '-');
                ++j;
            }
            const size_t d_start = j;
            while (j < n && std::isdigit(static_cast<unsigned char>(src[j]))) {
                ++j;
            }
            const size_t d_len = j - d_start;
            const bool boundary_after = (j == n) || std::isspace(static_cast<unsigned char>(src[j]));
            if (d_len >= 10 && boundary_after) {
                out += (neg ? "-10000000" : "10000000");
                i = j;
                continue;
            }
        }
        out.push_back(src[i]);
        ++i;
    }
    return out;
}

bool dat_loader_t::load_file(file_t* file, const std::string& raw_path, uint32_t id, uint32_t type,
                             int32_t* inout_data_crc) {
    if (!file) return false;

    const std::string path = resolve_vfs_path(raw_path);
    std::string plaintext;
    std::string lower_path = to_lower(path);"""
)

patch_once(
    "src/data/dat_loader.cpp",
    "sanitize_dat_plaintext(content)",
    r"""bool dat_loader_t::parse_content(file_t* file, const std::string& content, uint32_t id, uint32_t type,
                                 int32_t* inout_data_crc) {
    if (!file) return false;

    init_file(file, id, type);

    std::istringstream stream(content);""",
    r"""bool dat_loader_t::parse_content(file_t* file, const std::string& content, uint32_t id, uint32_t type,
                                 int32_t* inout_data_crc) {
    if (!file) return false;

    init_file(file, id, type);

    const std::string clean_content = sanitize_dat_plaintext(content);
    std::istringstream stream(clean_content);"""
)

patch_once(
    "src/data/dat_loader.cpp",
    "hit_unexpected_frame_end",
    r"""            if (frame_id >= 0 && frame_id < static_cast<int>(MAX_FRAMES)) {
                frame_t& frame = file->frames[frame_id];
                frame.present = 1;
                std::strncpy(frame.name, frame_name.c_str(), sizeof(frame.name) - 1);

                while (stream >> token && token != "<frame_end>") {""",
    r"""            if (frame_id >= 0 && frame_id < static_cast<int>(MAX_FRAMES)) {
                frame_t& frame = file->frames[frame_id];
                frame.present = 1;
                frame.itrs_size = 0;
                frame.bdys_size = 0;
                if (frame.itrs) std::memset(frame.itrs, 0, sizeof(itr_t) * 5);
                if (frame.bdys) std::memset(frame.bdys, 0, sizeof(bdy_t) * 5);
                std::strncpy(frame.name, frame_name.c_str(), sizeof(frame.name) - 1);

                bool hit_unexpected_frame_end = false;
                while (!hit_unexpected_frame_end && (stream >> token) && token != "<frame_end>") {"""
)

patch_once(
    "src/data/dat_loader.cpp",
    "unclosed_subblock_frame_end_guard",
    r"""                    } else if (token == "bpoint:") {
                        while (stream >> token && token != "bpoint_end:") {
                            if (token == "x:") stream >> frame.bpoint.x;
                            else if (token == "y:") stream >> frame.bpoint.y;
                        }
                    } else if (token == "wpoint:") {
                        while (stream >> token && token != "wpoint_end:") {
                            if (token == "kind:") stream >> frame.wpoint.kind;
                            else if (token == "x:") stream >> frame.wpoint.x;
                            else if (token == "y:") stream >> frame.wpoint.y;
                            else if (token == "weaponact:") stream >> frame.wpoint.weaponact;
                            else if (token == "attacking:") stream >> frame.wpoint.attacking;
                            else if (token == "cover:") stream >> frame.wpoint.cover;
                            else if (token == "dvx:") stream >> frame.wpoint.dvx;
                            else if (token == "dvy:") stream >> frame.wpoint.dvy;
                            else if (token == "dvz:") stream >> frame.wpoint.dvz;
                        }
                    } else if (token == "cpoint:") {
                        frame.cpoint.throwvx = -0x21524111;
                        while (stream >> token && token != "cpoint_end:") {
                            if (token == "kind:") stream >> frame.cpoint.kind;
                            else if (token == "x:") stream >> frame.cpoint.x;
                            else if (token == "y:") stream >> frame.cpoint.y;
                            else if (token == "injury:") stream >> frame.cpoint.injury;
                            else if (token == "fronthurtact:") stream >> frame.cpoint.fronthurtact;
                            else if (token == "cover:") stream >> frame.cpoint.cover;
                            else if (token == "backhurtact:") stream >> frame.cpoint.backhurtact;
                            else if (token == "vaction:") stream >> frame.cpoint.vaction;
                            else if (token == "aaction:") stream >> frame.cpoint.aaction;
                            else if (token == "jaction:") stream >> frame.cpoint.jaction;
                            else if (token == "daction:") stream >> frame.cpoint.daction;
                            else if (token == "taction:") stream >> frame.cpoint.taction;
                            else if (token == "throwvx:") stream >> frame.cpoint.throwvx;
                            else if (token == "throwvy:") stream >> frame.cpoint.throwvy;
                            else if (token == "throwvz:") stream >> frame.cpoint.throwvz;
                            else if (token == "hurtable:") stream >> frame.cpoint.hurtable;
                            else if (token == "throwinjury:") stream >> frame.cpoint.throwinjury;
                            else if (token == "decrease:") stream >> frame.cpoint.decrease;
                            else if (token == "dircontrol:") stream >> frame.cpoint.dircontrol;
                        }
                    } else if (token == "opoint:") {
                        while (stream >> token && token != "opoint_end:") {
                            if (token == "kind:") stream >> frame.opoint.kind;
                            else if (token == "x:") stream >> frame.opoint.x;
                            else if (token == "y:") stream >> frame.opoint.y;
                            else if (token == "action:") stream >> frame.opoint.action;
                            else if (token == "dvx:") stream >> frame.opoint.dvx;
                            else if (token == "dvy:") stream >> frame.opoint.dvy;
                            else if (token == "oid:") stream >> frame.opoint.oid;
                            else if (token == "facing:") stream >> frame.opoint.facing;
                        }
                    } else if (token == "bdy:") {
                        if (!frame.bdys) {
                            frame.bdys = new bdy_t[5]();
                        }
                        if (frame.bdys_size < 5) {
                            bdy_t& b = frame.bdys[frame.bdys_size++];
                            while (stream >> token && token != "bdy_end:") {
                                if (token == "kind:") stream >> b.kind;
                                else if (token == "x:") stream >> b.x;
                                else if (token == "y:") stream >> b.y;
                                else if (token == "w:") stream >> b.w;
                                else if (token == "h:") stream >> b.h;
                            }
                        } else {
                            while (stream >> token && token != "bdy_end:") {}
                        }
                    } else if (token == "itr:") {
                        if (!frame.itrs) {
                            frame.itrs = new itr_t[5]();
                        }
                        if (frame.itrs_size < 5) {
                            itr_t& it = frame.itrs[frame.itrs_size++];
                            while (stream >> token && token != "itr_end:") {
                                if (token == "kind:") stream >> it.kind;
                                else if (token == "x:") stream >> it.x;
                                else if (token == "y:") stream >> it.y;
                                else if (token == "w:") stream >> it.w;
                                else if (token == "h:") stream >> it.h;
                                else if (token == "dvx:") stream >> it.dvx;
                                else if (token == "dvy:") stream >> it.dvy;
                                else if (token == "fall:") stream >> it.fall;
                                else if (token == "arest:") stream >> it.arest;
                                else if (token == "vrest:") stream >> it.vrest;
                                else if (token == "bdefend:") stream >> it.bdefend;
                                else if (token == "injury:") stream >> it.injury;
                                else if (token == "zwidth:") stream >> it.zwidth;
                                else if (token == "effect:") stream >> it.effect;
                                else if (token == "catchingact:") {
                                    stream >> it.catching_act_1 >> it.catching_act_2;
                                } else if (token == "caughtact:") {
                                    stream >> it.caught_act_1 >> it.caught_act_2;
                                }
                            }
                        } else {
                            while (stream >> token && token != "itr_end:") {}
                        }
                    }""",
    r"""                    // unclosed_subblock_frame_end_guard (NTSD weapon4/heart*.dat & Kate.dat/KateEX.dat)
                    } else if (token == "bpoint:") {
                        while (stream >> token && token != "bpoint_end:") {
                            if (token == "<frame_end>") { hit_unexpected_frame_end = true; break; }
                            if (token == "x:") stream >> frame.bpoint.x;
                            else if (token == "y:") stream >> frame.bpoint.y;
                        }
                    } else if (token == "wpoint:") {
                        while (stream >> token && token != "wpoint_end:") {
                            if (token == "<frame_end>") { hit_unexpected_frame_end = true; break; }
                            if (token == "kind:") stream >> frame.wpoint.kind;
                            else if (token == "x:") stream >> frame.wpoint.x;
                            else if (token == "y:") stream >> frame.wpoint.y;
                            else if (token == "weaponact:") stream >> frame.wpoint.weaponact;
                            else if (token == "attacking:") stream >> frame.wpoint.attacking;
                            else if (token == "cover:") stream >> frame.wpoint.cover;
                            else if (token == "dvx:") stream >> frame.wpoint.dvx;
                            else if (token == "dvy:") stream >> frame.wpoint.dvy;
                            else if (token == "dvz:") stream >> frame.wpoint.dvz;
                        }
                    } else if (token == "cpoint:") {
                        frame.cpoint.throwvx = -0x21524111;
                        while (stream >> token && token != "cpoint_end:") {
                            if (token == "<frame_end>") { hit_unexpected_frame_end = true; break; }
                            if (token == "kind:") stream >> frame.cpoint.kind;
                            else if (token == "x:") stream >> frame.cpoint.x;
                            else if (token == "y:") stream >> frame.cpoint.y;
                            else if (token == "injury:") stream >> frame.cpoint.injury;
                            else if (token == "fronthurtact:") stream >> frame.cpoint.fronthurtact;
                            else if (token == "cover:") stream >> frame.cpoint.cover;
                            else if (token == "backhurtact:") stream >> frame.cpoint.backhurtact;
                            else if (token == "vaction:") stream >> frame.cpoint.vaction;
                            else if (token == "aaction:") stream >> frame.cpoint.aaction;
                            else if (token == "jaction:") stream >> frame.cpoint.jaction;
                            else if (token == "daction:") stream >> frame.cpoint.daction;
                            else if (token == "taction:") stream >> frame.cpoint.taction;
                            else if (token == "throwvx:") stream >> frame.cpoint.throwvx;
                            else if (token == "throwvy:") stream >> frame.cpoint.throwvy;
                            else if (token == "throwvz:") stream >> frame.cpoint.throwvz;
                            else if (token == "hurtable:") stream >> frame.cpoint.hurtable;
                            else if (token == "throwinjury:") stream >> frame.cpoint.throwinjury;
                            else if (token == "decrease:") stream >> frame.cpoint.decrease;
                            else if (token == "dircontrol:") stream >> frame.cpoint.dircontrol;
                        }
                    } else if (token == "opoint:") {
                        while (stream >> token && token != "opoint_end:") {
                            if (token == "<frame_end>") { hit_unexpected_frame_end = true; break; }
                            if (token == "kind:") stream >> frame.opoint.kind;
                            else if (token == "x:") stream >> frame.opoint.x;
                            else if (token == "y:") stream >> frame.opoint.y;
                            else if (token == "action:") stream >> frame.opoint.action;
                            else if (token == "dvx:") stream >> frame.opoint.dvx;
                            else if (token == "dvy:") stream >> frame.opoint.dvy;
                            else if (token == "oid:") stream >> frame.opoint.oid;
                            else if (token == "facing:") stream >> frame.opoint.facing;
                        }
                    } else if (token == "bdy:") {
                        if (!frame.bdys) {
                            frame.bdys = new bdy_t[5]();
                        }
                        if (frame.bdys_size < 5) {
                            bdy_t& b = frame.bdys[frame.bdys_size++];
                            while (stream >> token && token != "bdy_end:") {
                                if (token == "<frame_end>") { hit_unexpected_frame_end = true; break; }
                                if (token == "kind:") stream >> b.kind;
                                else if (token == "x:") stream >> b.x;
                                else if (token == "y:") stream >> b.y;
                                else if (token == "w:") stream >> b.w;
                                else if (token == "h:") stream >> b.h;
                            }
                        } else {
                            while (stream >> token && token != "bdy_end:") {
                                if (token == "<frame_end>") { hit_unexpected_frame_end = true; break; }
                            }
                        }
                    } else if (token == "itr:") {
                        if (!frame.itrs) {
                            frame.itrs = new itr_t[5]();
                        }
                        if (frame.itrs_size < 5) {
                            itr_t& it = frame.itrs[frame.itrs_size++];
                            while (stream >> token && token != "itr_end:") {
                                if (token == "<frame_end>") { hit_unexpected_frame_end = true; break; }
                                if (token == "kind:") stream >> it.kind;
                                else if (token == "x:") stream >> it.x;
                                else if (token == "y:") stream >> it.y;
                                else if (token == "w:") stream >> it.w;
                                else if (token == "h:") stream >> it.h;
                                else if (token == "dvx:") stream >> it.dvx;
                                else if (token == "dvy:") stream >> it.dvy;
                                else if (token == "fall:") stream >> it.fall;
                                else if (token == "arest:") stream >> it.arest;
                                else if (token == "vrest:") stream >> it.vrest;
                                else if (token == "bdefend:") stream >> it.bdefend;
                                else if (token == "injury:") stream >> it.injury;
                                else if (token == "zwidth:") stream >> it.zwidth;
                                else if (token == "effect:") stream >> it.effect;
                                else if (token == "catchingact:") {
                                    stream >> it.catching_act_1 >> it.catching_act_2;
                                } else if (token == "caughtact:") {
                                    stream >> it.caught_act_1 >> it.caught_act_2;
                                }
                            }
                        } else {
                            while (stream >> token && token != "itr_end:") {
                                if (token == "<frame_end>") { hit_unexpected_frame_end = true; break; }
                            }
                        }
                    }"""
)

# 5. cipher.cpp, data_txt.cpp, background.cpp, stage.cpp, replay.cpp
patch_once(
    "src/data/cipher.cpp",
    "core/vfs_path.h",
    '#include "cipher.h"',
    '#include "cipher.h"\n#include "core/vfs_path.h"'
)
patch_once(
    "src/data/cipher.cpp",
    "resolve_vfs_path(dat_path)",
    r"""bool cipher_t::decrypt_file(const std::string& dat_path, std::string& out_plaintext) {
    std::ifstream file(dat_path, std::ios::binary);""",
    r"""bool cipher_t::decrypt_file(const std::string& dat_path, std::string& out_plaintext) {
    std::ifstream file(resolve_vfs_path(dat_path), std::ios::binary);"""
)

patch_once(
    "src/data/data_txt.cpp",
    "core/vfs_path.h",
    '#include "data_txt.h"',
    '#include "data_txt.h"\n#include "core/vfs_path.h"'
)
patch_once(
    "src/data/data_txt.cpp",
    "return resolve_vfs_path(p);",
    r"""std::string normalize_fs_path(std::string p) {
    for (char& c : p) {
        if (c == '\\') c = '/';
    }
    return p;
}""",
    r"""std::string normalize_fs_path(std::string p) {
    return resolve_vfs_path(p);
}"""
)

patch_once(
    "src/graphics/background.cpp",
    "core/vfs_path.h",
    '#include "background.h"',
    '#include "background.h"\n#include "core/vfs_path.h"'
)
patch_once(
    "src/graphics/background.cpp",
    "resolve_vfs_path(raw_dat_path)",
    "bool background_t::load_from_file(const std::string& dat_path, int32_t* inout_data_crc) {",
    "bool background_t::load_from_file(const std::string& raw_dat_path, int32_t* inout_data_crc) {\n    const std::string dat_path = resolve_vfs_path(raw_dat_path);"
)

patch_once(
    "src/app/stage.cpp",
    "core/vfs_path.h",
    '#include "app/stage.h"',
    '#include "app/stage.h"\n#include "core/vfs_path.h"'
)
patch_once(
    "src/app/stage.cpp",
    "resolve_vfs_path(raw_filepath)",
    "bool stage_manager_t::load_stages(const std::string& filepath)\n{",
    "bool stage_manager_t::load_stages(const std::string& raw_filepath)\n{\n    const std::string filepath = resolve_vfs_path(raw_filepath);"
)

patch_once(
    "src/core/replay.cpp",
    "core/vfs_path.h",
    '#include "replay.h"',
    '#include "replay.h"\n#include "core/vfs_path.h"'
)
patch_once(
    "src/core/replay.cpp",
    "resolve_vfs_path(filepath), std::ios::binary",
    "    std::ifstream in(filepath, std::ios::binary | std::ios::ate);",
    "    std::ifstream in(resolve_vfs_path(filepath), std::ios::binary | std::ios::ate);"
)

# 6. renderer.cpp: VFS path + RGB24 conversion before SDL_SetColorKey for 100% DirectDraw RGB(0,0,0) parity
patch_once(
    "src/graphics/renderer.cpp",
    "core/vfs_path.h",
    '#include "renderer.h"',
    '#include "renderer.h"\n#include "core/vfs_path.h"'
)
patch_once(
    "src/graphics/renderer.cpp",
    'resolve_vfs_path("data/ui/" + path + ".bmp")',
    r"""std::string renderer_t::normalize_path(const std::string& path) const {
    std::string norm = path;
    for (char& c : norm) {
        if (c == '\\') c = '/';
    }

    // Check if directly exists
    if (std::filesystem::exists(norm)) {
        return norm;
    }

    // Check in data/ui/
    std::string ui_bmp = "data/ui/" + norm + ".bmp";
    if (std::filesystem::exists(ui_bmp)) {
        return ui_bmp;
    }
    std::string ui_direct = "data/ui/" + norm;
    if (std::filesystem::exists(ui_direct)) {
        return ui_direct;
    }

    return norm;
}""",
    r"""std::string renderer_t::normalize_path(const std::string& path) const {
    std::error_code ec;
    std::string direct = resolve_vfs_path(path);
    if (std::filesystem::exists(direct, ec)) {
        return direct;
    }
    std::string ui_bmp = resolve_vfs_path("data/ui/" + path + ".bmp");
    if (std::filesystem::exists(ui_bmp, ec)) {
        return ui_bmp;
    }
    std::string ui_direct = resolve_vfs_path("data/ui/" + path);
    if (std::filesystem::exists(ui_direct, ec)) {
        return ui_direct;
    }
    return direct;
}"""
)

patch_once(
    "src/graphics/renderer.cpp",
    "SDL_PIXELFORMAT_RGB24",
    r"""    // Authentic DirectDraw Color Key (0x0043ee50): Pure Black RGB(0,0,0) is keyed out
    if (color_key) {
        SDL_SetColorKey(surface, SDL_TRUE, SDL_MapRGB(surface->format, 0, 0, 0));
    }""",
    r"""    // Convert indexed / 1bpp / 16bpp surfaces to RGB24 before RGB(0,0,0) color-keying (DirectDraw 0x0043ee50 parity)
    if (surface->format && surface->format->BitsPerPixel < 24) {
        SDL_Surface* rgb_surface = SDL_ConvertSurfaceFormat(surface, SDL_PIXELFORMAT_RGB24, 0);
        if (rgb_surface) {
            SDL_FreeSurface(surface);
            surface = rgb_surface;
        }
    }
    if (color_key) {
        SDL_SetColorKey(surface, SDL_TRUE, SDL_MapRGB(surface->format, 0, 0, 0));
    }"""
)

# 7. audio.h, audio.cpp, bgm.cpp (with clear_item_sounds() for edition hot-switch)
patch_once(
    "src/audio/audio.h",
    "MAX_CHANNELS = 64;",
    "    static constexpr uint32_t MAX_CHANNELS = 32;",
    "    static constexpr uint32_t MAX_CHANNELS = 64;"
)
patch_once(
    "src/audio/audio.h",
    "clear_item_sounds",
    "    static constexpr uint32_t MAX_ITEM_SOUNDS = 400;",
    "    static constexpr uint32_t MAX_ITEM_SOUNDS = 512;\n    void set_clean_kate_bgm_mode(bool enabled) { m_clean_kate_bgm = enabled; }\n    bool is_clean_kate_bgm_mode() const { return m_clean_kate_bgm; }\n    std::string get_active_kate_bgm_path() const;\n    void stop_kate_bgm();\n    void clear_item_sounds();"
)
patch_once(
    "src/audio/audio.h",
    "m_clean_kate_bgm = true;",
    "    bool m_muted = false;",
    "    bool m_muted = false;\n    bool m_clean_kate_bgm = true;"
)

patch_once(
    "src/audio/audio.cpp",
    "core/vfs_path.h",
    '#include "audio/audio.h"',
    '#include "audio/audio.h"\n#include "core/vfs_path.h"'
)
patch_once(
    "src/audio/audio.cpp",
    "is_kate_music_track_id",
    "void compute_ear_volumes(int32_t world_x, int32_t camera_x, int32_t& out_left, int32_t& out_right) {",
    r"""bool is_kate_music_track_id(uint32_t sid, std::string* out_path = nullptr) {
    if (sid >= audio_system_t::FIXED_SOUND_BASE) return false;
    const char* p = dat_loader_t::get_cached_sound_path(static_cast<int32_t>(sid));
    if (!p || p[0] == '\0') return false;
    std::string s = to_lower_posix_path(p);
    if (s == "data/m_none.wav" || s == "data/m_join.wav" || s == "data/m_ok.wav" ||
        s == "data/m_cancel.wav" || s == "data/m_pass.wav" || s == "data/m_end.wav") {
        return false;
    }
    if (s.rfind("data/m_", 0) == 0 || s.rfind("data/mn", 0) == 0 || s.rfind("data/mg", 0) == 0) {
        if (out_path) *out_path = s;
        return true;
    }
    return false;
}

void compute_ear_volumes(int32_t world_x, int32_t camera_x, int32_t& out_left, int32_t& out_right) {"""
)

patch_once(
    "src/audio/audio.cpp",
    "resolve_vfs_path(filepath)",
    r"""    std::string path = filepath;
    for (char& c : path) {
        if (c == '\\') c = '/';
    }""",
    r"""    std::string path = resolve_vfs_path(filepath);"""
)

patch_once(
    "src/audio/audio.cpp",
    "is_kate_track",
    r"""    if (m_device_id != 0) {
        SDL_LockAudioDevice(m_device_id);
    }

    // Find free channel or oldest channel
    int32_t chosen_channel = -1;
    for (uint32_t i = 0; i < MAX_CHANNELS; ++i) {
        if (!m_channels[i].active) {
            chosen_channel = static_cast<int32_t>(i);
            break;
        }
    }

    if (chosen_channel == -1) {
        chosen_channel = 0; // Preempt channel 0 if all active
    }""",
    r"""    const bool is_kate_track = is_kate_music_track_id(sound_id);
    if (is_kate_track) {
        left_gain = 100;
        right_gain = 100;
        volume = SDL_MIX_MAXVOLUME;
        get_bgm_manager().stop();
    }

    if (m_device_id != 0) {
        SDL_LockAudioDevice(m_device_id);
    }

    if (is_kate_track && m_clean_kate_bgm) {
        for (uint32_t i = 0; i < MAX_CHANNELS; ++i) {
            if (m_channels[i].active && is_kate_music_track_id(m_channels[i].sound_id)) {
                m_channels[i].active = false;
            }
        }
    }

    int32_t chosen_channel = -1;
    for (uint32_t i = 0; i < MAX_CHANNELS; ++i) {
        if (!m_channels[i].active) {
            chosen_channel = static_cast<int32_t>(i);
            break;
        }
    }

    if (chosen_channel == -1) {
        for (uint32_t i = 0; i < MAX_CHANNELS; ++i) {
            if (!is_kate_music_track_id(m_channels[i].sound_id)) {
                chosen_channel = static_cast<int32_t>(i);
                break;
            }
        }
        if (chosen_channel == -1) chosen_channel = 0;
    }"""
)

patch_once(
    "src/audio/audio.cpp",
    "clear_item_sounds",
    r"""uint32_t audio_system_t::get_active_channel_count() const
{
    uint32_t count = 0;
    for (uint32_t i = 0; i < MAX_CHANNELS; ++i) {
        if (m_channels[i].active) count++;
    }
    return count;
}""",
    r"""uint32_t audio_system_t::get_active_channel_count() const
{
    uint32_t count = 0;
    for (uint32_t i = 0; i < MAX_CHANNELS; ++i) {
        if (m_channels[i].active) count++;
    }
    return count;
}

std::string audio_system_t::get_active_kate_bgm_path() const
{
    std::string p;
    for (uint32_t i = 0; i < MAX_CHANNELS; ++i) {
        if (m_channels[i].active && is_kate_music_track_id(m_channels[i].sound_id, &p)) {
            return p;
        }
    }
    return {};
}

void audio_system_t::stop_kate_bgm()
{
    if (m_device_id != 0) {
        SDL_LockAudioDevice(m_device_id);
    }
    for (uint32_t i = 0; i < MAX_CHANNELS; ++i) {
        if (m_channels[i].active && is_kate_music_track_id(m_channels[i].sound_id)) {
            m_channels[i].active = false;
        }
    }
    if (m_device_id != 0) {
        SDL_UnlockAudioDevice(m_device_id);
    }
}

void audio_system_t::clear_item_sounds()
{
    if (m_device_id != 0) {
        SDL_LockAudioDevice(m_device_id);
    }
    for (uint32_t i = 0; i < MAX_CHANNELS; ++i) {
        if (m_channels[i].active && m_channels[i].sound_id < FIXED_SOUND_BASE) {
            m_channels[i].active = false;
            m_channels[i].pos = nullptr;
            m_channels[i].remaining = 0;
        }
    }
    for (auto it = m_samples.begin(); it != m_samples.end(); ) {
        if (it->first < FIXED_SOUND_BASE) {
            delete[] it->second.buffer;
            it = m_samples.erase(it);
        } else {
            ++it;
        }
    }
    std::memset(m_item_queued, 0, sizeof(m_item_queued));
    std::memset(m_item_left, 0, sizeof(m_item_left));
    std::memset(m_item_right, 0, sizeof(m_item_right));
    std::memset(m_last_item_pan, 0, sizeof(m_last_item_pan));
    std::memset(m_last_item_vol, 0, sizeof(m_last_item_vol));
    std::memset(m_item_play_count, 0, sizeof(m_item_play_count));
    if (m_device_id != 0) {
        SDL_UnlockAudioDevice(m_device_id);
    }
}"""
)

patch_once(
    "src/audio/audio.cpp",
    "is_kate_music_track_id(static_cast<uint32_t>(sound_id))",
    r"""void audio_system_t::queue_item_sound(int32_t world_x, int32_t camera_x, int32_t sound_id)
{
    if (sound_id < 0 || sound_id >= static_cast<int32_t>(MAX_ITEM_SOUNDS)) return;
    int32_t left = 0, right = 0;
    compute_ear_volumes(world_x, camera_x, left, right);""",
    r"""void audio_system_t::queue_item_sound(int32_t world_x, int32_t camera_x, int32_t sound_id)
{
    if (sound_id < 0 || sound_id >= static_cast<int32_t>(MAX_ITEM_SOUNDS)) return;
    int32_t left = 0, right = 0;
    if (is_kate_music_track_id(static_cast<uint32_t>(sound_id))) {
        left = 100;
        right = 100;
    } else {
        compute_ear_volumes(world_x, camera_x, left, right);
    }"""
)

patch_once(
    "src/audio/bgm.cpp",
    "__EMSCRIPTEN__",
    "#ifdef _WIN32",
    "#ifdef __EMSCRIPTEN__\n#include <emscripten.h>\n#endif\n#ifdef _WIN32"
)
patch_once(
    "src/audio/bgm.cpp",
    "window.__lf2BgmPlay",
    r"""    std::string norm = filepath;
    for (char& c : norm) {
        if (c == '\\') c = '/';
    }

    // Authentic LF2 Cache Check (0x00402020):""",
    r"""    std::string norm = filepath;
    for (char& c : norm) {
        if (c == '\\') c = '/';
    }

#ifdef __EMSCRIPTEN__
    m_current_track_path = norm;
    m_playing = true;
    m_paused = false;
    EM_ASM({
        if (window.__lf2BgmPlay) window.__lf2BgmPlay(UTF8ToString($0), $1, $2);
    }, norm.c_str(), m_volume, m_looping ? 1 : 0);
    return true;
#endif

    // Authentic LF2 Cache Check (0x00402020):"""
)
patch_once(
    "src/audio/bgm.cpp",
    "window.__lf2BgmStop",
    r"""void bgm_manager_t::stop()
{
    m_playing = false;
    m_paused = false;
    m_pcm_cursor = 0;
    m_current_track_path.clear();
}

// VERIFIED: LF2 0x00402100
void bgm_manager_t::pause()
{
    // Authentic 0x00402100: pause and rewind to origin, clearing active track cache
    m_playing = false;
    m_paused = false;
    m_pcm_cursor = 0;
    m_current_track_path.clear();
}

void bgm_manager_t::set_paused(bool paused)
{
    if (paused) {
        if (m_playing) {
            m_playing = false;
            m_paused = true;
        }
    } else {
        resume();
    }
}

void bgm_manager_t::resume()
{
    if (m_paused && m_enabled && !m_decoded_pcm.empty()) {
        m_playing = true;
        m_paused = false;
    }
}""",
    r"""void bgm_manager_t::stop()
{
#ifdef __EMSCRIPTEN__
    EM_ASM({ if (window.__lf2BgmStop) window.__lf2BgmStop(); });
#endif
    m_playing = false;
    m_paused = false;
    m_pcm_cursor = 0;
    m_current_track_path.clear();
}

// VERIFIED: LF2 0x00402100
void bgm_manager_t::pause()
{
#ifdef __EMSCRIPTEN__
    EM_ASM({ if (window.__lf2BgmStop) window.__lf2BgmStop(); });
#endif
    m_playing = false;
    m_paused = false;
    m_pcm_cursor = 0;
    m_current_track_path.clear();
}

void bgm_manager_t::set_paused(bool paused)
{
    if (paused) {
        if (m_playing) {
            m_playing = false;
            m_paused = true;
#ifdef __EMSCRIPTEN__
            EM_ASM({ if (window.__lf2BgmPause) window.__lf2BgmPause(1); });
#endif
        }
    } else {
        resume();
    }
}

void bgm_manager_t::resume()
{
#ifdef __EMSCRIPTEN__
    if (m_paused && m_enabled) {
        m_playing = true;
        m_paused = false;
        EM_ASM({ if (window.__lf2BgmPause) window.__lf2BgmPause(0); });
        return;
    }
#endif
    if (m_paused && m_enabled && !m_decoded_pcm.empty()) {
        m_playing = true;
        m_paused = false;
    }
}"""
)
patch_once(
    "src/audio/bgm.cpp",
    "window.__lf2BgmVolume",
    "void bgm_manager_t::set_volume(int32_t vol)\n{\n    m_volume = std::clamp(vol, 0, 100);\n}",
    "void bgm_manager_t::set_volume(int32_t vol)\n{\n    m_volume = std::clamp(vol, 0, 100);\n#ifdef __EMSCRIPTEN__\n    EM_ASM({ if (window.__lf2BgmVolume) window.__lf2BgmVolume($0); }, m_volume);\n#endif\n}"
)

# 8. options.cpp: Sync m_cfg with app->get_control_config() instead of overwriting P1 WASD preset!
patch_once(
    "src/app/options.cpp",
    "core/vfs_path.h",
    '#include "app/options.h"',
    '#include "app/options.h"\n#include "core/vfs_path.h"'
)
patch_once(
    "src/app/options.cpp",
    "keep_live_app_controls",
    r"""void options_ui_t::init(app_t* app) {
    if (app) {
        m_cfg = app->get_control_config();
    }
    reload_controls("data/control.txt");
    m_substate = options_substate_t::CONTROL_SETTINGS;
    m_rebind_player = -1;
    m_rebind_action_idx = -1;
    m_editing_player_name = -1;
}""",
    r"""void options_ui_t::init(app_t* app) {
    // keep_live_app_controls: load profile strings from control.txt first, then sync active app keybinds
    reload_controls(resolve_vfs_path("data/control.txt"));
    if (app) {
        m_cfg = app->get_control_config();
    }
    m_substate = options_substate_t::CONTROL_SETTINGS;
    m_rebind_player = -1;
    m_rebind_action_idx = -1;
    m_editing_player_name = -1;
}"""
)
patch_once(
    "src/app/options.cpp",
    "m_cfg = app->get_control_config(); // esc",
    r"""        if (sym == SDLK_ESCAPE) {
            if (app) {
                app->play_ui_sound(SOUND_CANCEL);
                reload_controls();
                app->change_scene(scene_t::TITLE);
            }
            return true;
        }""",
    r"""        if (sym == SDLK_ESCAPE) {
            if (app) {
                app->play_ui_sound(SOUND_CANCEL);
                m_cfg = app->get_control_config(); // esc
                app->change_scene(scene_t::TITLE);
            }
            return true;
        }"""
)
patch_once(
    "src/app/options.cpp",
    "m_cfg = app->get_control_config(); // cancel",
    r"""            // "Cancel": (660, 440, 95, 32)
            if (mx >= 660 && mx <= 755 && my >= 440 && my <= 472) {
                reload_controls();
                if (app) {
                    app->play_ui_sound(SOUND_CANCEL);
                    app->change_scene(scene_t::TITLE);
                }
                return true;
            }""",
    r"""            // "Cancel": (660, 440, 95, 32)
            if (mx >= 660 && mx <= 755 && my >= 440 && my <= 472) {
                if (app) {
                    m_cfg = app->get_control_config(); // cancel
                    app->play_ui_sound(SOUND_CANCEL);
                    app->change_scene(scene_t::TITLE);
                }
                return true;
            }"""
)

# 9. Dynamic Roster in menu.h / menu.cpp
patch_once(
    "src/app/menu.h",
    "set_dynamic_game_roster",
    "// Returns authentic roster of playable characters\nconst std::vector<roster_entry_t>& get_game_roster();",
    "constexpr uint32_t RANDOM_ROSTER_ID = 0xFFFFFFFFu;\nconst std::vector<roster_entry_t>& get_game_roster();\nvoid set_dynamic_game_roster(std::vector<roster_entry_t> roster);"
)
patch_once(
    "src/app/menu.cpp",
    "set_dynamic_game_roster",
    r"""const std::vector<roster_entry_t>& get_game_roster() {
    static const std::vector<roster_entry_t> roster = {
        { 0,  "Random",   "data/davis.dat",    "RFACE",                  "sprite/sys/davis_s.bmp" },""",
    r"""static std::vector<roster_entry_t> g_dynamic_roster;

void set_dynamic_game_roster(std::vector<roster_entry_t> roster) {
    g_dynamic_roster = std::move(roster);
}

const std::vector<roster_entry_t>& get_game_roster() {
    if (!g_dynamic_roster.empty()) {
        return g_dynamic_roster;
    }
    static const std::vector<roster_entry_t> roster = {
        { RANDOM_ROSTER_ID, "Random", "data/davis.dat", "RFACE", "sprite/sys/davis_s.bmp" },"""
)

# 10. app.h & app.cpp
patch_once(
    "src/app/app.h",
    "reload_edition_assets",
    "    // Replay Browser & playback metadata (0x0043d2c0, 0x0043dfa0, 0x0041b390)",
    r"""public:
    // Browser runtime hooks
    bool reload_edition_assets();
    void apply_p1_key_preset(int preset_id);
    int get_p1_key_preset() const { return m_p1_key_preset; }
    void set_edition_index(int idx) { m_edition_idx = idx; }
    int get_edition_index() const { return m_edition_idx; }
    void set_web_master_volume(int pct);
    int get_web_master_volume() const { return m_volume_level / 10; }
    global_t& get_mutable_world() { return m_world; }
    const background_t& get_active_background() const { return m_background; }
    uint32_t get_current_stage_id() const { return m_stage_mgr.get_current_stage_id(); }

private:
    int m_p1_key_preset{0};
    int m_edition_idx{1};
    uint8_t m_key_pressed_since_update[256]{};
    uint8_t m_key_pending_up[256]{};
    bool m_mouse_lbutton_pressed_since_update{false};
    bool m_mouse_lbutton_pending_up{false};

    // Replay Browser & playback metadata (0x0043d2c0, 0x0043dfa0, 0x0041b390)"""
)

patch_once(
    "src/app/app.cpp",
    "core/vfs_path.h",
    '#include "app.h"',
    '#include "app.h"\n#include "core/vfs_path.h"\n#ifdef __EMSCRIPTEN__\n#include <emscripten.h>\n#endif'
)
patch_once(
    "src/app/app.cpp",
    "resolve_vfs_path(path)",
    r"""bool app_control_config_t::load_from_file(const std::string& path) {
    FILE* fp = std::fopen(path.c_str(), "r");""",
    r"""bool app_control_config_t::load_from_file(const std::string& path) {
    const std::string resolved = resolve_vfs_path(path);
    FILE* fp = std::fopen(resolved.c_str(), "r");"""
)
patch_once(
    "src/app/app.cpp",
    "load_game_manifest_on_init",
    r"""    // Load authentic Player Controls from control.txt (0x00423480) and probe joysticks (0x0043bf10)
    m_control_cfg.load_from_file("data/control.txt");
    joystick_init();""",
    r"""    // Load authentic Player Controls from control.txt (0x00423480) and probe joysticks (0x0043bf10)
    m_control_cfg.load_from_file("data/control.txt");
    joystick_init();
    // load_game_manifest_on_init: populate dynamic character roster & backgrounds immediately
    if (has_game_data) {
        load_game_manifest("data/data.txt", "data/stage.dat", false);
    }"""
)

patch_once(
    "src/app/app.cpp",
    "set_dynamic_game_roster",
    r"""    m_loaded_file_count = count;
    m_data_crc = m_manifest.get_data_crc();
    m_manifest_loaded = true;
    return true;""",
    r"""    m_loaded_file_count = count;
    m_data_crc = m_manifest.get_data_crc();
    m_manifest_loaded = true;

    // Build dynamic character roster directly from data.txt TYPE_CHARACTER entries
    std::vector<roster_entry_t> dyn_roster;
    dyn_roster.push_back({ RANDOM_ROSTER_ID, "Random", "data/davis.dat", "RFACE", "sprite/sys/davis_s.bmp" });
    auto push_char = [&](const file_t* f) {
        std::string dat_p = "data/davis.dat";
        if (const auto* oe = m_manifest.find_object(static_cast<int32_t>(f->id))) {
            dat_p = oe->file;
        }
        std::string cname = (f->name[0] != '\0' && std::strcmp(f->name, "none") != 0)
            ? std::string(f->name)
            : ("ID_" + std::to_string(f->id));
        dyn_roster.push_back({ f->id, cname, dat_p, f->head, f->small });
    };
    for (uint32_t i = 0; i < count; ++i) {
        const file_t* f = m_loaded_files[i];
        if (f && f->type == TYPE_CHARACTER && f->id >= 1 && f->id <= 29) {
            push_char(f);
        }
    }
    for (uint32_t i = 0; i < count; ++i) {
        const file_t* f = m_loaded_files[i];
        if (f && f->type == TYPE_CHARACTER && f->id >= 30 && f->frames[0].next != 1000) {
            push_char(f);
        }
    }
    if (dyn_roster.size() > 1) {
        set_dynamic_game_roster(std::move(dyn_roster));
    }

    return true;"""
)

patch_once(
    "src/app/app.cpp",
    "SDLK_INSERT",
    "    case SDLK_SPACE:       return VK_LF2_SPACE;\n    case SDLK_LEFT:        return VK_LF2_LEFT;",
    "    case SDLK_SPACE:       return VK_LF2_SPACE;\n    case SDLK_INSERT:      return 0x2D;\n    case SDLK_DELETE:      return 0x2E;\n    case SDLK_HOME:        return 0x24;\n    case SDLK_END:         return 0x23;\n    case SDLK_PAGEUP:      return 0x21;\n    case SDLK_PAGEDOWN:    return 0x22;\n    case SDLK_LEFT:        return VK_LF2_LEFT;"
)

# Multi-Edition Authentic Title Screen & Mode Select:
# - m_edition_idx 1..3 (LF2_Kate): Childhood V0.91 deep-navy RGB(16,32,96) + Pikachu-Hat Kate "小鬥士(二) 之 凱特大改版" logo + Pikachu-Kate comic SLOGAN.bmp!
# - m_edition_idx 4 (NTSD 2.4): Naruto MENU_BACK + Naruto: The Setting Dawn 2.4 logo + shuriken cursor overlay over white menu words!
# - m_edition_idx 0 (Vanilla LF2 v2.0a): Official MENU_BACK + gold bilingual LF2 logo + official Marti/Starsky credits!
patch_once(
    "src/app/app.cpp",
    "mc5_title_unsel_rects",
    r"""void app_t::update_title() {
    const menu_input_triggers_t trig = poll_menu_input();

    int hovered = -1;
    if (m_mouse_x >= 275 && m_mouse_x <= 545) {
        for (int i = 0; i < 5; ++i) {
            const int y_top = 216 + i * 32;
            if (m_mouse_y >= y_top && m_mouse_y <= y_top + 26) {
                hovered = i;
                m_title_cursor = i;
                break;
            }
        }
    }

    if (trig.up || is_any_player_key_just_pressed(ctrl_action_t::UP)) {
        m_title_cursor = (m_title_cursor + 4) % 5;
        play_ui_sound(SOUND_OK);
    } else if (trig.down || is_any_player_key_just_pressed(ctrl_action_t::DOWN)) {
        m_title_cursor = (m_title_cursor + 1) % 5;
        play_ui_sound(SOUND_OK);
    }

    const bool clicked = (hovered >= 0 && is_mouse_lbutton_just_pressed());
    if (clicked || trig.attack || is_any_player_key_just_pressed(ctrl_action_t::ATTACK)) {
        play_ui_sound(SOUND_OK);
        if (m_title_cursor == 0) {
            change_scene(scene_t::MODE_SELECT);
        } else if (m_title_cursor == 1) {
            enter_net_lobby();
        } else if (m_title_cursor == 2) {
            change_scene(scene_t::OPTIONS);
            if (m_options_ui) {
                m_options_ui->set_substate(options_substate_t::CONTROL_SETTINGS);
            }
        } else if (m_title_cursor == 3) {
            change_scene(scene_t::OPTIONS);
            if (m_options_ui) {
                m_options_ui->set_substate(options_substate_t::PROFILE_SETTINGS);
            }
        }
    }

    if (trig.defend || is_any_player_key_just_pressed(ctrl_action_t::DEFEND) || is_key_just_pressed(VK_LF2_ESCAPE)) {
        play_ui_sound(SOUND_CANCEL);
        m_running = false;
    }
}

void app_t::render_title() {
    m_graphics.draw_rect(0, 0, WINDOW_WIDTH, WINDOW_HEIGHT, 18, 37, 101, 255, true);

    std::string back_path = "data/ui/MENU_BACK" + std::to_string(m_menu_bg_idx) + ".bmp";
    SDL_Texture* back_tex = m_graphics.load_texture(back_path, false);
    if (back_tex) {
        m_graphics.draw_sprite(back_tex, nullptr, 0, 0);
    }

    // Authentic Title Logo from MENU_CLIP.bmp slice 1: (0, 41, 496, 80)
    SDL_Texture* clip_tex = m_graphics.load_texture("data/ui/MENU_CLIP.bmp", true);
    if (clip_tex) {
        SDL_Rect src_logo = { 0, 41, 496, 80 };
        m_graphics.draw_sprite(clip_tex, &src_logo, 200, 70);
    } else {
        SDL_Texture* slogan_tex = m_graphics.load_texture("data/ui/SLOGAN.bmp", true);
        if (slogan_tex) {
            m_graphics.draw_sprite(slogan_tex, nullptr, 160, 40);
        }
    }

    m_graphics.draw_text("Little Fighter 2  ver 2.0a", 480, 158, 200, 220, 255, 1);

    static const char* title_items[] = {
        "Game Start",
        "Network Game",
        "Control Settings",
        "Recording Info",
        "Official Website"
    };

    SDL_Texture* words0_tex = m_graphics.load_texture("data/ui/WORDS0.bmp", true);
    SDL_Texture* words1_tex = m_graphics.load_texture("data/ui/WORDS1.bmp", true);

    for (int i = 0; i < 5; ++i) {
        int y = 220 + i * 32;
        SDL_Rect src_slice = { 0, i * 28, 251, 28 };
        if (i == m_title_cursor) {
            m_graphics.draw_rect(275, y - 4, 270, 26, 45, 75, 165, 180, true);
            m_graphics.draw_rect(275, y - 4, 270, 26, 150, 190, 255, 255, false);
            if (words0_tex) {
                m_graphics.draw_sprite(words0_tex, &src_slice, 285, y - 2);
            } else {
                m_graphics.draw_text(title_items[i], 285, y, 255, 255, 255, 1, false);
            }
        } else {
            if (words1_tex) {
                m_graphics.draw_sprite(words1_tex, &src_slice, 285, y - 2);
            } else {
                m_graphics.draw_text(title_items[i], 285, y, 140, 165, 220, 1);
            }
        }
    }

    m_graphics.draw_text("by Marti Wong, Starsky Wong", 540, 475, 120, 160, 220, 1);
    m_graphics.draw_text("1999-2008, all rights reserved", 540, 492, 120, 160, 220, 1);
    m_graphics.draw_text("http://www.LittleFighter.com", 540, 509, 120, 160, 220, 1);
}""",
    r"""void app_t::update_title() {
    const menu_input_triggers_t trig = poll_menu_input();
    const bool is_kate = (m_edition_idx >= 1 && m_edition_idx <= 3);
    const int base_y = is_kate ? 164 : 216;
    const int step_y = is_kate ? 32 : 34;

    int hovered = -1;
    if (m_mouse_x >= 250 && m_mouse_x <= 545) {
        for (int i = 0; i < 5; ++i) {
            const int y_top = base_y + i * step_y;
            if (m_mouse_y >= y_top && m_mouse_y <= y_top + 28) {
                hovered = i;
                m_title_cursor = i;
                break;
            }
        }
    }

    if (trig.up || is_any_player_key_just_pressed(ctrl_action_t::UP)) {
        m_title_cursor = (m_title_cursor + 4) % 5;
        play_ui_sound(SOUND_OK);
    } else if (trig.down || is_any_player_key_just_pressed(ctrl_action_t::DOWN)) {
        m_title_cursor = (m_title_cursor + 1) % 5;
        play_ui_sound(SOUND_OK);
    }

    const bool clicked = (hovered >= 0 && is_mouse_lbutton_just_pressed());
    if (clicked || trig.attack || is_any_player_key_just_pressed(ctrl_action_t::ATTACK)) {
        play_ui_sound(SOUND_OK);
        if (m_title_cursor == 0) {
            change_scene(scene_t::MODE_SELECT);
        } else if (m_title_cursor == 1) {
            enter_net_lobby();
        } else if (m_title_cursor == 2) {
            change_scene(scene_t::OPTIONS);
            if (m_options_ui) {
                m_options_ui->set_substate(options_substate_t::CONTROL_SETTINGS);
            }
        } else if (m_title_cursor == 3) {
            change_scene(scene_t::OPTIONS);
            if (m_options_ui) {
                m_options_ui->set_substate(options_substate_t::PROFILE_SETTINGS);
            }
        } else if (m_title_cursor == 4) {
#ifdef __EMSCRIPTEN__
            EM_ASM({ if (window.__lf2ShowKateModal) window.__lf2ShowKateModal(); });
#endif
        }
    }

    if (trig.defend || is_any_player_key_just_pressed(ctrl_action_t::DEFEND) || is_key_just_pressed(VK_LF2_ESCAPE)) {
        play_ui_sound(SOUND_CANCEL);
#ifndef __EMSCRIPTEN__
        m_running = false;
#endif
    }
}

void app_t::render_title() {
    const bool is_kate = (m_edition_idx >= 1 && m_edition_idx <= 3);
    const bool is_ntsd = (m_edition_idx == 4);

    if (is_kate) {
        // Authentic LF2_Kate V0.91 (LF2 1.9) deep-navy RGB(16, 32, 96) title screen
        m_graphics.draw_rect(0, 0, WINDOW_WIDTH, WINDOW_HEIGHT, 16, 32, 96, 255, true);
    } else {
        m_graphics.draw_rect(0, 0, WINDOW_WIDTH, WINDOW_HEIGHT, 18, 37, 101, 255, true);
        std::string back_path = "data/ui/MENU_BACK" + std::to_string(m_menu_bg_idx) + ".bmp";
        SDL_Texture* back_tex = m_graphics.load_texture(back_path, false);
        if (back_tex) {
            m_graphics.draw_sprite(back_tex, nullptr, 0, 0);
        }
    }

    SDL_Texture* clip_tex = m_graphics.load_texture("data/ui/MENU_CLIP.bmp", true);
    SDL_Texture* mc5_tex = m_graphics.load_texture("data/ui/MENU_CLIP5.bmp", true);
    if (clip_tex) {
        SDL_Rect src_logo = is_kate
            ? SDL_Rect{ 4, 32, 489, 89 }
            : (is_ntsd ? SDL_Rect{ 45, 42, 450, 78 } : SDL_Rect{ 2, 41, 492, 80 });
        const int logo_x = (WINDOW_WIDTH - src_logo.w) / 2;
        const int logo_y = is_kate ? 18 : (is_ntsd ? 38 : 48);
        m_graphics.draw_sprite(clip_tex, &src_logo, logo_x, logo_y);
    }

    const char* ed_badge = "Little Fighter 2  ver 2.0a  [Official Original]";
    uint8_t br = 205, bg_c = 228, bb = 255;
    if (m_edition_idx == 1) {
        ed_badge = "LF2_Kate Reinforced Version  [Mode 1: Classic]";
        br = 255; bg_c = 232; bb = 115;
    } else if (m_edition_idx == 2) {
        ed_badge = "LF2_Kate Reinforced Version  [Hidden .mp3 Mode I: Stage Plus]";
        br = 255; bg_c = 210; bb = 85;
    } else if (m_edition_idx == 3) {
        ed_badge = "LF2_Kate Reinforced Version  [Hidden .mp3 Mode II: 2xPlus Games]";
        br = 105; bg_c = 245; bb = 190;
    } else if (is_ntsd) {
        ed_badge = "Naruto: The Setting Dawn 2.4  [2.0a Full Roster]";
        br = 255; bg_c = 180; bb = 78;
    }
    const int badge_y = is_kate ? 132 : 158;
    const int32_t badge_x = std::max(20, (WINDOW_WIDTH - static_cast<int32_t>(std::strlen(ed_badge)) * 8) / 2);
    m_graphics.draw_rect(badge_x - 10, badge_y, static_cast<int32_t>(std::strlen(ed_badge)) * 8 + 20, 18,
                         is_ntsd ? 24 : 10, is_ntsd ? 16 : 22, is_ntsd ? 12 : 58, 205, true);
    m_graphics.draw_rect(badge_x - 10, badge_y, static_cast<int32_t>(std::strlen(ed_badge)) * 8 + 20, 18, br, bg_c, bb, 225, false);
    m_graphics.draw_text(ed_badge, badge_x, badge_y + 5, br, bg_c, bb, 1);

    static const char* title_items[] = {
        "Game Start",
        "Network Game",
        "Control Settings",
        "Recording Info",
        "Official Website"
    };

    static const SDL_Rect mc5_title_unsel_rects[5] = {
        { 41,  19, 190, 18 },
        { 24,  48, 224, 20 },
        { 18,  80, 236, 20 },
        { 29, 112, 218, 19 },
        { 20, 142, 233, 19 }
    };
    static const SDL_Rect title_sel_rects[5] = {
        { 562, 111, 190, 18 },
        { 545, 140, 224, 20 },
        { 539, 172, 236, 20 },
        { 298,   5, 218, 19 },
        { 289,  35, 233, 19 }
    };

    const int menu_start_y = is_kate ? 166 : 220;
    const int menu_step_y = is_kate ? 32 : 34;

    for (int i = 0; i < 5; ++i) {
        const int y = menu_start_y + i * menu_step_y;
        const SDL_Rect& urect = mc5_title_unsel_rects[i];
        const SDL_Rect& srect = title_sel_rects[i];
        const int draw_x = (WINDOW_WIDTH - urect.w) / 2;
        if (i == m_title_cursor) {
            if (is_ntsd) {
                m_graphics.draw_rect(254, y - 5, 286, 28, 36, 22, 12, 195, true);
                m_graphics.draw_rect(254, y - 5, 286, 28, 255, 170, 68, 240, false);
                if (mc5_tex) {
                    m_graphics.draw_sprite(mc5_tex, &urect, draw_x, y);
                }
                SDL_Texture* stex = (i < 3) ? clip_tex : mc5_tex;
                if (stex) {
                    m_graphics.draw_sprite(stex, &srect, draw_x, y);
                }
            } else {
                m_graphics.draw_rect(262, y - 5, 270, 28, 38, 72, 170, 195, true);
                m_graphics.draw_rect(262, y - 5, 270, 28, 150, 200, 255, 255, false);
                SDL_Texture* stex = (i < 3) ? clip_tex : mc5_tex;
                if (stex) {
                    m_graphics.draw_sprite(stex, &srect, draw_x, y);
                } else {
                    m_graphics.draw_text(title_items[i], draw_x, y, 255, 255, 255, 1, false);
                }
            }
        } else {
            if (mc5_tex) {
                m_graphics.draw_sprite(mc5_tex, &urect, draw_x, y);
            } else {
                m_graphics.draw_text(title_items[i], draw_x, y, 140, 165, 220, 1);
            }
        }
    }

    if (is_kate) {
        // Keaton's iconic V0.91 Pikachu-Hat Kate comic strip SLOGAN.bmp (597x132)
        SDL_Texture* slogan_tex = m_graphics.load_texture("data/ui/SLOGAN.bmp", true);
        if (slogan_tex) {
            m_graphics.draw_sprite(slogan_tex, nullptr, (WINDOW_WIDTH - 597) / 2, 340);
        }
        m_graphics.draw_text("Reinforced by: Kate Yang (Keaton, 2002-2021)", 22, 494, 255, 232, 130, 1);
        m_graphics.draw_text("LF2_Kate V0.91 Classic UI + V1.00 Full Engine", 22, 511, 150, 190, 245, 1);
        m_graphics.draw_text("by Marti Wong, Starsky Wong", 540, 494, 120, 160, 220, 1);
        m_graphics.draw_text("http://www.LittleFighter.com", 540, 511, 120, 160, 220, 1);
    } else if (is_ntsd) {
        m_graphics.draw_text("Naruto: The Setting Dawn 2.4 (NTSD Team)", 22, 494, 255, 190, 110, 1);
        m_graphics.draw_text("Powered by Little Fighter 2 ver 2.0a", 22, 511, 190, 195, 210, 1);
        m_graphics.draw_text("by Marti Wong, Starsky Wong", 540, 494, 180, 190, 210, 1);
        m_graphics.draw_text("www.ntsd.open-board.com", 540, 511, 180, 190, 210, 1);
    } else {
        m_graphics.draw_text("by Marti Wong, Starsky Wong", 540, 477, 140, 180, 235, 1);
        m_graphics.draw_text("1999-2008, all rights reserved", 540, 494, 120, 160, 220, 1);
        m_graphics.draw_text("http://www.LittleFighter.com", 540, 511, 120, 160, 220, 1);
    }
}"""
)

# Polish Mode Select per edition
patch_once(
    "src/app/app.cpp",
    "mc3_unsel_rects",
    r"""    // Authentic Title Logo from MENU_CLIP.bmp slice 1: (0, 41, 496, 80)
    SDL_Texture* clip_tex = m_graphics.load_texture("data/ui/MENU_CLIP.bmp", true);
    if (clip_tex) {
        SDL_Rect src_logo = { 0, 41, 496, 80 };
        m_graphics.draw_sprite(clip_tex, &src_logo, 200, 70);
    }

    m_graphics.draw_text("Little Fighter 2  ver 2.0a", 480, 158, 200, 220, 255, 1);

    static const char* mode_items[] = {
        "VS Mode",
        "Stage Mode",
        "1 on 1 Championship",
        "2 on 2 Championship",
        "Battle Mode",
        "Demo",
        "Playback Recording",
        "Quit"
    };

    static const SDL_Rect mc3_mode_rects[] = {
        { 32, 331, 210, 22 }, // 0: VS mode
        { 18, 358, 238, 24 }, // 1: Stage mode
        {  0, 385, 275, 23 }, // 2: 1 on 1 Championship
        {  0, 412, 275, 24 }, // 3: 2 on 2 Championship
        { 33, 438, 206, 24 }, // 4: Battle mode
        { 42, 466, 188, 23 }, // 5: Demo
        {  0, 493, 277, 25 }, // 6: Playback Recording
        { 55, 521, 165, 23 }  // 7: Quit
    };

    SDL_Texture* mc3_tex = m_graphics.load_texture("data/ui/MENU_CLIP3.bmp", true);

    for (int i = 0; i < 8; ++i) {
        int y = 205 + i * 28;
        if (i == m_mode_cursor) {
            m_graphics.draw_rect(250, y - 3, 330, 24, 45, 75, 165, 180, true);
            m_graphics.draw_rect(250, y - 3, 330, 24, 150, 190, 255, 255, false);
            if (mc3_tex) {
                m_graphics.draw_sprite(mc3_tex, &mc3_mode_rects[i], 265, y);
            } else {
                m_graphics.draw_text(mode_items[i], 265, y, 255, 255, 255, 1, false);
            }
        } else {
            if (mc3_tex) {
                m_graphics.draw_sprite(mc3_tex, &mc3_mode_rects[i], 265, y);
            } else {
                m_graphics.draw_text(mode_items[i], 265, y, 140, 165, 220, 1);
            }
        }
    }""",
    r"""    const bool is_kate = (m_edition_idx >= 1 && m_edition_idx <= 3);
    const bool is_ntsd = (m_edition_idx == 4);
    if (is_kate) {
        m_graphics.draw_rect(0, 0, WINDOW_WIDTH, WINDOW_HEIGHT, 16, 32, 96, 255, true);
    }

    SDL_Texture* clip_tex = m_graphics.load_texture("data/ui/MENU_CLIP.bmp", true);
    if (clip_tex) {
        SDL_Rect src_logo = is_kate
            ? SDL_Rect{ 4, 32, 489, 89 }
            : (is_ntsd ? SDL_Rect{ 45, 42, 450, 78 } : SDL_Rect{ 2, 41, 492, 80 });
        m_graphics.draw_sprite(clip_tex, &src_logo, (WINDOW_WIDTH - src_logo.w) / 2, is_kate ? 34 : 38);
    }

    const char* mode_sub = is_kate
        ? "LF2_Kate Reinforced Version - Select Mode"
        : (is_ntsd ? "Naruto: The Setting Dawn 2.4 - Select Mode" : "Little Fighter 2 ver 2.0a - Select Mode");
    m_graphics.draw_text(mode_sub, (WINDOW_WIDTH - static_cast<int>(std::strlen(mode_sub)) * 8) / 2, 154,
                         is_ntsd ? 255 : 200, is_ntsd ? 190 : 225, is_ntsd ? 105 : 255, 1);

    static const char* mode_items[] = {
        "VS Mode",
        "Stage Mode",
        "1 on 1 Championship",
        "2 on 2 Championship",
        "Battle Mode",
        "Demo",
        "Playback Recording",
        "Quit"
    };

    static const SDL_Rect mc3_mode_rects[] = {
        { 33, 332, 208, 20 }, // 0: VS mode (1px inset avoids NTSD alignment grid line)
        { 19, 359, 236, 22 }, // 1: Stage / Mission mode
        {  1, 386, 273, 21 }, // 2: 1 on 1 Championship / Tournament
        {  1, 413, 273, 22 }, // 3: 2 on 2 Championship / Team Tournament
        { 34, 439, 204, 22 }, // 4: Battle mode / War
        { 43, 467, 186, 21 }, // 5: Demo
        {  1, 494, 275, 23 }, // 6: Playback Recording
        { 56, 522, 163, 21 }  // 7: Quit
    };

    static const SDL_Rect mc3_unsel_rects[] = {
        {  68, 118, 165, 18 },
        {  54, 145, 194, 18 },
        {  18, 172, 266, 22 },
        {  18, 198, 266, 20 },
        {  53, 226, 193, 18 },
        {  84, 252, 134, 18 },
        { 426, 515, 256, 23 },
        {  91, 307, 119, 19 }
    };

    SDL_Texture* mc3_tex = m_graphics.load_texture("data/ui/MENU_CLIP3.bmp", true);

    for (int i = 0; i < 8; ++i) {
        int y = 202 + i * 28;
        if (i == m_mode_cursor) {
            const SDL_Rect& sr = mc3_mode_rects[i];
            int dx = (WINDOW_WIDTH - sr.w) / 2;
            if (mc3_tex) {
                m_graphics.draw_sprite(mc3_tex, &sr, dx, y);
            } else {
                m_graphics.draw_text(mode_items[i], dx, y, 255, 255, 255, 1, false);
            }
        } else {
            const SDL_Rect& ur = mc3_unsel_rects[i];
            int dx = (WINDOW_WIDTH - ur.w) / 2;
            if (mc3_tex) {
                m_graphics.draw_sprite(mc3_tex, &ur, dx, y + 2);
            } else {
                m_graphics.draw_text(mode_items[i], dx, y, 140, 165, 220, 1);
            }
        }
    }"""
)

patch_once(
    "src/app/app.cpp",
    "char_id == RANDOM_ROSTER_ID || lf2net_unlocked",
    r"""bool app_t::is_roster_entry_selectable(uint32_t char_id, bool lf2net_unlocked) {
    if (char_id == 0 || lf2net_unlocked) {
        return true;
    }
    const uint32_t band = char_id / 10;
    return (band != 3 && band != 5);
}""",
    r"""bool app_t::is_roster_entry_selectable(uint32_t char_id, bool lf2net_unlocked) {
    if (char_id == RANDOM_ROSTER_ID || lf2net_unlocked) {
        return true;
    }
    return (char_id >= 1 && char_id <= 29);
}"""
)

# Expand opoint multi-spawn buffer from 16 -> 128 for Kate ultimates (facing: 200 / facing: 1000)
patch_once(
    "src/app/app.cpp",
    "spawned_slots[128]",
    r"""            int32_t spawned_slots[16]{};
            int spawned_count = 0;

            for (int k = 0; k < count && spawned_count < 16; ++k) {""",
    r"""            int32_t spawned_slots[128]{};
            int spawned_count = 0;

            for (int k = 0; k < count && spawned_count < 128; ++k) {"""
)

app_cpp = read_norm("src/app/app.cpp")
if "bool app_t::reload_edition_assets()" not in app_cpp:
    idx_ns = app_cpp.rfind("} // namespace lf2")
    assert idx_ns != -1
    extra_methods = r"""
bool app_t::reload_edition_assets() {
    get_audio_system().stop_all();
    get_audio_system().clear_item_sounds();
    get_bgm_manager().stop();
    m_graphics.clear_textures();
    std::memset(m_world.is_object_exists, 0, sizeof(m_world.is_object_exists));
    std::memset(m_fighters, 0, sizeof(m_fighters));
    for (uint32_t i = 0; i < MAX_OBJECTS; ++i) {
        m_world.objects[i] = &m_fighters[i];
    }
    m_num_fighters = 0;
    const int saved_preset = m_p1_key_preset;
    m_control_cfg.load_from_file("data/control.txt");
    apply_p1_key_preset(saved_preset);
    const bool ok = load_game_manifest("data/data.txt", "data/stage.dat", false);
    if (get_audio_system().is_initialized()) {
        get_audio_system().load_sound(SOUND_JOIN, "data/m_join.wav");
        get_audio_system().load_sound(SOUND_OK, "data/m_ok.wav");
        get_audio_system().load_sound(SOUND_CANCEL, "data/m_cancel.wav");
        get_audio_system().load_sound(SOUND_PASS, "data/m_pass.wav");
        get_audio_system().load_sound(SOUND_END, "data/m_end.wav");
        get_audio_system().preload_fixed_battle_sounds();
    }
    for (int i = 0; i < 8; ++i) {
        m_slots[i] = char_slot_ui_t{};
    }
    m_char_phase = char_select_phase_t::PLAYERS;
    m_modal_cpu_open = false;
    m_in_battle = false;
    m_battle_paused = false;
    if (m_options_ui) {
        m_options_ui->init(this);
    }
    change_scene(scene_t::TITLE);
    reset_input();
    m_running = true;
    return ok;
}

void app_t::apply_p1_key_preset(int preset_id) {
    m_p1_key_preset = preset_id;
    if (preset_id == 0) {
        m_control_cfg.players[0].device = 0;
        m_control_cfg.players[0].keys[1] = 'W';
        m_control_cfg.players[0].keys[2] = 'S';
        m_control_cfg.players[0].keys[3] = 'A';
        m_control_cfg.players[0].keys[4] = 'D';
        m_control_cfg.players[0].keys[5] = 'J';
        m_control_cfg.players[0].keys[6] = 'K';
        m_control_cfg.players[0].keys[7] = 'L';
        m_control_cfg.players[1].device = 0;
        m_control_cfg.players[1].keys[1] = VK_LF2_UP;
        m_control_cfg.players[1].keys[2] = VK_LF2_DOWN;
        m_control_cfg.players[1].keys[3] = VK_LF2_LEFT;
        m_control_cfg.players[1].keys[4] = VK_LF2_RIGHT;
        m_control_cfg.players[1].keys[5] = VK_LF2_NUMPAD1;
        m_control_cfg.players[1].keys[6] = VK_LF2_NUMPAD2;
        m_control_cfg.players[1].keys[7] = VK_LF2_NUMPAD3;
    } else if (preset_id == 1) {
        m_control_cfg.players[0].device = 0;
        m_control_cfg.players[0].keys[1] = VK_LF2_UP;
        m_control_cfg.players[0].keys[2] = VK_LF2_DOWN;
        m_control_cfg.players[0].keys[3] = VK_LF2_LEFT;
        m_control_cfg.players[0].keys[4] = VK_LF2_RIGHT;
        m_control_cfg.players[0].keys[5] = 'Z';
        m_control_cfg.players[0].keys[6] = 'X';
        m_control_cfg.players[0].keys[7] = 'C';
    } else {
        m_control_cfg.load_from_file("data/control.txt");
    }
    if (m_options_ui) {
        m_options_ui->get_config() = m_control_cfg;
    }
    reset_input();
}

void app_t::set_web_master_volume(int pct) {
    pct = std::clamp(pct, 0, 100);
    m_volume_level = pct * 10;
    get_audio_system().set_mute(pct == 0);
    get_audio_system().set_master_volume((pct * SDL_MIX_MAXVOLUME) / 100);
    get_bgm_manager().set_volume(pct);
}
"""
    app_cpp = app_cpp[:idx_ns] + extra_methods + "\n" + app_cpp[idx_ns:]
    write_file("src/app/app.cpp", app_cpp)
    print("[OK] Added reload_edition_assets, apply_p1_key_preset & set_web_master_volume to app.cpp")


patch_once(
    "src/app/app.cpp",
    "m_key_pressed_since_update",
    r"""void app_t::on_key_down(uint8_t vk) {
    m_key_states[vk] = 'd';""",
    r"""void app_t::on_key_down(uint8_t vk) {
    if (m_key_states[vk] != 'd') {
        m_key_pressed_since_update[vk] = 1;
    }
    m_key_pending_up[vk] = 0;
    m_key_states[vk] = 'd';"""
)

patch_once(
    "src/app/app.cpp",
    "defer_subtick_key_up",
    r"""void app_t::on_key_up(uint8_t vk) {
    m_key_states[vk] = 'u';
}""",
    r"""void app_t::on_key_up(uint8_t vk) {
    // defer_subtick_key_up
    if (m_key_pressed_since_update[vk]) {
        m_key_pending_up[vk] = 1;
    } else {
        m_key_states[vk] = 'u';
    }
}"""
)

patch_once(
    "src/app/app.cpp",
    "event.key.repeat != 0",
    r"""        case SDL_KEYDOWN: {
            if (event.key.keysym.sym == SDLK_RETURN && (SDL_GetModState() & KMOD_ALT)) {""",
    r"""        case SDL_KEYDOWN: {
            if (event.key.repeat != 0) {
                break;
            }
            if (event.key.keysym.sym == SDLK_RETURN && (SDL_GetModState() & KMOD_ALT)) {"""
)

patch_once(
    "src/app/app.cpp",
    "m_mouse_lbutton_pressed_since_update",
    r"""        case SDL_MOUSEBUTTONDOWN:
            if (event.button.button == SDL_BUTTON_LEFT) {
                m_mouse_lbutton = 1;
            } else if (event.button.button == SDL_BUTTON_RIGHT) {
                m_mouse_rbutton = 1;
            }
            break;

        case SDL_MOUSEBUTTONUP:
            if (event.button.button == SDL_BUTTON_LEFT) {
                m_mouse_lbutton = 0;
            } else if (event.button.button == SDL_BUTTON_RIGHT) {
                m_mouse_rbutton = 0;
            }
            break;""",
    r"""        case SDL_MOUSEBUTTONDOWN:
            if (event.button.button == SDL_BUTTON_LEFT) {
                if (m_mouse_lbutton == 0) {
                    m_mouse_lbutton_pressed_since_update = true;
                }
                m_mouse_lbutton_pending_up = false;
                m_mouse_lbutton = 1;
            } else if (event.button.button == SDL_BUTTON_RIGHT) {
                m_mouse_rbutton = 1;
            }
            break;

        case SDL_MOUSEBUTTONUP:
            if (event.button.button == SDL_BUTTON_LEFT) {
                if (m_mouse_lbutton_pressed_since_update) {
                    m_mouse_lbutton_pending_up = true;
                } else {
                    m_mouse_lbutton = 0;
                }
            } else if (event.button.button == SDL_BUTTON_RIGHT) {
                m_mouse_rbutton = 0;
            }
            break;"""
)

patch_once(
    "src/app/app.cpp",
    "flush_subtick_pending_ups",
    r"""    std::memcpy(m_prev_key_states, m_key_states, sizeof(m_key_states));
    m_prev_mouse_lbutton = m_mouse_lbutton;
}""",
    r"""    std::memcpy(m_prev_key_states, m_key_states, sizeof(m_key_states));
    m_prev_mouse_lbutton = m_mouse_lbutton;
    // flush_subtick_pending_ups: release keys/clicks that went down+up within a single <33ms tick
    for (int k = 0; k < 256; ++k) {
        m_key_pressed_since_update[k] = 0;
        if (m_key_pending_up[k]) {
            m_key_states[k] = 'u';
            m_key_pending_up[k] = 0;
        }
    }
    m_mouse_lbutton_pressed_since_update = false;
    if (m_mouse_lbutton_pending_up) {
        m_mouse_lbutton = 0;
        m_mouse_lbutton_pending_up = false;
    }
}"""
)


# Stop lingering Music1.dat WAV track on any scene exit/transition away from BATTLE
patch_once(
    "src/app/app.cpp",
    "stop_kate_bgm_on_scene_change",
    r"""void app_t::change_scene(scene_t next_scene) {
    m_scene = next_scene;
    m_in_battle = (m_scene == scene_t::BATTLE);""",
    r"""void app_t::change_scene(scene_t next_scene) {
    // stop_kate_bgm_on_scene_change
    if (next_scene != scene_t::BATTLE) {
        get_audio_system().stop_kate_bgm();
    }
    m_scene = next_scene;
    m_in_battle = (m_scene == scene_t::BATTLE);"""
)

# Normalize >=100 direct stage choice when manually cycling in CHAR_SELECT
patch_once(
    "src/app/app.cpp",
    "norm_direct_stage_choice",
    r"""    if (m_selected_mode == MODE_STAGE) {
        m_selected_stage_choice = (m_selected_stage_choice + dir + 6) % 6;
        return;
    }""",
    r"""    if (m_selected_mode == MODE_STAGE) {
        // norm_direct_stage_choice
        const int32_t base_c = (m_selected_stage_choice >= 100)
            ? std::clamp((m_selected_stage_choice - 100) / 10, 0, 5)
            : m_selected_stage_choice;
        m_selected_stage_choice = (base_c + dir + 6) % 6;
        return;
    }"""
)

# Authentic 0x0041C920 Stage Background by 0-based declaration index (m_backgrounds[1..6] -> Stage 1 = Lion Forest!)
# + direct sub-stage jump support (e.g. stage_choice = 146 -> stage_id = 46 Stage 5-7 Articuno&Dragonite!)
patch_once(
    "src/app/app.cpp",
    "authentic_stage_bg_by_declaration_index",
    r"""        uint32_t stage_id = static_cast<uint32_t>(std::clamp(m_selected_stage_choice, 0, 5) * 10);
        if (stage_id == 0 && !m_stage_mgr.get_stage(0) && m_stage_mgr.get_stage(1)) {
            stage_id = 1;
        }
        m_is_survival_stage = (stage_id >= 50);

        const int32_t stage_bg_id = std::clamp(m_selected_stage_choice, 0, 5) + 1;
        if (const background_t* st_bg = find_background(stage_bg_id)) {
            m_background = *st_bg;
            m_stage_loaded = true;
            m_camera.set_stage_width(m_background.width);
        }""",
    r"""        // authentic_stage_bg_by_declaration_index (0x0041C920): Stage 1..5 & Survival use lines 2..7 (indices 1..6) of <background>!
        uint32_t stage_id = (m_selected_stage_choice >= 100)
            ? static_cast<uint32_t>(m_selected_stage_choice - 100)
            : static_cast<uint32_t>(std::clamp(m_selected_stage_choice, 0, 5) * 10);
        if (stage_id == 0 && !m_stage_mgr.get_stage(0) && m_stage_mgr.get_stage(1)) {
            stage_id = 1;
        }
        m_is_survival_stage = (stage_id >= 50);

        const size_t stage_bg_idx = static_cast<size_t>(std::clamp(static_cast<int32_t>(stage_id / 10), 0, 5) + 1);
        if (stage_bg_idx < m_backgrounds.size()) {
            m_background = m_backgrounds[stage_bg_idx];
            m_stage_loaded = true;
            m_camera.set_stage_width(m_background.width);
        } else if (const background_t* st_bg = find_background(static_cast<int32_t>(stage_bg_idx))) {
            m_background = *st_bg;
            m_stage_loaded = true;
            m_camera.set_stage_width(m_background.width);
        }"""
)

# Authentic cross-stage progression (e.g. Stage 1-5 cur_sid=4 -> Stage 2-1 next_sid=10 with background & BGM switch!)
patch_once(
    "src/app/app.cpp",
    "cross_major_stage_progression",
    r"""                } else if (m_stage_mgr.get_stage(cur_sid + 1) != nullptr) {
                    // Advance to next substage (e.g. 1-1 -> 1-2) with 0x00436fc0 vitals recovery & cleanup
                    m_stage_clear_timer = 70;
                    m_stage_go_indicator = false;
                    auto players = collect_players();
                    m_survival_mgr.apply_wave_clear_vitals(players);
                    for (object_t* pl : players) {
                        pl->x = 50 + lf2_random(0x10d, 30);
                        pl->x_position = static_cast<double>(pl->x);
                    }
                    for (uint32_t i = 0; i < MAX_OBJECTS; ++i) {
                        if (m_world.objects[i]) {
                            m_world.objects[i]->ai_target_x = -1000;
                            m_world.objects[i]->ai_target_z = -1000;
                        }
                    }
                    int32_t clone_counts[20]{};
                    for (uint32_t i = 20; i < MAX_OBJECTS; ++i) {
                        if (m_world.is_object_exists[i] == 0 || !m_world.objects[i] || !m_world.objects[i]->file) continue;
                        object_t* obj = m_world.objects[i];
                        if (obj->file->type < 1 || obj->weapon_type < 0) {
                            int32_t co = obj->clone;
                            if (co >= 0 && co < 20) {
                                if (clone_counts[co] >= 2) m_world.is_object_exists[i] = 0;
                                else clone_counts[co]++;
                            }
                        } else {
                            m_world.is_object_exists[i] = 0;
                        }
                    }
                    m_camera.x = 0;
                    m_camera_vx = 0;
                    m_stage_mgr.start_stage(cur_sid + 1, &m_world);
                    if (const stage_phase_t* p0 = m_stage_mgr.get_current_phase()) {
                        m_stage_player_x_bound = (p0->bound > 0) ? p0->bound : 0;
                        m_stage_camera_bound = (p0->bound > 794) ? (p0->bound - 794) : 0;
                    }
                    m_stage_banner_timer = 70;
                } else {""",
    r"""                } else {
                    // cross_major_stage_progression: advance cur_sid + 1 (1-1->1-2) OR next major stage ((cur_sid/10)+1)*10 (1-5->2-1)
                    uint32_t next_sid = cur_sid + 1;
                    if (m_stage_mgr.get_stage(next_sid) == nullptr) {
                        const uint32_t next_major = ((cur_sid / 10u) + 1u) * 10u;
                        if (next_major < 50u && m_stage_mgr.get_stage(next_major) != nullptr) {
                            next_sid = next_major;
                        }
                    }
                    if (m_stage_mgr.get_stage(next_sid) != nullptr) {
                        m_stage_clear_timer = 70;
                        m_stage_go_indicator = false;
                        auto players = collect_players();
                        m_survival_mgr.apply_wave_clear_vitals(players);
                        for (object_t* pl : players) {
                            pl->x = 50 + lf2_random(0x10d, 30);
                            pl->x_position = static_cast<double>(pl->x);
                        }
                        for (uint32_t i = 0; i < MAX_OBJECTS; ++i) {
                            if (m_world.objects[i]) {
                                m_world.objects[i]->ai_target_x = -1000;
                                m_world.objects[i]->ai_target_z = -1000;
                            }
                        }
                        int32_t clone_counts[20]{};
                        for (uint32_t i = 20; i < MAX_OBJECTS; ++i) {
                            if (m_world.is_object_exists[i] == 0 || !m_world.objects[i] || !m_world.objects[i]->file) continue;
                            object_t* obj = m_world.objects[i];
                            if (obj->file->type < 1 || obj->weapon_type < 0) {
                                int32_t co = obj->clone;
                                if (co >= 0 && co < 20) {
                                    if (clone_counts[co] >= 2) m_world.is_object_exists[i] = 0;
                                    else clone_counts[co]++;
                                }
                            } else {
                                m_world.is_object_exists[i] = 0;
                            }
                        }
                        if ((next_sid / 10u) != (cur_sid / 10u)) {
                            const size_t next_bg_idx = static_cast<size_t>(std::clamp(static_cast<int32_t>(next_sid / 10u), 0, 5) + 1);
                            if (next_bg_idx < m_backgrounds.size()) {
                                m_background = m_backgrounds[next_bg_idx];
                                m_camera.set_stage_width(m_background.width);
                                m_stage_mgr.set_bg_bounds(m_background.width, m_background.zboundary_min, m_background.zboundary_max);
                            }
                        }
                        if (const stage_definition_t* st_next = m_stage_mgr.get_stage(next_sid)) {
                            if (!st_next->phases.empty() && !st_next->phases[0].music.empty()) {
                                get_bgm_manager().play(st_next->phases[0].music);
                            } else if ((next_sid / 10u) != (cur_sid / 10u)) {
                                get_bgm_manager().on_stage_start(static_cast<int>(next_sid / 10u + 1u));
                            }
                        }
                        m_camera.x = 0;
                        m_camera_vx = 0;
                        m_stage_mgr.start_stage(next_sid, &m_world);
                        if (const stage_phase_t* p0 = m_stage_mgr.get_current_phase()) {
                            m_stage_player_x_bound = (p0->bound > 0) ? p0->bound : 0;
                            m_stage_camera_bound = (p0->bound > 794) ? (p0->bound - 794) : 0;
                        }
                        m_stage_banner_timer = 70;
                    } else {
                        // Final stage cleared
                        m_stage_clear_timer = 100;
                        m_round_counter++;
                    }
                }
                if (false) {"""
)


patch_once(
    "src/app/app.h",
    "std::clamp(choice, 100, 199)",
    "    void set_selected_stage_choice(int32_t choice) { m_selected_stage_choice = std::clamp(choice, 0, 5); }",
    "    void set_selected_stage_choice(int32_t choice) { m_selected_stage_choice = (choice >= 100) ? std::clamp(choice, 100, 199) : std::clamp(choice, 0, 5); }"
)


# Authentic 0x0041B5D0 Stage Phase Clear: only TYPE_CHARACTER (type 0) counts as living enemies
patch_once(
    "src/app/app.cpp",
    "stage_enemies_only_type_character",
    r"""            for (uint32_t i = 10; i < MAX_OBJECTS; ++i) {
                if (m_world.is_object_exists[i] && m_world.objects[i] &&
                    m_world.objects[i]->team == 5 && m_world.objects[i]->hp > 0) {""",
    r"""            for (uint32_t i = 10; i < MAX_OBJECTS; ++i) {
                // stage_enemies_only_type_character
                if (m_world.is_object_exists[i] && m_world.objects[i] &&
                    m_world.objects[i]->file && m_world.objects[i]->file->type == TYPE_CHARACTER &&
                    m_world.objects[i]->team == 5 && m_world.objects[i]->hp > 0) {"""
)

patch_once(
    "src/app/stage.cpp",
    "stage_mgr_enemies_only_type_character",
    r"""    for (uint32_t i = 10; i < MAX_OBJECTS; ++i) {
        if (world->is_object_exists[i] && world->objects[i] &&
            world->objects[i]->team == 5 && world->objects[i]->hp > 0) {""",
    r"""    for (uint32_t i = 10; i < MAX_OBJECTS; ++i) {
        // stage_mgr_enemies_only_type_character
        if (world->is_object_exists[i] && world->objects[i] &&
            (!world->objects[i]->file || world->objects[i]->file->type == TYPE_CHARACTER) &&
            world->objects[i]->team == 5 && world->objects[i]->hp > 0) {"""
)

# 11. Write main_web.cpp (exposing activeBgId, activeBgName, activeBgWidth, stageId for QA verification!)
write_file("src/app/main_web.cpp", r"""#include "app.h"
#include "audio/audio.h"
#include "audio/bgm.h"
#include <iostream>
#include <sstream>
#include <string>
#include <memory>

#ifdef __EMSCRIPTEN__
#include <emscripten.h>
#else
#define EMSCRIPTEN_KEEPALIVE
#endif

namespace {

std::unique_ptr<lf2::app_t> g_app;
uint32_t g_last_time = 0;
std::string g_state_json_buf;

void web_frame_step(void*) {
    if (!g_app) return;
    g_app->process_events();

    const uint32_t step = (g_app->is_in_battle() && g_app->is_fast_forward())
        ? lf2::TICK_STEP_MENU_MS
        : lf2::TICK_STEP_BATTLE_MS;

    uint32_t now = SDL_GetTicks();
    if (now - g_last_time > lf2::MAX_ACCUMULATOR_LAG_MS) {
        g_last_time = now - lf2::MAX_ACCUMULATOR_LAG_MS;
    }

    bool updated = false;
    while (now - g_last_time >= step) {
        g_last_time += step;
        g_app->update();
        updated = true;
    }
    if (updated) {
        g_app->render();
    }
}

std::string json_escape(const std::string& s) {
    std::string out;
    out.reserve(s.size() + 8);
    for (unsigned char c : s) {
        if (c == '"') out += "\\\"";
        else if (c == '\\') out += "\\\\";
        else if (c < 32) out += ' ';
        else out += static_cast<char>(c);
    }
    return out;
}

} // namespace

extern "C" {

EMSCRIPTEN_KEEPALIVE void lf2_web_unlock_lf2net() {
    if (!g_app) return;
    g_app->set_cheat_flags(true, true);
    g_app->play_ui_sound(lf2::SOUND_PASS);
}

EMSCRIPTEN_KEEPALIVE void lf2_web_toggle_hitbox_debug() {
    if (!g_app) return;
    const bool next = !g_app->is_frame_debugger_active();
    g_app->set_frame_debugger_active(next);
}

EMSCRIPTEN_KEEPALIVE void lf2_web_set_clean_bgm(int enabled) {
    lf2::get_audio_system().set_clean_kate_bgm_mode(enabled != 0);
}

EMSCRIPTEN_KEEPALIVE void lf2_web_set_edition_index(int idx) {
    if (!g_app) return;
    g_app->set_edition_index(idx);
}

EMSCRIPTEN_KEEPALIVE int lf2_web_reload_edition() {
    if (!g_app) return 0;
    const bool ok = g_app->reload_edition_assets();
    g_last_time = SDL_GetTicks();
    g_app->render();
    return ok ? 1 : 0;
}

EMSCRIPTEN_KEEPALIVE void lf2_web_set_p1_preset(int preset_id) {
    if (!g_app) return;
    g_app->apply_p1_key_preset(preset_id);
}

EMSCRIPTEN_KEEPALIVE void lf2_web_set_master_volume(int pct) {
    if (!g_app) return;
    g_app->set_web_master_volume(pct);
}

EMSCRIPTEN_KEEPALIVE void lf2_web_test_sound() {
    if (!g_app) return;
    g_app->play_ui_sound(lf2::SOUND_PASS);
    if (!g_app->is_in_battle() && lf2::get_audio_system().get_active_kate_bgm_path().empty()) {
        if (!lf2::get_bgm_manager().is_playing()) {
            lf2::get_bgm_manager().play_track(lf2::BGM_TRACK_MAIN);
        }
    }
}

EMSCRIPTEN_KEEPALIVE void lf2_web_refill_mp() {
    if (!g_app) return;
    auto& world = g_app->get_mutable_world();
    for (int i = 0; i < 8; ++i) {
        if (world.is_object_exists[i] && world.objects[i]) {
            if (world.objects[i]->hp > 0 && world.objects[i]->hp < 500) {
                world.objects[i]->hp = 500;
                world.objects[i]->dark_hp = 500;
            }
            world.objects[i]->mp = 500;
        }
    }
    g_app->play_ui_sound(lf2::SOUND_JOIN);
}

EMSCRIPTEN_KEEPALIVE void lf2_web_trigger_p1_frame(int frame_id, int facing) {
    if (!g_app || frame_id < 0 || frame_id >= static_cast<int>(lf2::MAX_FRAMES)) return;
    auto& world = g_app->get_mutable_world();
    if (world.is_object_exists[0] && world.objects[0]) {
        auto* o = world.objects[0];
        o->mp = 500;
        if (o->hp < 200) { o->hp = 500; o->dark_hp = 500; }
        if (facing == 0 || facing == 1) o->facing = static_cast<uint8_t>(facing);
        o->frame_id1 = static_cast<uint32_t>(frame_id);
        o->wait_counter = 0;
    }
}

EMSCRIPTEN_KEEPALIVE void lf2_web_send_vk(int vk, int is_down) {
    if (!g_app || vk < 0 || vk > 255) return;
    if (is_down) {
        g_app->send_vk_down(static_cast<uint8_t>(vk));
    } else {
        g_app->send_vk_up(static_cast<uint8_t>(vk));
    }
}

EMSCRIPTEN_KEEPALIVE void lf2_web_quick_vs(int p1_char_id, int p2_char_id, int bg_id) {
    if (!g_app) return;
    g_app->set_cheat_flags(true, true);
    const auto& roster = lf2::get_game_roster();
    auto find_ridx = [&](int cid) -> int {
        for (size_t i = 1; i < roster.size(); ++i) {
            if (static_cast<int>(roster[i].id) == cid) return static_cast<int>(i);
        }
        return 1;
    };
    for (int i = 0; i < 8; ++i) {
        g_app->set_slot_config(i, false, false, 1, 1);
    }
    g_app->set_slot_config(0, true, true, find_ridx(p1_char_id), 1);
    g_app->set_slot_config(1, true, false, find_ridx(p2_char_id), 2);
    g_app->set_selected_mode(lf2::MODE_VS);
    g_app->set_selected_bg_id(bg_id);
    g_app->change_scene(lf2::scene_t::LOADING);
}

EMSCRIPTEN_KEEPALIVE void lf2_web_quick_stage(int p1_char_id, int stage_choice) {
    if (!g_app) return;
    g_app->set_cheat_flags(true, true);
    const auto& roster = lf2::get_game_roster();
    int ridx = 1;
    for (size_t i = 1; i < roster.size(); ++i) {
        if (static_cast<int>(roster[i].id) == p1_char_id) {
            ridx = static_cast<int>(i);
            break;
        }
    }
    for (int i = 0; i < 8; ++i) {
        g_app->set_slot_config(i, false, false, 1, 1);
    }
    g_app->set_slot_config(0, true, true, ridx, 1);
    g_app->set_selected_mode(lf2::MODE_STAGE);
    g_app->set_selected_stage_choice(stage_choice);
    g_app->change_scene(lf2::scene_t::LOADING);
}

EMSCRIPTEN_KEEPALIVE const char* lf2_web_get_state_json() {
    if (!g_app) return "{}";
    std::ostringstream ss;
    const auto& roster = lf2::get_game_roster();
    const auto& world = g_app->get_world();
    int active_objs = 0;
    for (uint32_t i = 0; i < lf2::MAX_OBJECTS; ++i) {
        if (world.is_object_exists[i]) active_objs++;
    }
    const auto& audio = lf2::get_audio_system();
    const auto& bgm = lf2::get_bgm_manager();
    const auto& cfg = g_app->get_control_config();
    const auto& abg = g_app->get_active_background();
    ss << "{";
    ss << "\"scene\":" << static_cast<int>(g_app->get_scene()) << ",";
    ss << "\"editionIdx\":" << g_app->get_edition_index() << ",";
    ss << "\"p1Preset\":" << g_app->get_p1_key_preset() << ",";
    ss << "\"p1UpVk\":" << cfg.players[0].keys[1] << ",";
    ss << "\"inBattle\":" << (g_app->is_in_battle() ? "true" : "false") << ",";
    ss << "\"stageId\":" << g_app->get_current_stage_id() << ",";
    ss << "\"activeBgId\":" << abg.id << ",";
    ss << "\"activeBgName\":\"" << json_escape(abg.name) << "\",";
    ss << "\"activeBgWidth\":" << abg.width << ",";
    ss << "\"loadedFiles\":" << g_app->get_loaded_file_count() << ",";
    ss << "\"rosterCount\":" << roster.size() << ",";
    ss << "\"bgCount\":" << g_app->get_backgrounds().size() << ",";
    ss << "\"lf2net\":" << (g_app->is_lf2net_unlocked() ? "true" : "false") << ",";
    ss << "\"hitboxDebug\":" << (g_app->is_frame_debugger_active() ? "true" : "false") << ",";
    ss << "\"cleanBgm\":" << (audio.is_clean_kate_bgm_mode() ? "true" : "false") << ",";
    ss << "\"masterVol\":" << g_app->get_web_master_volume() << ",";
    ss << "\"activeAudioCh\":" << audio.get_active_channel_count() << ",";
    ss << "\"loadedSounds\":" << audio.get_loaded_count() << ",";
    ss << "\"kateBgm\":\"" << json_escape(audio.get_active_kate_bgm_path()) << "\",";
    ss << "\"wmaBgm\":\"" << json_escape(bgm.get_current_track_path()) << "\",";
    ss << "\"wmaPlaying\":" << (bgm.is_playing() ? "true" : "false") << ",";
    ss << "\"activeObjects\":" << active_objs << ",";
    ss << "\"cameraX\":" << g_app->get_camera().x << ",";
    ss << "\"battleElapsed\":" << g_app->get_battle_elapsed() << ",";
    ss << "\"fighters\":[";
    bool first = true;
    for (int i = 0; i < 8; ++i) {
        if (world.is_object_exists[i] && world.objects[i] && world.objects[i]->file) {
            if (!first) ss << ",";
            first = false;
            const auto* o = world.objects[i];
            ss << "{\"slot\":" << i
               << ",\"id\":" << o->file->id
               << ",\"name\":\"" << json_escape(o->file->name) << "\""
               << ",\"hp\":" << o->hp
               << ",\"mp\":" << o->mp
               << ",\"x\":" << o->x
               << ",\"y\":" << o->y
               << ",\"z\":" << o->z
               << ",\"facing\":" << static_cast<int>(o->facing)
               << ",\"frame\":" << o->frame_id1
               << "}";
        }
    }
    ss << "],\"spawnedSample\":[";
    bool first_s = true;
    int shown = 0;
    for (uint32_t i = 8; i < lf2::MAX_OBJECTS && shown < 20; ++i) {
        if (world.is_object_exists[i] && world.objects[i] && world.objects[i]->file) {
            if (!first_s) ss << ",";
            first_s = false;
            shown++;
            const auto* o = world.objects[i];
            ss << "{\"slot\":" << i
               << ",\"id\":" << o->file->id
               << ",\"name\":\"" << json_escape(o->file->name) << "\""
               << ",\"hp\":" << o->hp
               << ",\"x\":" << o->x
               << ",\"frame\":" << o->frame_id1
               << "}";
        }
    }
    ss << "]}";
    g_state_json_buf = ss.str();
    return g_state_json_buf.c_str();
}

} // extern "C"

int main(int argc, char* argv[]) {
    (void)argc;
    (void)argv;
    g_app = std::make_unique<lf2::app_t>();
    if (!g_app->init(lf2::WINDOW_WIDTH, lf2::WINDOW_HEIGHT, false, false)) {
        std::cerr << "[LF2 Web] Failed to initialize app_t!" << std::endl;
        return 1;
    }
    g_app->apply_p1_key_preset(0);
    g_app->set_web_master_volume(85);
    g_last_time = SDL_GetTicks();
    g_app->render();

#ifdef __EMSCRIPTEN__
    emscripten_set_main_loop_arg(web_frame_step, nullptr, 0, 1);
#else
    g_app->run();
#endif
    return 0;
}
""")
print("[ALL PATCHES DONE]")

import apply_phase3_patches
import apply_phase4_patches
import apply_phase5_patches
import apply_phase6_patches
import apply_phase7_patches

from qa_stage_patches import apply as apply_stage_fixes
apply_stage_fixes(LIFTED)
import apply_hud_patches
import apply_skill_patches
import apply_online_patches
import apply_rematch_patches
