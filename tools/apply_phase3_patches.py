import os
from pathlib import Path

LIFTED = Path(__file__).resolve().parents[1] / "LF2-decomp" / "lifted"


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
        print(f"[SKIP-P3] {rel} already patched ({marker})")
        return
    assert old in txt, f"[P3] Failed to find patch target in {rel}:\n{old[:300]}"
    txt = txt.replace(old, new, 1)
    write_file(rel, txt)
    print(f"[OK-P3] Patched {rel} ({marker})")

# ==============================================================================
# P3-1. Fault-Tolerant fscanf-Parity .dat Token Scanner (src/data/dat_loader.cpp)
# Fixes Firen (#3) jump/skills + 21 broken .dat files across Kate & NTSD 2.4
# ==============================================================================
write_file("src/data/dat_loader.cpp", r"""#include "dat_loader.h"
#include "core/vfs_path.h"
#include "cipher.h"
#include "audio/audio.h"
#include <fstream>
#include <sstream>
#include <iostream>
#include <cstring>
#include <cstdlib>
#include <cmath>
#include <vector>
#include <algorithm>
#include <cctype>

namespace lf2 {

static std::string to_lower(std::string_view s) {
    std::string res;
    res.reserve(s.size());
    for (char c : s) {
        res.push_back(static_cast<char>(std::tolower(static_cast<unsigned char>(c))));
    }
    return res;
}

namespace {

char s_sound_path_cache[dat_loader_t::SOUND_CACHE_MAX_SLOTS][dat_loader_t::SOUND_CACHE_PATH_STRIDE]{};
int32_t s_sound_cache_count = 0;

void accumulate_token_crc(std::string_view tok, int32_t* inout_crc) {
    if (!inout_crc) return;
    for (size_t u = 0; u < tok.size(); ++u) {
        *inout_crc += static_cast<int32_t>(static_cast<int8_t>(tok[u])) * static_cast<int32_t>(u);
    }
}

// Fault-tolerant token stream matching Win32 fscanf/atoi/atof semantics:
// - Never aborts EOF when a numeric field is empty before the next keyword (e.g. firen.dat "hit_a: hit_d:", sasuke.dat "dvx: dvy:")
// - Consumes floats in int fields cleanly via truncation (e.g. firzen.dat "running_frame_rate 3.5", hacker.dat "dvy: -1.5")
// - Splits glued numeric+keyword tokens (e.g. criminal.dat "0next:" -> 0 + "next:")
// - Splits glued <frame> headers (e.g. kate.dat "362~~~Thunder_Wave~~~", freeze.dat "305--3", bandit2.dat "363A7")
// - Normalizes malformed "<frame_end" / "<bmp_end" tags (ntsd deidara.dat, water.dat) and auto-closes unclosed <frame> blocks (bat_chase.dat)
class dat_scanner_t {
public:
    explicit dat_scanner_t(const std::string& src) {
        std::istringstream ss(src);
        std::string line;
        while (std::getline(ss, line)) {
            const size_t hash_pos = line.find('#');
            if (hash_pos != std::string::npos) {
                line.erase(hash_pos);
            }
            std::istringstream ls(line);
            std::string t;
            while (ls >> t) {
                if (t.rfind("<frame_end", 0) == 0 && t != "<frame_end>") {
                    t = "<frame_end>";
                } else if (t.rfind("<bmp_end", 0) == 0 && t != "<bmp_end>") {
                    t = "<bmp_end>";
                }
                m_tokens.push_back(std::move(t));
            }
        }
        std::reverse(m_tokens.begin(), m_tokens.end());
    }

    bool next(std::string& out) {
        if (m_tokens.empty()) return false;
        out = std::move(m_tokens.back());
        m_tokens.pop_back();
        return true;
    }

    void push_back(std::string tok) {
        if (!tok.empty()) {
            m_tokens.push_back(std::move(tok));
        }
    }

    static bool starts_numeric(const std::string& s) {
        if (s.empty()) return false;
        size_t i = 0;
        if (s[0] == '+' || s[0] == '-') ++i;
        if (i >= s.size()) return false;
        if (std::isdigit(static_cast<unsigned char>(s[i]))) return true;
        if (s[i] == '.' && (i + 1) < s.size() && std::isdigit(static_cast<unsigned char>(s[i + 1]))) return true;
        return false;
    }

    bool read_double(double& out) {
        std::string t;
        if (!next(t)) return false;
        if (!starts_numeric(t)) {
            push_back(std::move(t));
            out = 0.0;
            return false;
        }
        char* endp = nullptr;
        double val = std::strtod(t.c_str(), &endp);
        if (!std::isfinite(val)) val = 0.0;
        if (endp && *endp != '\0') {
            std::string rest(endp);
            if (rest.back() == ':' || rest[0] == '<' || std::isalpha(static_cast<unsigned char>(rest[0]))) {
                push_back(std::move(rest));
            }
        }
        out = val;
        return true;
    }

    template <typename IntT>
    bool read_int_any(IntT& out, bool preserve_cpoint_sentinel = false) {
        std::string t;
        if (!next(t)) return false;
        if (!starts_numeric(t)) {
            push_back(std::move(t));
            out = static_cast<IntT>(0);
            return false;
        }
        char* endp = nullptr;
        double val = std::strtod(t.c_str(), &endp);
        if (!std::isfinite(val)) val = 0.0;
        if (endp && *endp != '\0') {
            std::string rest(endp);
            if (rest.back() == ':' || rest[0] == '<' || std::isalpha(static_cast<unsigned char>(rest[0]))) {
                push_back(std::move(rest));
            }
        }
        // MSVC 0xCDCDCDCD uninitialized sentinel (-842150451) or 0xDEADBEEF (-559038737)
        const long long ll = static_cast<long long>(val);
        if (ll == -842150451LL || ll == -559038737LL) {
            out = static_cast<IntT>(preserve_cpoint_sentinel ? -0x21524111 : 0);
            return true;
        }
        if (val > 10000000.0) val = 10000000.0;
        else if (val < -10000000.0) val = -10000000.0;
        out = static_cast<IntT>(static_cast<int32_t>(val));
        return true;
    }

private:
    std::vector<std::string> m_tokens;
};

} // namespace

// VERIFIED: LF2 0x0040d940
bool dat_loader_t::is_frame_present(const file_t* file, int32_t frame_id) {
    if (!file || frame_id < 0 || frame_id >= static_cast<int32_t>(MAX_FRAMES)) {
        return false;
    }
    return static_cast<int8_t>(file->frames[frame_id].present & 0xFFu) == 1;
}

// VERIFIED: LF2 0x0040bd90
void dat_loader_t::load_dat_sound_slot(const char* raw_sound_path, int32_t* out_slot, audio_system_t* audio) {
    if (!raw_sound_path || !out_slot) {
        return;
    }
    const std::string norm_snd = to_lower_posix_path(raw_sound_path);
    const char* sound_path = norm_snd.c_str();

    int32_t idx = 0;
    if (s_sound_cache_count > 0) {
        const int32_t limit = std::min<int32_t>(s_sound_cache_count, static_cast<int32_t>(SOUND_CACHE_MAX_SLOTS));
        while (idx < limit) {
            if (std::strncmp(sound_path, s_sound_path_cache[idx], SOUND_CACHE_PATH_STRIDE - 1) == 0 &&
                std::strlen(sound_path) < SOUND_CACHE_PATH_STRIDE) {
                if (std::strcmp(sound_path, s_sound_path_cache[idx]) == 0) {
                    *out_slot = idx;
                    break;
                }
            }
            ++idx;
        }
    }

    if (*out_slot == -1) {
        *out_slot = s_sound_cache_count;
        if (audio != nullptr && audio->is_initialized()) {
            audio->load_sound(static_cast<uint32_t>(s_sound_cache_count), sound_path);
        }
        if (s_sound_cache_count >= 0 && s_sound_cache_count < static_cast<int32_t>(SOUND_CACHE_MAX_SLOTS)) {
            std::memset(s_sound_path_cache[s_sound_cache_count], 0, SOUND_CACHE_PATH_STRIDE);
            std::strncpy(s_sound_path_cache[s_sound_cache_count], sound_path, SOUND_CACHE_PATH_STRIDE - 1);
        }
        s_sound_cache_count = s_sound_cache_count + 1;
    }
}

void dat_loader_t::reset_sound_cache() {
    std::memset(s_sound_path_cache, 0, sizeof(s_sound_path_cache));
    s_sound_cache_count = 0;
}

int32_t dat_loader_t::get_sound_cache_count() {
    return s_sound_cache_count;
}

const char* dat_loader_t::get_cached_sound_path(int32_t slot) {
    if (slot < 0 || slot >= s_sound_cache_count || slot >= static_cast<int32_t>(SOUND_CACHE_MAX_SLOTS)) {
        return nullptr;
    }
    return s_sound_path_cache[slot];
}

// VERIFIED: LF2 0x0040bbf0
// VERIFIED: LF2 0x004143d0
void dat_loader_t::init_file(file_t* file, uint32_t id, uint32_t type) {
    std::memset(file, 0, sizeof(file_t));
    file->id = id;
    file->type = type;
    file->weapon_hit_sound_id = -1;
    file->weapon_drop_sound_id = -1;
    file->weapon_broken_sound_id = -1;

    file->walking_frame_rate = 3;
    file->walking_speed = 3000.0;
    file->walking_speedz = 3000.0;
    file->running_frame_rate = 3;
    file->running_speed = 3000.0;
    file->running_speedz = 3000.0;
    file->heavy_walking_speed = 3000.0;
    file->heavy_walking_speedz = 3000.0;
    file->heavy_running_speed = 3000.0;
    file->heavy_running_speedz = 3000.0;

    std::strncpy(file->head, "none", sizeof(file->head) - 1);
    std::strncpy(file->small, "none", sizeof(file->small) - 1);
    std::strncpy(file->name, "none", sizeof(file->name) - 1);

    for (size_t i = 0; i < MAX_FRAMES; ++i) {
        file->frames[i].wait = 1;
        file->frames[i].next = 0;
        file->frames[i].state = 0;
        file->frames[i].itrs = nullptr;
        file->frames[i].bdys = nullptr;
        file->frames[i].itrs_size = 0;
        file->frames[i].bdys_size = 0;
        file->frames[i].sound_id = -1;
    }
}

void dat_loader_t::free_file_resources(file_t* file) {
    if (!file) return;
    for (size_t i = 0; i < MAX_FRAMES; ++i) {
        if (file->frames[i].itrs) {
            delete[] file->frames[i].itrs;
            file->frames[i].itrs = nullptr;
            file->frames[i].itrs_size = 0;
        }
        if (file->frames[i].bdys) {
            delete[] file->frames[i].bdys;
            file->frames[i].bdys = nullptr;
            file->frames[i].bdys_size = 0;
        }
    }
}

bool dat_loader_t::load_file(file_t* file, const std::string& raw_path, uint32_t id, uint32_t type,
                             int32_t* inout_data_crc) {
    if (!file) return false;

    const std::string path = resolve_vfs_path(raw_path);
    std::string plaintext;
    std::string lower_path = to_lower(path);

    if (lower_path.size() >= 4 && lower_path.compare(lower_path.size() - 4, 4, ".dat") == 0) {
        if (!cipher_t::decrypt_file(path, plaintext)) {
            std::ifstream raw(path);
            if (!raw.is_open()) return false;
            std::stringstream ss;
            ss << raw.rdbuf();
            plaintext = ss.str();
        }
    } else {
        std::ifstream raw(path);
        if (!raw.is_open()) return false;
        std::stringstream ss;
        ss << raw.rdbuf();
        plaintext = ss.str();
    }

    return parse_content(file, plaintext, id, type, inout_data_crc);
}

// VERIFIED: LF2 0x0040ef70
bool dat_loader_t::parse_content(file_t* file, const std::string& content, uint32_t id, uint32_t type,
                                 int32_t* inout_data_crc) {
    if (!file) return false;

    init_file(file, id, type);

    dat_scanner_t scan(content);
    std::string token;

    auto read_path_token = [&](std::string& out) -> bool {
        if (!scan.next(out)) return false;
        if (out.back() == ':' || out == "<frame_end>" || out == "<bmp_end>" || out == "<frame>") {
            scan.push_back(out);
            out.clear();
            return false;
        }
        return true;
    };

    while (scan.next(token)) {
        accumulate_token_crc(token, inout_data_crc);

        if (token == "<bmp_begin>") {
            while (scan.next(token) && token != "<bmp_end>") {
                if (token == "<frame>") {
                    scan.push_back(token);
                    break;
                }
                if (token == "name:") {
                    std::string val;
                    if (scan.next(val)) std::strncpy(file->name, val.c_str(), sizeof(file->name) - 1);
                } else if (token == "head:") {
                    std::string val;
                    if (read_path_token(val)) std::strncpy(file->head, val.c_str(), sizeof(file->head) - 1);
                } else if (token == "small:") {
                    std::string val;
                    if (read_path_token(val)) std::strncpy(file->small, val.c_str(), sizeof(file->small) - 1);
                } else if (token.rfind("file(", 0) == 0) {
                    int start = 0;
                    size_t p1 = token.find('(');
                    size_t p2 = token.find('-');
                    if (p1 != std::string::npos && p2 != std::string::npos && p2 > p1) {
                        try {
                            start = std::stoi(token.substr(p1 + 1, p2 - p1 - 1));
                        } catch (...) {}
                    }
                    std::string path_val;
                    read_path_token(path_val);

                    int32_t w = 79, h = 79, row = 10, col = 7;
                    std::string prop;
                    while (scan.next(prop)) {
                        if (prop == "w:") {
                            scan.read_int_any(w);
                        } else if (prop == "h:") {
                            scan.read_int_any(h);
                        } else if (prop == "row:") {
                            scan.read_int_any(row);
                        } else if (prop == "col:") {
                            scan.read_int_any(col);
                            break;
                        } else {
                            scan.push_back(prop);
                            break;
                        }
                    }

                    int idx = file->bmp_count;
                    if (idx < 10 && !path_val.empty()) {
                        file->sheet_start[idx] = start;
                        file->sheet_w[idx] = w;
                        file->sheet_h[idx] = h;
                        file->sheet_row[idx] = row;
                        file->sheet_col[idx] = col;
                        std::strncpy(file->bmp_paths[idx], path_val.c_str(), sizeof(file->bmp_paths[idx]) - 1);
                        file->bmp_count++;
                    }
                } else if (token == "walking_frame_rate") {
                    scan.read_int_any(file->walking_frame_rate);
                } else if (token == "walking_speed") {
                    scan.read_double(file->walking_speed);
                } else if (token == "walking_speedz") {
                    scan.read_double(file->walking_speedz);
                } else if (token == "running_frame_rate") {
                    scan.read_int_any(file->running_frame_rate);
                } else if (token == "running_speed") {
                    scan.read_double(file->running_speed);
                } else if (token == "running_speedz") {
                    scan.read_double(file->running_speedz);
                } else if (token == "heavy_walking_speed") {
                    scan.read_double(file->heavy_walking_speed);
                } else if (token == "heavy_walking_speedz") {
                    scan.read_double(file->heavy_walking_speedz);
                } else if (token == "heavy_running_speed") {
                    scan.read_double(file->heavy_running_speed);
                } else if (token == "heavy_running_speedz") {
                    scan.read_double(file->heavy_running_speedz);
                } else if (token == "jump_height") {
                    scan.read_double(file->jump_height);
                } else if (token == "jump_distance") {
                    scan.read_double(file->jump_distance);
                } else if (token == "jump_distancez") {
                    scan.read_double(file->jump_distancez);
                } else if (token == "dash_height") {
                    scan.read_double(file->dash_height);
                } else if (token == "dash_distance") {
                    scan.read_double(file->dash_distance);
                } else if (token == "dash_distancez") {
                    scan.read_double(file->dash_distancez);
                } else if (token == "rowing_height") {
                    scan.read_double(file->rowing_height);
                } else if (token == "rowing_distance") {
                    scan.read_double(file->rowing_distance);
                } else if (token == "weapon_hp:") {
                    scan.read_int_any(file->weapon_hp);
                } else if (token == "weapon_drop_hurt:") {
                    scan.read_int_any(file->weapon_drop_hurt);
                } else if (token == "weapon_hit_sound:") {
                    std::string snd_str;
                    if (read_path_token(snd_str)) {
                        file->weapon_hit_sound_id = -1;
                        load_dat_sound_slot(snd_str.c_str(), &file->weapon_hit_sound_id, &get_audio_system());
                        file->weapon_hit_sound = (file->weapon_hit_sound_id >= 0)
                            ? static_cast<uint32_t>(file->weapon_hit_sound_id) : 0u;
                    }
                } else if (token == "weapon_drop_sound:") {
                    std::string snd_str;
                    if (read_path_token(snd_str)) {
                        file->weapon_drop_sound_id = -1;
                        load_dat_sound_slot(snd_str.c_str(), &file->weapon_drop_sound_id, &get_audio_system());
                        file->weapon_drop_sound = (file->weapon_drop_sound_id >= 0)
                            ? static_cast<uint32_t>(file->weapon_drop_sound_id) : 0u;
                    }
                } else if (token == "weapon_broken_sound:") {
                    std::string snd_str;
                    if (read_path_token(snd_str)) {
                        file->weapon_broken_sound_id = -1;
                        load_dat_sound_slot(snd_str.c_str(), &file->weapon_broken_sound_id, &get_audio_system());
                        file->weapon_broken_sound = (file->weapon_broken_sound_id >= 0)
                            ? static_cast<uint32_t>(file->weapon_broken_sound_id) : 0u;
                    }
                } else if (token == "<weapon_strength_list>") {
                    int32_t current_entry_idx = 0;
                    while (scan.next(token) && token != "<weapon_strength_list_end>") {
                        if (token == "<bmp_end>" || token == "<frame>") {
                            scan.push_back(token);
                            break;
                        }
                        if (token == "entry:") {
                            std::string entry_name;
                            if (scan.read_int_any(current_entry_idx)) {
                                std::string maybe_name;
                                if (scan.next(maybe_name)) {
                                    if (maybe_name.back() == ':' || maybe_name[0] == '<') {
                                        scan.push_back(maybe_name);
                                    }
                                }
                            }
                        } else if (current_entry_idx >= 1 && current_entry_idx <= 4) {
                            itr_t& w_itr = file->attacking_itrs[current_entry_idx];
                            if (token == "dvx:") scan.read_int_any(w_itr.dvx);
                            else if (token == "dvy:") scan.read_int_any(w_itr.dvy);
                            else if (token == "fall:") scan.read_int_any(w_itr.fall);
                            else if (token == "arest:") scan.read_int_any(w_itr.arest);
                            else if (token == "vrest:") scan.read_int_any(w_itr.vrest);
                            else if (token == "respond:") scan.read_int_any(w_itr.respond);
                            else if (token == "effect:") scan.read_int_any(w_itr.effect);
                            else if (token == "bdefend:") scan.read_int_any(w_itr.bdefend);
                            else if (token == "injury:") scan.read_int_any(w_itr.injury);
                        }
                    }
                }
            }
        } else if (token == "<frame>") {
            std::string f_tok;
            if (!scan.next(f_tok)) break;

            if (f_tok.empty() || !std::isdigit(static_cast<unsigned char>(f_tok[0]))) {
                // e.g. bandit.dat "<frame> transform" with missing frame index: skip block without corrupting frame 0
                if (f_tok == "<frame>") {
                    scan.push_back(f_tok);
                } else if (f_tok != "<frame_end>") {
                    while (scan.next(token) && token != "<frame_end>") {
                        if (token == "<frame>") {
                            scan.push_back(token);
                            break;
                        }
                    }
                }
                continue;
            }

            char* endp = nullptr;
            long parsed_id = std::strtol(f_tok.c_str(), &endp, 10);
            int frame_id = static_cast<int>(parsed_id);
            std::string frame_name;
            if (endp && *endp != '\0') {
                // Glued frame ID & name: e.g. "362~~~Thunder_Wave~~~", "305--3", "321--3", "363A7"
                frame_name = endp;
            } else {
                std::string maybe_name;
                if (scan.next(maybe_name)) {
                    if (maybe_name.back() == ':' || maybe_name == "<frame_end>" || maybe_name == "<frame>") {
                        scan.push_back(maybe_name);
                    } else {
                        frame_name = std::move(maybe_name);
                    }
                }
            }

            if (frame_id >= 0 && frame_id < static_cast<int>(MAX_FRAMES)) {
                frame_t& frame = file->frames[frame_id];
                // Reset frame cleanly when overridden by duplicate <frame> ID
                if (frame.itrs) std::memset(frame.itrs, 0, sizeof(itr_t) * 5);
                if (frame.bdys) std::memset(frame.bdys, 0, sizeof(bdy_t) * 5);
                itr_t* saved_itrs = frame.itrs;
                bdy_t* saved_bdys = frame.bdys;
                std::memset(&frame, 0, sizeof(frame_t));
                frame.itrs = saved_itrs;
                frame.bdys = saved_bdys;
                frame.present = 1;
                frame.wait = 1;
                frame.sound_id = -1;
                std::strncpy(frame.name, frame_name.c_str(), sizeof(frame.name) - 1);

                bool hit_frame_boundary = false;
                auto is_subblock_exit = [&](const std::string& t, const char* end_tag) -> bool {
                    if (t == end_tag) return true;
                    if (t == "<frame_end>") { hit_frame_boundary = true; return true; }
                    if (t == "<frame>") { scan.push_back(t); hit_frame_boundary = true; return true; }
                    return false;
                };

                while (!hit_frame_boundary && scan.next(token) && token != "<frame_end>") {
                    if (token == "<frame>") {
                        scan.push_back(token);
                        break;
                    }

                    if (token == "pic:") {
                        scan.read_int_any(frame.pic);
                    } else if (token == "state:") {
                        scan.read_int_any(frame.state);
                    } else if (token == "wait:") {
                        scan.read_int_any(frame.wait);
                    } else if (token == "next:") {
                        scan.read_int_any(frame.next);
                    } else if (token == "dvx:") {
                        scan.read_int_any(frame.dvx);
                    } else if (token == "dvy:") {
                        scan.read_int_any(frame.dvy);
                    } else if (token == "dvz:") {
                        scan.read_int_any(frame.dvz);
                    } else if (token == "centerx:") {
                        scan.read_int_any(frame.centerx);
                    } else if (token == "centery:") {
                        scan.read_int_any(frame.centery);
                    } else if (token == "hit_a:") {
                        scan.read_int_any(frame.hit_a);
                    } else if (token == "hit_d:") {
                        scan.read_int_any(frame.hit_d);
                    } else if (token == "hit_j:") {
                        scan.read_int_any(frame.hit_j);
                    } else if (token == "hit_Fa:") {
                        scan.read_int_any(frame.hit_Fa);
                    } else if (token == "hit_Ua:") {
                        scan.read_int_any(frame.hit_Ua);
                    } else if (token == "hit_Da:") {
                        scan.read_int_any(frame.hit_Da);
                    } else if (token == "hit_Fj:") {
                        scan.read_int_any(frame.hit_Fj);
                    } else if (token == "hit_Uj:") {
                        scan.read_int_any(frame.hit_Uj);
                    } else if (token == "hit_Dj:") {
                        scan.read_int_any(frame.hit_Dj);
                    } else if (token == "hit_ja:") {
                        scan.read_int_any(frame.hit_ja);
                    } else if (token == "mp:") {
                        scan.read_int_any(frame.mp);
                    } else if (token == "sound:") {
                        std::string snd_str;
                        if (read_path_token(snd_str)) {
                            frame.sound_id = -1;
                            load_dat_sound_slot(snd_str.c_str(), &frame.sound_id, &get_audio_system());
                            frame.sound = (frame.sound_id >= 0) ? static_cast<uint32_t>(frame.sound_id) : 0u;
                        }
                    } else if (token == "bpoint:") {
                        while (scan.next(token) && !is_subblock_exit(token, "bpoint_end:")) {
                            if (token == "x:") scan.read_int_any(frame.bpoint.x);
                            else if (token == "y:") scan.read_int_any(frame.bpoint.y);
                        }
                    } else if (token == "wpoint:") {
                        while (scan.next(token) && !is_subblock_exit(token, "wpoint_end:")) {
                            if (token == "kind:") scan.read_int_any(frame.wpoint.kind);
                            else if (token == "x:") scan.read_int_any(frame.wpoint.x);
                            else if (token == "y:") scan.read_int_any(frame.wpoint.y);
                            else if (token == "weaponact:") scan.read_int_any(frame.wpoint.weaponact);
                            else if (token == "attacking:") scan.read_int_any(frame.wpoint.attacking);
                            else if (token == "cover:") scan.read_int_any(frame.wpoint.cover);
                            else if (token == "dvx:") scan.read_int_any(frame.wpoint.dvx);
                            else if (token == "dvy:") scan.read_int_any(frame.wpoint.dvy);
                            else if (token == "dvz:") scan.read_int_any(frame.wpoint.dvz);
                        }
                    } else if (token == "cpoint:") {
                        frame.cpoint.throwvx = -0x21524111;
                        while (scan.next(token) && !is_subblock_exit(token, "cpoint_end:")) {
                            if (token == "kind:") scan.read_int_any(frame.cpoint.kind);
                            else if (token == "x:") scan.read_int_any(frame.cpoint.x);
                            else if (token == "y:") scan.read_int_any(frame.cpoint.y);
                            else if (token == "injury:") scan.read_int_any(frame.cpoint.injury);
                            else if (token == "fronthurtact:") scan.read_int_any(frame.cpoint.fronthurtact);
                            else if (token == "cover:") scan.read_int_any(frame.cpoint.cover);
                            else if (token == "backhurtact:") scan.read_int_any(frame.cpoint.backhurtact);
                            else if (token == "vaction:") scan.read_int_any(frame.cpoint.vaction);
                            else if (token == "aaction:") scan.read_int_any(frame.cpoint.aaction);
                            else if (token == "jaction:") scan.read_int_any(frame.cpoint.jaction);
                            else if (token == "daction:") scan.read_int_any(frame.cpoint.daction);
                            else if (token == "taction:") scan.read_int_any(frame.cpoint.taction);
                            else if (token == "throwvx:") scan.read_int_any(frame.cpoint.throwvx, true);
                            else if (token == "throwvy:") scan.read_int_any(frame.cpoint.throwvy);
                            else if (token == "throwvz:") scan.read_int_any(frame.cpoint.throwvz);
                            else if (token == "hurtable:") scan.read_int_any(frame.cpoint.hurtable);
                            else if (token == "throwinjury:") scan.read_int_any(frame.cpoint.throwinjury);
                            else if (token == "decrease:") scan.read_int_any(frame.cpoint.decrease);
                            else if (token == "dircontrol:") scan.read_int_any(frame.cpoint.dircontrol);
                        }
                    } else if (token == "opoint:") {
                        while (scan.next(token) && !is_subblock_exit(token, "opoint_end:")) {
                            if (token == "kind:") scan.read_int_any(frame.opoint.kind);
                            else if (token == "x:") scan.read_int_any(frame.opoint.x);
                            else if (token == "y:") scan.read_int_any(frame.opoint.y);
                            else if (token == "action:") scan.read_int_any(frame.opoint.action);
                            else if (token == "dvx:") scan.read_int_any(frame.opoint.dvx);
                            else if (token == "dvy:") scan.read_int_any(frame.opoint.dvy);
                            else if (token == "oid:") scan.read_int_any(frame.opoint.oid);
                            else if (token == "facing:") scan.read_int_any(frame.opoint.facing);
                        }
                    } else if (token == "bdy:") {
                        if (!frame.bdys) {
                            frame.bdys = new bdy_t[5]();
                        }
                        if (frame.bdys_size < 5) {
                            bdy_t& b = frame.bdys[frame.bdys_size++];
                            while (scan.next(token) && !is_subblock_exit(token, "bdy_end:")) {
                                if (token == "kind:") scan.read_int_any(b.kind);
                                else if (token == "x:") scan.read_int_any(b.x);
                                else if (token == "y:") scan.read_int_any(b.y);
                                else if (token == "w:") scan.read_int_any(b.w);
                                else if (token == "h:") scan.read_int_any(b.h);
                            }
                        } else {
                            while (scan.next(token) && !is_subblock_exit(token, "bdy_end:")) {}
                        }
                    } else if (token == "itr:") {
                        if (!frame.itrs) {
                            frame.itrs = new itr_t[5]();
                        }
                        if (frame.itrs_size < 5) {
                            itr_t& it = frame.itrs[frame.itrs_size++];
                            while (scan.next(token) && !is_subblock_exit(token, "itr_end:")) {
                                if (token == "kind:") scan.read_int_any(it.kind);
                                else if (token == "x:") scan.read_int_any(it.x);
                                else if (token == "y:") scan.read_int_any(it.y);
                                else if (token == "w:") scan.read_int_any(it.w);
                                else if (token == "h:") scan.read_int_any(it.h);
                                else if (token == "dvx:") scan.read_int_any(it.dvx);
                                else if (token == "dvy:") scan.read_int_any(it.dvy);
                                else if (token == "fall:") scan.read_int_any(it.fall);
                                else if (token == "arest:") scan.read_int_any(it.arest);
                                else if (token == "vrest:") scan.read_int_any(it.vrest);
                                else if (token == "bdefend:") scan.read_int_any(it.bdefend);
                                else if (token == "injury:") scan.read_int_any(it.injury);
                                else if (token == "zwidth:") scan.read_int_any(it.zwidth);
                                else if (token == "effect:") scan.read_int_any(it.effect);
                                else if (token == "catchingact:") {
                                    scan.read_int_any(it.catching_act_1);
                                    scan.read_int_any(it.catching_act_2);
                                } else if (token == "caughtact:") {
                                    scan.read_int_any(it.caught_act_1);
                                    scan.read_int_any(it.caught_act_2);
                                }
                            }
                        } else {
                            while (scan.next(token) && !is_subblock_exit(token, "itr_end:")) {}
                        }
                    }
                }
            } else {
                while (scan.next(token) && token != "<frame_end>") {
                    if (token == "<frame>") {
                        scan.push_back(token);
                        break;
                    }
                }
            }
        }
    }

    return true;
}

std::string dat_loader_t::serialize_to_string(const file_t* file) {
    if (!file) return {};
    std::ostringstream ss;
    ss << "<bmp_begin>\nname: " << file->name << "\nhead: " << file->head << "\nsmall: " << file->small << "\n<bmp_end>\n";
    return ss.str();
}

} // namespace lf2
""")
print("[OK-P3] Wrote fault-tolerant src/data/dat_loader.cpp")

# ==============================================================================
# P3-2. Hard-Control / Grapple Sentinel Filter & VFX Catcher Support (src/gameplay/grapple.cpp)
# Fixes instant edge teleport + permanent untargetable victim + Naruto Rasenshuriken dome
# ==============================================================================
write_file("src/gameplay/grapple.cpp", r"""#include "gameplay/grapple.h"
#include "gameplay/entity.h"
#include <cstdlib>
#include <cstring>

namespace lf2 {

namespace {

inline bool is_unset_cpoint_throw(int32_t v) {
    return v == 0 || v == -0x21524111 || v == -842150451;
}

inline int32_t sanitize_cpoint_param(int32_t v) {
    if (v == -0x21524111 || v == -842150451) return 0;
    if (v > 200) return 200;
    if (v < -200) return -200;
    return v;
}

object_t* resolve_catcher_owner(global_t* world, object_t* catcher)
{
    if (catcher->owner >= 0 && catcher->owner < static_cast<int32_t>(MAX_OBJECTS) &&
        world->objects[catcher->owner]) {
        return world->objects[catcher->owner];
    }
    return catcher;
}

void cpoint_sync_single(global_t* world, int32_t catcher_id)
{
    if (!world || catcher_id < 0 || catcher_id >= static_cast<int32_t>(MAX_OBJECTS) ||
        !world->is_object_exists[catcher_id]) {
        return;
    }

    object_t* catcher = world->objects[catcher_id];
    if (!catcher || !catcher->file || catcher->frame_id1 >= MAX_FRAMES) {
        return;
    }

    const frame_t* catcher_frame = &catcher->file->frames[catcher->frame_id1];
    const cpoint_t* cp = &catcher_frame->cpoint;
    // Allow STATE_CATCHING (9) and TYPE_ATTACK VFX catchers (e.g. NTSD rasenshuriken.dat state: 9/18)
    if (cp->kind != 1 || (catcher_frame->state != STATE_CATCHING && catcher->file->type != TYPE_ATTACK)) {
        return;
    }

    int32_t victim_id = catcher->cpoint_catcher;
    if (victim_id < 0 || victim_id >= static_cast<int32_t>(MAX_OBJECTS) ||
        !world->is_object_exists[victim_id]) {
        return;
    }
    object_t* victim = world->objects[victim_id];
    if (!victim || !victim->file || victim->frame_id1 >= MAX_FRAMES) {
        return;
    }

    const frame_t* victim_frame = &victim->file->frames[victim->frame_id1];
    if (victim->cpoint_caught != catcher_id || victim_frame->cpoint.kind != 2) {
        return;
    }

    if ((victim->shaking == 0 && cp->hurtable == 1) || cp->hurtable == 0) {
        victim->frame_id1 = static_cast<uint32_t>(cp->vaction);
    }
    if (static_cast<int32_t>(victim->frame_id1) < 0) {
        victim->facing = static_cast<uint8_t>(1U - victim->facing);
        victim->frame_id1 = static_cast<uint32_t>(-static_cast<int32_t>(victim->frame_id1));
    }

    int32_t dmg = cp->injury;
    if (dmg != 0 && catcher->wait_counter == 0) {
        if (dmg < 1) {
            victim->hp += dmg;
            victim->dark_hp += dmg / 3;
            catcher->wait_counter = 1;
        } else {
            if (victim->armor_multiplier > 0) {
                dmg = (dmg * 100) / static_cast<int32_t>(victim->armor_multiplier);
            }
            object_t* owner_obj = resolve_catcher_owner(world, catcher);
            if (victim->hp > 0 && victim->hp <= dmg && victim->clone == -1) {
                owner_obj->kills++;
            }
            victim->hp -= dmg;
            victim->dark_hp -= dmg / 3;
            catcher->wait_counter = 1;
            catcher->shaking = 2;
            victim->shaking = -3;
            victim->hp_lost += static_cast<uint32_t>(dmg);
            owner_obj->total_attack += static_cast<uint32_t>(dmg);
        }
    }

    int32_t world_cx = (catcher->facing == FACING_RIGHT)
        ? (catcher->x - catcher_frame->centerx + cp->x)
        : (catcher->x + catcher_frame->centerx - cp->x);

    int32_t vact_idx = (cp->vaction < 0) ? -cp->vaction : cp->vaction;
    if (vact_idx < 0 || vact_idx >= static_cast<int32_t>(MAX_FRAMES) ||
        victim->frame_id1 >= MAX_FRAMES) {
        return;
    }

    const frame_t* v_act_frame = &victim->file->frames[vact_idx];
    const frame_t* v_cur_frame = &victim->file->frames[victim->frame_id1];
    if (victim->facing == FACING_RIGHT) {
        victim->x = (v_cur_frame->centerx - v_act_frame->cpoint.x) + world_cx;
    } else {
        victim->x = (v_act_frame->cpoint.x - v_cur_frame->centerx) + world_cx;
    }

    // NTSD y: -999 sentinel preserves victim's current altitude during vortex/jutsu locks
    if (cp->y > -500) {
        int32_t world_cy = catcher->y - catcher_frame->centery + cp->y;
        victim->y = (v_cur_frame->centery - v_act_frame->cpoint.y) + world_cy;
    }

    victim->z = catcher->z;
    if (cp->cover % 10 == 0) {
        victim->z -= 1;
        if (cp->y > -500) victim->y += 1;
    } else {
        victim->z += 1;
        if (cp->y > -500) victim->y -= 1;
    }

    int32_t face_mode = cp->cover / 10;
    if (face_mode == 1) {
        victim->facing = catcher->facing;
    } else if (face_mode == 2) {
        victim->facing = static_cast<uint8_t>(1U - catcher->facing);
    }

    victim->x_velocity = 0.0;
    victim->y_velocity = 0.0;
    victim->z_velocity = 0.0;
    victim->z_position = static_cast<double>(victim->z);
    victim->x_position = static_cast<double>(victim->x);
    victim->y_position = static_cast<double>(victim->y);
}

void cpoint_chain_single(global_t* world, int32_t obj_id)
{
    if (!world || obj_id < 0 || obj_id >= static_cast<int32_t>(MAX_OBJECTS) ||
        !world->is_object_exists[obj_id]) {
        return;
    }

    object_t* obj = world->objects[obj_id];
    if (!obj || !obj->file || obj->frame_id4 >= MAX_FRAMES || obj->frame_id1 >= MAX_FRAMES) {
        return;
    }

    const frame_t* f4 = &obj->file->frames[obj->frame_id4];
    const cpoint_t* cp = &f4->cpoint;

    if (cp->kind == 1 && obj->shaking >= 0) {
        int32_t victim_id = obj->cpoint_catcher;
        bool valid_pair = (victim_id >= 0 && victim_id < static_cast<int32_t>(MAX_OBJECTS) &&
            world->is_object_exists[victim_id] &&
            world->objects[victim_id] &&
            world->objects[victim_id]->cpoint_caught == obj_id &&
            world->objects[victim_id]->file &&
            world->objects[victim_id]->frame_id4 < MAX_FRAMES &&
            world->objects[victim_id]->file->frames[world->objects[victim_id]->frame_id4].cpoint.kind == 2);

        bool broke_out = false;
        if (valid_pair) {
            object_t* victim = world->objects[victim_id];
            if (cp->decrease > 0) {
                obj->cpoint_hold_timer -= cp->decrease;
            }
            if (cp->decrease < 0) {
                obj->cpoint_hold_timer += cp->decrease;
                if (obj->cpoint_hold_timer < 0) {
                    obj->frame_id1 = 0;
                    obj->attacks = 1;
                    victim->attacks = 1;
                    victim->pic_x_gain = (victim->x < obj->x) ? -4.0 : 4.0;
                    victim->y_accl = -3.0;
                    victim->frame_id1 = 181;
                    victim->cpoint_caught = -1;
                    obj->cpoint_catcher = -1;
                    broke_out = true;
                }
            }

            if (!broke_out) {
                auto apply_chain_transition = [&](int32_t next_act) {
                    obj->frame_id1 = static_cast<uint32_t>(next_act);
                    if (static_cast<int32_t>(obj->frame_id1) < 0) {
                        obj->facing = static_cast<uint8_t>(1U - obj->facing);
                        obj->frame_id1 = static_cast<uint32_t>(-static_cast<int32_t>(obj->frame_id1));
                    }
                    if (obj->frame_id1 < MAX_FRAMES) {
                        const int32_t next_vact = obj->file->frames[obj->frame_id1].cpoint.vaction;
                        if (next_vact > 0 && next_vact < static_cast<int32_t>(MAX_FRAMES)) {
                            victim->frame_id1 = static_cast<uint32_t>(next_vact);
                        }
                    }
                    victim->wait_counter = 0;
                    obj->wait_counter = 0;
                };

                if (obj->click_attack != 0 && static_cast<int8_t>(obj->attack_press) > 0 &&
                    cp->aaction != 0 &&
                    ((obj->click_left == 0 && obj->click_right == 0) || cp->taction == 0)) {
                    apply_chain_transition(cp->aaction);
                }
                if (obj->click_attack != 0 && static_cast<int8_t>(obj->attack_press) > 0 &&
                    (obj->click_left != 0 || obj->click_right != 0 ||
                     obj->click_up != 0 || obj->click_down != 0) &&
                    cp->taction != 0) {
                    apply_chain_transition(cp->taction);
                }
                if (obj->click_jump != 0 && static_cast<int8_t>(obj->jump_press) > 0 &&
                    cp->jaction != 0) {
                    apply_chain_transition(cp->jaction);
                }
            }
        } else if (obj->file->type == TYPE_CHARACTER) {
            obj->frame_id1 = 0;
            obj->cpoint_catcher = -1;
        }

        // Authentic 0x00418C30 guard: ONLY throw when throwvx is explicitly set (!= 0 and != -0x21524111 / -842150451)!
        if (!is_unset_cpoint_throw(cp->throwvx) &&
            victim_id >= 0 && victim_id < static_cast<int32_t>(MAX_OBJECTS) &&
            world->is_object_exists[victim_id] && world->objects[victim_id]) {
            object_t* victim = world->objects[victim_id];
            const int32_t clean_vx = sanitize_cpoint_param(cp->throwvx);
            const int32_t clean_vy = sanitize_cpoint_param(cp->throwvy);
            const int32_t clean_vz = sanitize_cpoint_param(cp->throwvz);
            const int32_t clean_inj = (cp->throwinjury == -0x21524111 || cp->throwinjury == -842150451)
                ? 0 : cp->throwinjury;

            if (clean_inj < 1) {
                if (clean_inj == -1 && victim->file) {
                    obj->uid = static_cast<int32_t>(obj->file->id);
                    obj->transformed_to_id = static_cast<int32_t>(victim->file->id);
                    obj->file = victim->file;
                    obj->frame_id1 = 0;
                    for (int32_t k = 0; k < static_cast<int32_t>(MAX_OBJECTS); ++k) {
                        if (world->is_object_exists[k] && world->objects[k] &&
                            world->objects[k]->clone == obj_id) {
                            world->objects[k]->file = victim->file;
                        }
                    }
                }
            } else {
                victim->thrown_injury = static_cast<uint32_t>(clean_inj);
            }

            if (obj->frame_id1 < MAX_FRAMES) {
                const frame_t* f1 = &obj->file->frames[obj->frame_id1];
                if (cp->y > -500) {
                    victim->y = (obj->y - f1->centery) + cp->y;
                    victim->y_position = static_cast<double>(victim->y);
                }
                if (obj->facing == FACING_RIGHT) {
                    victim->x = (obj->x - f1->centerx) + cp->x;
                } else {
                    victim->x = (f1->centerx - cp->x) + obj->x;
                }
                victim->x_position = static_cast<double>(victim->x);

                obj->frame_id1 = static_cast<uint32_t>(f1->next);
                obj->frame_id4 = obj->frame_id1;
            }
            obj->wait_counter = 0;

            victim->x_velocity = (obj->facing == FACING_RIGHT)
                ? static_cast<double>(clean_vx)
                : static_cast<double>(-clean_vx);
            if (cp->vaction > 0 && cp->vaction < static_cast<int32_t>(MAX_FRAMES)) {
                victim->frame_id1 = static_cast<uint32_t>(cp->vaction);
                victim->frame_id4 = victim->frame_id1;
            } else {
                victim->frame_id1 = 180;
                victim->frame_id4 = 180;
            }
            victim->y_velocity = static_cast<double>(clean_vy);

            if (obj->click_up != 0 && obj->click_down == 0) {
                victim->z_velocity = static_cast<double>(-clean_vz);
            } else if (obj->click_up == 0 && obj->click_down != 0) {
                victim->z_velocity = static_cast<double>(clean_vz);
            }
            victim->cpoint_caught = -1;
            obj->cpoint_catcher = -1;
        }

        if (cp->dircontrol == 1 && obj->wait_counter == 2) {
            if (obj->click_right != 0 && obj->click_left == 0) obj->facing = FACING_RIGHT;
            if (obj->click_right == 0 && obj->click_left != 0) obj->facing = FACING_LEFT;
        }
        if (cp->dircontrol == -1 && obj->wait_counter == 2) {
            if (obj->click_right != 0 && obj->click_left == 0) obj->facing = FACING_LEFT;
            if (obj->click_right == 0 && obj->click_left != 0) obj->facing = FACING_RIGHT;
        }
    } else if (obj->file->frames[obj->frame_id1].cpoint.kind == 2 ||
               obj->file->frames[obj->frame_id1].state == STATE_PICKED_CAUGHT) {
        int32_t c_id = obj->cpoint_caught;
        if (c_id < 0 || c_id >= static_cast<int32_t>(MAX_OBJECTS) ||
            !world->is_object_exists[c_id] || !world->objects[c_id] ||
            world->objects[c_id]->cpoint_catcher != obj_id ||
            !world->objects[c_id]->file ||
            world->objects[c_id]->frame_id1 >= MAX_FRAMES ||
            world->objects[c_id]->file->frames[world->objects[c_id]->frame_id1].cpoint.kind != 1) {
            obj->cpoint_caught = -1;
            obj->frame_id1 = 212;
            obj->wait_counter = 0;
            obj->y_velocity = -3.0;
            if (obj->y_position > -2.0) {
                obj->y_position = -2.0;
                obj->y = -2;
            }
        }
    }
}

} // namespace

// VERIFIED: LF2 0x00418c30
void world_process_cpoint_chain(global_t* world)
{
    if (!world) return;
    for (int32_t i = 0; i < static_cast<int32_t>(MAX_OBJECTS); ++i) {
        cpoint_chain_single(world, i);
    }
}

// VERIFIED: LF2 0x004187b0
void world_process_cpoint_sync(global_t* world)
{
    if (!world) return;
    for (int32_t i = 0; i < static_cast<int32_t>(MAX_OBJECTS); ++i) {
        cpoint_sync_single(world, i);
    }
}

void process_grapple_sync(global_t* world, uint32_t catcher_id)
{
    cpoint_chain_single(world, static_cast<int32_t>(catcher_id));
    cpoint_sync_single(world, static_cast<int32_t>(catcher_id));
}

// VERIFIED: LF2 0x004064d0
void world_process_firzen_fusion(global_t* world, int32_t unlock_chars)
{
    if (!world) return;

    for (int32_t i = 0; i < 20; ++i) {
        object_t* obj = world->objects[i];
        if (!obj) continue;
        if (obj->firen_counter > 0) {
            obj->firen_counter--;
        }
        if (world->is_object_exists[i] != 1 || !obj->file) continue;

        uint32_t fid = obj->file->id;
        if ((fid == FIREN_DAT || fid == FREEZE_DAT) &&
            obj->hp > 0 &&
            obj->frame_id1 < MAX_FRAMES &&
            obj->file->frames[obj->frame_id1].state == STATE_RUNNING &&
            obj->firen_counter == 0 &&
            (obj->hp < 177 || unlock_chars == 1)) {
            for (int32_t j = 0; j < 20; ++j) {
                if (world->is_object_exists[j] != 1) continue;
                object_t* partner = world->objects[j];
                if (!partner || !partner->file) continue;
                if (partner->file->id == (15U - fid) &&
                    partner->hp > 0 &&
                    obj->team == partner->team &&
                    partner->firen_counter == 0 &&
                    (partner->hp < 177 || unlock_chars == 1) &&
                    partner->frame_id1 < MAX_FRAMES) {
                    uint32_t p_state = partner->file->frames[partner->frame_id1].state;
                    if (p_state == STATE_RUNNING ||
                        (p_state != STATE_LYING && partner->y == 0 && j > 9)) {
                        int32_t dx = std::abs(obj->x - partner->x);
                        int32_t dz = std::abs(obj->z - partner->z);
                        if (dx < 50 && dz < 8 && (partner->x < obj->x || j > 9) && i < 10) {
                            file_t* firzen_file = nullptr;
                            for (uint32_t k = 0; k < MAX_FILES; ++k) {
                                if (world->files[k] && world->files[k]->id == FIRZEN_DAT) {
                                    firzen_file = world->files[k];
                                    break;
                                }
                            }
                            if (firzen_file) {
                                obj->hp += partner->hp;
                                obj->dark_hp += partner->dark_hp;
                                if (obj->dark_hp > obj->max_hp) obj->dark_hp = obj->max_hp;
                                if (obj->hp > obj->dark_hp) obj->hp = obj->dark_hp;
                                obj->frame_id1 = 290;
                                obj->fusion_state = 1;
                                obj->x_velocity = 0.0;
                                partner->y_velocity = 0.0;
                                obj->x = (partner->x + obj->x) / 2;
                                obj->z = (partner->z + obj->z) / 2;
                                obj->x_position = static_cast<double>(obj->x);
                                obj->z_position = static_cast<double>(obj->z);
                                obj->fusion_partner = j;
                                obj->firen_counter = 4500;
                                obj->fusion_self_id = static_cast<int32_t>(obj->file->id);
                                obj->fusion_partner_id = static_cast<int32_t>(partner->file->id);
                                obj->file = firzen_file;
                                obj->mp = 500;
                                world->is_object_exists[j] = 0;
                                break;
                            }
                        }
                    }
                }
            }
        } else if (fid == FIRZEN_DAT &&
                   obj->fusion_state == 1 &&
                   (obj->frame_id1 < 9 || obj->frame_id1 > 260) &&
                   obj->firen_counter < 1) {
            int32_t p_idx = obj->fusion_partner;
            obj->fusion_state = -1;
            obj->firen_counter = 900;
            for (uint32_t k = 0; k < MAX_FILES; ++k) {
                file_t* f = world->files[k];
                if (!f) continue;
                if (static_cast<int32_t>(f->id) == obj->fusion_self_id) {
                    obj->file = f;
                } else if (static_cast<int32_t>(f->id) == obj->fusion_partner_id &&
                           p_idx >= 0 && p_idx < static_cast<int32_t>(MAX_OBJECTS) &&
                           world->objects[p_idx]) {
                    object_t* partner = world->objects[p_idx];
                    object_init(partner);
                    partner->file = f;
                    partner->weapon_hp = f->weapon_hp;
                    world->is_object_exists[p_idx] = 1;
                }
            }
            if (p_idx >= 0 && p_idx < static_cast<int32_t>(MAX_OBJECTS) && world->objects[p_idx]) {
                object_t* partner = world->objects[p_idx];
                partner->hp = obj->hp / 2;
                partner->dark_hp = obj->dark_hp / 2;
                obj->hp /= 2;
                obj->dark_hp /= 2;
                partner->x = obj->x;
                partner->z = obj->z;
                partner->y = 0;
                partner->x_position = static_cast<double>(partner->x);
                partner->z_position = static_cast<double>(partner->z);
                partner->y_position = 0.0;
                obj->x_velocity = 0.0;
                partner->x_velocity = 0.0;
                partner->facing = static_cast<uint8_t>(1U - obj->facing);
                obj->frame_id1 = 112;
                partner->frame_id1 = 112;
                obj->mp = 0;
                partner->mp = 0;
                partner->team = obj->team;
            }
        }
    }
}

void process_firzen_fusion(global_t* world, uint32_t)
{
    world_process_firzen_fusion(world, 0);
}

bool initiate_grapple(global_t* world, uint32_t catcher_id, uint32_t victim_id)
{
    if (!world || catcher_id >= MAX_OBJECTS || victim_id >= MAX_OBJECTS) return false;
    if (!world->is_object_exists[catcher_id] || !world->is_object_exists[victim_id]) return false;
    object_t* catcher = world->objects[catcher_id];
    object_t* victim = world->objects[victim_id];
    if (!catcher || !victim || !catcher->file || !victim->file) return false;
    if (victim->invincible_time != 0) return false;

    catcher->cpoint_catcher = static_cast<int32_t>(victim_id);
    victim->cpoint_caught = static_cast<int32_t>(catcher_id);
    catcher->cpoint_hold_timer = 300;
    catcher->wait_counter = 0;
    victim->fall = 0;
    victim->wait_counter = 0;
    victim->x_velocity = 0.0;
    victim->y_velocity = 0.0;
    victim->z_velocity = 0.0;
    if (catcher->frame_id1 < MAX_FRAMES && catcher->file->frames[catcher->frame_id1].cpoint.vaction > 0) {
        victim->frame_id1 = static_cast<uint32_t>(catcher->file->frames[catcher->frame_id1].cpoint.vaction);
    } else {
        victim->frame_id1 = 230;
    }
    victim->frame_id4 = victim->frame_id1;
    return true;
}

void execute_throw(global_t* world, uint32_t catcher_id)
{
    if (!world || catcher_id >= MAX_OBJECTS || !world->is_object_exists[catcher_id]) return;
    object_t* catcher = world->objects[catcher_id];
    if (!catcher || !catcher->file || catcher->cpoint_catcher < 0) return;
    int32_t victim_id = catcher->cpoint_catcher;
    if (victim_id < 0 || victim_id >= static_cast<int32_t>(MAX_OBJECTS) || !world->is_object_exists[victim_id]) return;
    object_t* victim = world->objects[victim_id];
    if (!victim || !victim->file) return;
    uint32_t a_frame_id = (catcher->frame_id4 < MAX_FRAMES) ? catcher->frame_id4 : catcher->frame_id1;
    if (a_frame_id >= MAX_FRAMES) return;
    const cpoint_t& cp = catcher->file->frames[a_frame_id].cpoint;
    double tx = !is_unset_cpoint_throw(cp.throwvx) ? static_cast<double>(sanitize_cpoint_param(cp.throwvx)) : 8.0;
    double ty = static_cast<double>(sanitize_cpoint_param(cp.throwvy));
    double tz = static_cast<double>(sanitize_cpoint_param(cp.throwvz));
    victim->x_velocity = (catcher->facing == FACING_RIGHT) ? tx : -tx;
    victim->y_velocity = ty;
    victim->z_velocity = tz;
    victim->frame_id1 = (cp.vaction != 0) ? static_cast<uint32_t>(cp.vaction) : 180;
    victim->frame_id4 = victim->frame_id1;
    victim->cpoint_caught = -1;
    catcher->cpoint_catcher = -1;
    if (catcher->frame_id1 < MAX_FRAMES) {
        catcher->frame_id1 = static_cast<uint32_t>(catcher->file->frames[catcher->frame_id1].next);
        catcher->frame_id4 = catcher->frame_id1;
    }
    catcher->wait_counter = 0;
}

void release_grapple(global_t* world, uint32_t catcher_id)
{
    if (!world || catcher_id >= MAX_OBJECTS || !world->is_object_exists[catcher_id]) return;
    object_t* catcher = world->objects[catcher_id];
    if (!catcher) return;
    int32_t victim_id = catcher->cpoint_catcher;
    if (victim_id >= 0 && victim_id < static_cast<int32_t>(MAX_OBJECTS) && world->is_object_exists[victim_id]) {
        object_t* victim = world->objects[victim_id];
        if (victim) {
            victim->cpoint_caught = -1;
            victim->frame_id1 = 212;
            victim->y_velocity = -3.0;
            if (victim->y_position > -2.0) victim->y_position = -2.0;
            victim->wait_counter = 0;
        }
    }
    catcher->cpoint_catcher = -1;
}

} // namespace lf2
""")
print("[OK-P3] Wrote sentinel-safe src/gameplay/grapple.cpp")

# ==============================================================================
# P3-2b. External Frame Entry Wait-Counter Preservation (src/gameplay/entity.cpp)
# Ensures opoint: on first frame of skills, catches, projectile impacts (frame 10)
# and spawned sub-objects always fires on tick 0 and wait:0 frames render 1 tick!
# ==============================================================================
patch_once(
    "src/gameplay/entity.cpp",
    "entered_external_frame_wait0",
    r"""    if (obj->frame_id1 != obj->frame_id2 && obj->frame_id1 < MAX_FRAMES) {
        trigger_frame_sound(obj, obj->frame_id1);
        obj->wait_counter = 0;
    }

    obj->wait_counter++;""",
    r"""    // entered_external_frame_wait0
    bool entered_external_frame = false;
    if (obj->frame_id1 != obj->frame_id2 && obj->frame_id1 < MAX_FRAMES) {
        trigger_frame_sound(obj, obj->frame_id1);
        obj->wait_counter = 0;
        entered_external_frame = true;
    }

    if (!entered_external_frame) {
        obj->wait_counter++;
    }"""
)

# ==============================================================================
# P3-3. Stage Mode Sequential Single-Slot Spawn Queue (src/app/stage.h & stage.cpp)
# Fixes Kate Stage Mode 4000-projectile / 396-bottle / 50-soldier instant flood!
# ==============================================================================
write_file("src/app/stage.h", r"""#pragma once

#include <cstdint>
#include <string>
#include <vector>
#include <unordered_map>
#include "core/global.h"

namespace lf2 {

struct stage_enemy_spawn_t {
    uint32_t id = 0;
    int32_t  hp = 500;
    uint32_t times = 1;
    double   ratio = 0.0;
    bool     is_boss = false;
    bool     is_soldier = false;
    int32_t  role = 0; // 0=normal, 1=<soldier>, 2=<boss>
    int32_t  spawn_x = 500;
    int32_t  spawn_y = 0;
    int32_t  act = 9;
    int32_t  reserve = 0;
    int32_t  join = 0;
    int32_t  join_reserve = 0;
};

struct stage_phase_t {
    int32_t  bound = -1;
    int32_t  when_clear_goto_phase = -1;
    std::string music;
    std::vector<stage_enemy_spawn_t> enemies;
};

struct stage_definition_t {
    uint32_t id = 0;
    std::string name;
    std::vector<stage_phase_t> phases;
};

struct stage_unit_spawn_state_t {
    int32_t spawned_count = 0;
    int32_t spawned_slots[40] = {};
    int32_t id = 0;
    int32_t spawn_x = 500;
    int32_t hp = 500;
    int32_t reserve = 0;
    int32_t join_hp = 0;
    int32_t join_reserve = 0;
    int32_t act = 9;
    int32_t spawn_y = 0;
};

struct stage_spawn_env_t {
    int32_t difficulty = 0;
    int32_t bg_width = 2400;
    int32_t bg_zmin = 350;
    int32_t bg_zmax = 470;
    const uint8_t* slot_reserved = nullptr;
};

struct stage_active_queue_slot_t {
    stage_unit_spawn_state_t unit_state{};
    uint32_t remaining_times = 0;
    int32_t  active_obj_slot = -1;
    int32_t  cooldown = 0;
    bool     is_boss = false;
    bool     is_soldier = false;
    bool     is_ambient_loop = false;
};

void reset_spawn_hero_bag();
int32_t spawn_unit(global_t* world, stage_unit_spawn_state_t& entry, int32_t instance_idx,
                   const stage_spawn_env_t& env = {});

class stage_manager_t {
public:
    stage_manager_t() = default;

    bool load_stages(const std::string& filepath);
    bool parse_stage_text(const std::string& text);

    void start_stage(uint32_t stage_id, global_t* world);
    void update_stage(global_t* world, double camera_x);
    void tick_active_spawns(global_t* world);
    bool has_pending_required_enemies(const global_t* world) const;

    void set_human_player_count(int32_t count) { m_human_players = (count < 1) ? 1 : ((count > 4) ? 4 : count); }
    int32_t get_human_player_count() const { return m_human_players; }
    void set_difficulty(int32_t difficulty) { m_difficulty = difficulty; }
    int32_t get_difficulty() const { return m_difficulty; }
    void set_bg_bounds(int32_t width, int32_t zmin, int32_t zmax) {
        m_bg_width = width;
        m_bg_zmin = zmin;
        m_bg_zmax = zmax;
    }
    const stage_phase_t* get_current_phase() const;
    bool advance_phase_and_spawn(global_t* world);
    void spawn_custom_wave(global_t* world, const std::vector<stage_enemy_spawn_t>& spawns);

    uint32_t get_current_stage_id() const { return m_current_stage_id; }
    uint32_t get_current_phase_index() const { return m_current_phase; }
    uint32_t get_phase_ticks() const { return m_phase_ticks; }
    bool is_stage_cleared() const { return m_cleared; }
    bool is_stage_failed() const { return m_failed; }
    size_t get_stage_count() const { return m_stages.size(); }
    const stage_definition_t* get_stage(uint32_t stage_id) const;

private:
    void spawn_phase_enemies(global_t* world, const stage_phase_t& phase);
    static bool is_character_spawn_id(const global_t* world, int32_t id);

    std::unordered_map<uint32_t, stage_definition_t> m_stages;
    std::vector<stage_active_queue_slot_t> m_active_queue;
    uint32_t m_current_stage_id = 0;
    uint32_t m_current_phase = 0;
    uint32_t m_phase_ticks = 0;
    bool m_cleared = false;
    bool m_failed = false;
    bool m_phase_spawned = false;
    bool m_phase_has_boss = false;
    int32_t m_difficulty = 1;
    int32_t m_human_players = 1;
    int32_t m_bg_width = 2400;
    int32_t m_bg_zmin = 350;
    int32_t m_bg_zmax = 470;
};

} // namespace lf2
""")

write_file("src/app/stage.cpp", r"""#include "app/stage.h"
#include "core/vfs_path.h"
#include "audio/bgm.h"
#include "data/cipher.h"
#include "gameplay/entity.h"
#include "core/random.h"
#include <fstream>
#include <sstream>
#include <iostream>
#include <algorithm>
#include <array>
#include <cmath>

namespace lf2 {

namespace {

constexpr std::array<int32_t, 10> kDefaultHeroBag = { 1, 2, 4, 5, 6, 11, 9, 10, 8, 7 };
std::array<int32_t, 10> s_hero_bag = kDefaultHeroBag;
int32_t s_hero_bag_cursor = -1;

} // namespace

void reset_spawn_hero_bag()
{
    s_hero_bag = kDefaultHeroBag;
    s_hero_bag_cursor = -1;
}

// VERIFIED: LF2 0x00437400
int32_t spawn_unit(global_t* world, stage_unit_spawn_state_t& entry, int32_t instance_idx,
                   const stage_spawn_env_t& env)
{
    if (!world) {
        if (instance_idx >= 0 && instance_idx < 40) {
            entry.spawned_slots[instance_idx] = -1;
        }
        return -1;
    }

    int32_t slot = 20;
    while (slot < static_cast<int32_t>(MAX_OBJECTS) &&
           (world->is_object_exists[slot] != 0 ||
            (env.slot_reserved != nullptr && env.slot_reserved[slot] != 0))) {
        ++slot;
    }
    if (slot >= static_cast<int32_t>(MAX_OBJECTS)) {
        if (instance_idx >= 0 && instance_idx < 40) {
            entry.spawned_slots[instance_idx] = -1;
        }
        return -1;
    }

    int32_t target_id = entry.id;
    int32_t hp = entry.hp;

    if ((env.difficulty == -1 || env.difficulty == 2) && target_id != 300) {
        const double mult = (env.difficulty == -1) ? 1.5 : 0.75;
        hp = static_cast<int32_t>(static_cast<double>(hp) * mult);
    }

    if (target_id == 1000) {
        if (s_hero_bag_cursor == 10 || s_hero_bag_cursor == -1) {
            for (int32_t n = 0; n < 50; ++n) {
                const int32_t i1 = lf2_random(0x10f, 10);
                const int32_t i2 = lf2_random(0x110, 10);
                std::swap(s_hero_bag[static_cast<size_t>(i1)], s_hero_bag[static_cast<size_t>(i2)]);
            }
            s_hero_bag_cursor = 0;
        }
        target_id = s_hero_bag[static_cast<size_t>(s_hero_bag_cursor)];
        s_hero_bag_cursor += 1;
    } else if (target_id == 3000) {
        target_id = lf2_random(0x111, 2) + 30;
    } else if (target_id == 3001) {
        if (lf2_random(0x112, 7) == 0) {
            target_id = 32;
            hp *= 4;
        } else {
            target_id = lf2_random(0x113, 2) + 30;
        }
    }

    file_t* matched_file = nullptr;
    for (uint32_t f = 0; f < MAX_FILES; ++f) {
        file_t* cand = world->files[f];
        if (cand != nullptr && static_cast<int32_t>(cand->id) == target_id) {
            matched_file = cand;
            break;
        }
    }

    if (matched_file == nullptr) {
        if (instance_idx >= 0 && instance_idx < 40) {
            entry.spawned_slots[instance_idx] = -1;
        }
        return -1;
    }

    if (!world->objects[slot]) {
        world->objects[slot] = new object_t();
    }
    if (instance_idx >= 0 && instance_idx < 40) {
        entry.spawned_slots[instance_idx] = slot;
    }
    world->is_object_exists[slot] = 1;

    object_t* obj = world->objects[slot];
    object_init(obj);
    obj->file = matched_file;
    obj->weapon_hp = matched_file->weapon_hp;

    obj->x_position = 350.0;
    obj->y_position = 0.0;
    obj->z_position = 300.0;

    const int32_t z_span = env.bg_zmax - env.bg_zmin;
    obj->z = ((z_span > 0) ? lf2_random(0x114, z_span) : 0) + env.bg_zmin;

    if (entry.spawn_x == -1000) {
        if (lf2_random(0x116, 2) == 0) {
            obj->x = lf2_random(0x117, 120) + 40 + env.bg_width;
        } else {
            obj->x = -40 - lf2_random(0x118, 120);
        }
    } else {
        obj->x = lf2_random(0x115, 240) + entry.spawn_x;
    }

    obj->reserve = entry.reserve;
    obj->join_hp = entry.join_hp;
    obj->join_reserve = entry.join_reserve;
    obj->x_position = static_cast<double>(obj->x);
    obj->z_position = static_cast<double>(obj->z);

    obj->mp = 500;
    obj->dark_hp = hp;
    obj->hp = hp;
    obj->max_hp = hp;
    obj->owner = static_cast<uint32_t>(slot);

    if (matched_file->type == TYPE_CHARACTER || matched_file->type == TYPE_CRIMINAL) {
        obj->blink_time = 20;
        obj->facing = (env.bg_width - 794 < obj->x) ? FACING_LEFT : FACING_RIGHT;
        obj->frame_id1 = static_cast<uint32_t>(entry.act);
        obj->frame_id2 = 0xFFFFu;
        obj->team = 5;
        obj->y = entry.spawn_y;
        obj->y_position = static_cast<double>(obj->y);
        obj->z_velocity = 0.0;
    } else {
        obj->blink_time = 0;
        obj->team = 0;
        obj->y = -300;
        obj->y_position = -300.0;
        obj->frame_id2 = 0xFFFFu;
    }

    if (matched_file->id == MILK_DAT) {
        obj->hp = 200;
    }

    entry.spawned_count += 1;
    return slot;
}

bool stage_manager_t::is_character_spawn_id(const global_t* world, int32_t id)
{
    if (id == 1000 || id == 3000 || id == 3001) return true;
    if (!world) return false;
    for (uint32_t f = 0; f < MAX_FILES; ++f) {
        const file_t* cand = world->files[f];
        if (cand && static_cast<int32_t>(cand->id) == id) {
            return cand->type == TYPE_CHARACTER;
        }
    }
    return false;
}

bool stage_manager_t::load_stages(const std::string& raw_filepath)
{
    const std::string filepath = resolve_vfs_path(raw_filepath);
    std::string decrypted;
    if (cipher_t::decrypt_file(filepath, decrypted)) {
        return parse_stage_text(decrypted);
    }

    std::ifstream raw(filepath);
    if (!raw.is_open()) {
        return false;
    }
    std::stringstream ss;
    ss << raw.rdbuf();
    return parse_stage_text(ss.str());
}

// VERIFIED: LF2 0x0040c910
bool stage_manager_t::parse_stage_text(const std::string& text)
{
    m_stages.clear();

    std::istringstream stream(text);
    std::string tok;
    int32_t stage_id = 0;

    while (stream >> tok) {
        if (tok == "<stage>") {
            stage_definition_t* active_stage = nullptr;

            while (stream >> tok && tok != "<stage_end>") {
                if (tok == "id:") {
                    if (stream >> stage_id && stage_id >= 0 && stage_id < 60) {
                        stage_definition_t& dst = m_stages[static_cast<uint32_t>(stage_id)];
                        dst = stage_definition_t{};
                        dst.id = static_cast<uint32_t>(stage_id);
                        active_stage = &dst;
                    } else {
                        active_stage = nullptr;
                    }
                } else if (tok == "<phase>") {
                    stage_phase_t phase{};
                    int32_t default_spawn_x = 500;
                    std::vector<bool> explicit_x;

                    while (stream >> tok && tok != "<phase_end>") {
                        if (tok == "bound:") {
                            if (stream >> phase.bound) {
                                default_spawn_x = phase.bound + 80;
                                for (size_t s = 0; s < phase.enemies.size(); ++s) {
                                    if (!explicit_x[s]) {
                                        phase.enemies[s].spawn_x = default_spawn_x;
                                    }
                                }
                            }
                        } else if (tok == "music:") {
                            stream >> phase.music;
                        } else if (tok == "when_clear_goto_phase:") {
                            stream >> phase.when_clear_goto_phase;
                        } else if (tok == "id:") {
                            int32_t enemy_id = -1;
                            if (stream >> enemy_id) {
                                if (phase.enemies.size() < 60) {
                                    stage_enemy_spawn_t sp{};
                                    sp.id = static_cast<uint32_t>(enemy_id);
                                    sp.spawn_x = default_spawn_x;
                                    phase.enemies.push_back(sp);
                                    explicit_x.push_back(false);
                                }
                            }
                        } else if (!phase.enemies.empty()) {
                            stage_enemy_spawn_t& cur = phase.enemies.back();
                            if (tok == "x:") {
                                if (stream >> cur.spawn_x) {
                                    explicit_x.back() = true;
                                }
                            } else if (tok == "y:") {
                                stream >> cur.spawn_y;
                            } else if (tok == "hp:") {
                                stream >> cur.hp;
                            } else if (tok == "times:") {
                                stream >> cur.times;
                            } else if (tok == "reserve:") {
                                stream >> cur.reserve;
                            } else if (tok == "<boss>" || tok == "boss:") {
                                cur.role = 2;
                                cur.is_boss = true;
                            } else if (tok == "<soldier>") {
                                cur.role = 1;
                                cur.is_soldier = true;
                                cur.times = 50;
                            } else if (tok == "join:") {
                                stream >> cur.join;
                            } else if (tok == "join_reserve:") {
                                stream >> cur.join_reserve;
                            } else if (tok == "ratio:") {
                                stream >> cur.ratio;
                            } else if (tok == "act:") {
                                stream >> cur.act;
                            }
                        }
                    }

                    if (active_stage != nullptr && active_stage->phases.size() < 100) {
                        active_stage->phases.push_back(std::move(phase));
                    }
                }
            }
        }
    }

    return !m_stages.empty();
}

const stage_definition_t* stage_manager_t::get_stage(uint32_t stage_id) const
{
    auto it = m_stages.find(stage_id);
    if (it != m_stages.end()) {
        return &it->second;
    }
    return nullptr;
}

void stage_manager_t::start_stage(uint32_t stage_id, global_t* world)
{
    m_current_stage_id = stage_id;
    m_current_phase = 0;
    m_phase_ticks = 0;
    m_cleared = false;
    m_failed = false;
    m_phase_spawned = false;
    m_active_queue.clear();

    const stage_definition_t* stage = get_stage(stage_id);
    if (!stage || stage->phases.empty()) return;

    spawn_phase_enemies(world, stage->phases[0]);
    if (!stage->phases[0].music.empty()) {
        get_bgm_manager().play(stage->phases[0].music);
    }
    m_phase_spawned = true;
}

const stage_phase_t* stage_manager_t::get_current_phase() const
{
    const stage_definition_t* stage = get_stage(m_current_stage_id);
    if (!stage || m_current_phase >= stage->phases.size()) {
        return nullptr;
    }
    return &stage->phases[m_current_phase];
}

void stage_manager_t::spawn_custom_wave(global_t* world, const std::vector<stage_enemy_spawn_t>& spawns)
{
    stage_phase_t temp{};
    temp.enemies = spawns;
    spawn_phase_enemies(world, temp);
}

bool stage_manager_t::advance_phase_and_spawn(global_t* world)
{
    const stage_definition_t* stage = get_stage(m_current_stage_id);
    if (!stage) {
        m_cleared = true;
        return false;
    }
    m_current_phase++;
    if (m_current_phase >= stage->phases.size()) {
        m_cleared = true;
        m_active_queue.clear();
        return false;
    }
    spawn_phase_enemies(world, stage->phases[m_current_phase]);
    if (!stage->phases[m_current_phase].music.empty()) {
        get_bgm_manager().play(stage->phases[m_current_phase].music);
    }
    return true;
}

// Authentic sequential single-slot spawner (0x0041B5D0 + 0x00437400):
// Each stage.dat entry spawns AT MOST 1 active entity at a time and replenishes
// from remaining_times only after its active slot dies/despawns.
void stage_manager_t::spawn_phase_enemies(global_t* world, const stage_phase_t& phase)
{
    m_active_queue.clear();
    m_phase_ticks = 0;
    m_phase_has_boss = false;
    if (!world) return;

    bool has_files = false;
    for (uint32_t f = 0; f < MAX_FILES; ++f) {
        if (world->files[f] != nullptr) {
            has_files = true;
            break;
        }
    }

    if (has_files) {
        stage_spawn_env_t env{};
        env.difficulty = m_difficulty;
        env.bg_width = m_bg_width;
        env.bg_zmin = m_bg_zmin;
        env.bg_zmax = m_bg_zmax;

        for (const auto& enemy : phase.enemies) {
            if (enemy.is_boss) {
                m_phase_has_boss = true;
            }
            // Authentic ratio rule: base 1 copy for 1P, + floor(ratio * (H - 1)) extra copies for multiplayer
            int32_t copies = 1;
            if (enemy.ratio > 0.0 && m_human_players > 1) {
                copies += static_cast<int32_t>(std::floor(enemy.ratio * static_cast<double>(m_human_players - 1)));
            }
            copies = std::clamp(copies, 1, 12);
            const uint32_t total_times = std::max<uint32_t>(1u, enemy.times);

            for (int32_t c = 0; c < copies; ++c) {
                stage_active_queue_slot_t q{};
                q.unit_state.id = static_cast<int32_t>(enemy.id);
                q.unit_state.spawn_x = enemy.spawn_x;
                q.unit_state.hp = enemy.hp;
                q.unit_state.reserve = enemy.reserve;
                q.unit_state.join_hp = enemy.join;
                q.unit_state.join_reserve = enemy.join_reserve;
                q.unit_state.act = enemy.act;
                q.unit_state.spawn_y = enemy.spawn_y;
                q.is_boss = enemy.is_boss;
                q.is_soldier = enemy.is_soldier;
                q.is_ambient_loop = (!is_character_spawn_id(world, static_cast<int32_t>(enemy.id)) && total_times >= 50u);
                q.active_obj_slot = spawn_unit(world, q.unit_state, 0, env);
                q.remaining_times = (total_times > 1u) ? (total_times - 1u) : 0u;
                q.cooldown = 0;
                m_active_queue.push_back(q);
            }
        }
        return;
    }

    // Minimal unit-test fallback when world->files are empty
    uint32_t current_slot = 10;
    for (const auto& enemy : phase.enemies) {
        while (current_slot < MAX_OBJECTS && world->is_object_exists[current_slot]) {
            current_slot++;
        }
        if (current_slot >= MAX_OBJECTS) break;
        object_t* obj = world->objects[current_slot];
        if (!obj) {
            obj = new object_t();
            world->objects[current_slot] = obj;
        }
        object_init(obj);
        obj->hp = enemy.hp;
        obj->max_hp = enemy.hp;
        obj->dark_hp = enemy.hp;
        obj->team = 5;
        obj->facing = FACING_LEFT;
        obj->x = ((enemy.spawn_x > 0) ? enemy.spawn_x : 600) + static_cast<int32_t>(lf2_random(0xC0 + current_slot, 200));
        obj->y = 0;
        obj->z = 150 + static_cast<int32_t>(lf2_random(0xD0 + current_slot, 150));
        obj->x_position = static_cast<double>(obj->x);
        obj->y_position = 0.0;
        obj->z_position = static_cast<double>(obj->z);
        world->is_object_exists[current_slot] = 1;
        current_slot++;
    }
}

void stage_manager_t::tick_active_spawns(global_t* world)
{
    if (!world || m_cleared || m_failed) return;
    m_phase_ticks++;

    auto is_slot_alive = [&](int32_t s) -> bool {
        if (s < 0 || s >= static_cast<int32_t>(MAX_OBJECTS)) return false;
        if (world->is_object_exists[s] == 0 || !world->objects[s]) return false;
        const object_t* o = world->objects[s];
        if (o->file && o->file->type == TYPE_CHARACTER) {
            // If converted to ally via join: (team == 1) or dead with no reserve, slot no longer blocks enemy respawn
            if (o->team != 5) return false;
            if (o->hp <= 0 && o->reserve < 2 && o->join_hp <= 0) return false;
        }
        return true;
    };

    if (m_phase_has_boss) {
        bool any_boss_left = false;
        for (const auto& q : m_active_queue) {
            if (q.is_boss && (q.remaining_times > 0 || is_slot_alive(q.active_obj_slot))) {
                any_boss_left = true;
                break;
            }
        }
        if (!any_boss_left) {
            for (auto& q : m_active_queue) {
                if (q.is_soldier || q.is_ambient_loop) {
                    q.remaining_times = 0;
                }
            }
        }
    }

    stage_spawn_env_t env{};
    env.difficulty = m_difficulty;
    env.bg_width = m_bg_width;
    env.bg_zmin = m_bg_zmin;
    env.bg_zmax = m_bg_zmax;

    for (auto& q : m_active_queue) {
        if (q.active_obj_slot >= 0 && !is_slot_alive(q.active_obj_slot)) {
            q.active_obj_slot = -1;
            q.cooldown = 18; // ~0.6s authentic respawn cadence
        }
        if (q.active_obj_slot < 0 && q.remaining_times > 0) {
            if (q.cooldown > 0) {
                q.cooldown--;
            } else {
                const int32_t idx = q.unit_state.spawned_count % 40;
                q.active_obj_slot = spawn_unit(world, q.unit_state, idx, env);
                if (q.active_obj_slot >= 0) {
                    q.remaining_times--;
                } else {
                    q.cooldown = 10;
                }
            }
        }
    }
}

bool stage_manager_t::has_pending_required_enemies(const global_t* world) const
{
    // Dwell at least 15 ticks per phase so type:5 spawners (criminal.dat / etc.dat) execute their initial opoints
    if (m_phase_ticks < 15) return true;
    for (const auto& q : m_active_queue) {
        if (q.remaining_times > 0 && !q.is_soldier && !q.is_ambient_loop &&
            is_character_spawn_id(world, q.unit_state.id)) {
            return true;
        }
    }
    return false;
}

// VERIFIED: LF2 0x0041b5d0
void stage_manager_t::update_stage(global_t* world, double camera_x)
{
    (void)camera_x;
    if (!world || m_cleared || m_failed) return;

    const stage_definition_t* stage = get_stage(m_current_stage_id);
    if (!stage || m_current_phase >= stage->phases.size()) return;

    tick_active_spawns(world);

    bool players_alive = false;
    for (uint32_t i = 0; i < 10; ++i) {
        if (world->is_object_exists[i] && world->objects[i] &&
            world->objects[i]->team != 5 && world->objects[i]->hp > 0) {
            players_alive = true;
            break;
        }
    }
    if (!players_alive) {
        m_failed = true;
        return;
    }

    bool enemies_alive = has_pending_required_enemies(world);
    if (!enemies_alive) {
        for (uint32_t i = 10; i < MAX_OBJECTS; ++i) {
            if (world->is_object_exists[i] && world->objects[i] &&
                (!world->objects[i]->file || world->objects[i]->file->type == TYPE_CHARACTER) &&
                world->objects[i]->team == 5 && world->objects[i]->hp > 0) {
                enemies_alive = true;
                break;
            }
        }
    }

    if (!enemies_alive) {
        m_current_phase++;
        if (m_current_phase >= stage->phases.size()) {
            m_cleared = true;
            m_active_queue.clear();
        } else {
            spawn_phase_enemies(world, stage->phases[m_current_phase]);
            if (!stage->phases[m_current_phase].music.empty()) {
                get_bgm_manager().play(stage->phases[m_current_phase].music);
            }
        }
    }
}

} // namespace lf2
""")
print("[OK-P3] Wrote sequential single-slot src/app/stage.h & src/app/stage.cpp")

# ==============================================================================
# P3-4. Mode Select (remove "不能播放錄影"), CPU Count 1:1 Fix, Stage Queue Hook,
#       opoint Birth-Tick Protection & Velocity Safety Clamp (src/app/app.cpp)
# ==============================================================================

# 4a. Remove MODE_PLAYBACK ("不能播放錄影") from Mode Select update & render
patch_once(
    "src/app/app.cpp",
    "kVisibleModes_skip_playback",
    r"""    if (m_mouse_x >= 250 && m_mouse_x <= 580) {
        for (int i = 0; i < 8; ++i) {
            const int y_top = 202 + i * 28;
            if (m_mouse_y >= y_top && m_mouse_y <= y_top + 24) {
                hovered = i;
                m_mode_cursor = i;
                break;
            }
        }
    }

    if (trig.up || is_any_player_key_just_pressed(ctrl_action_t::UP)) {
        m_mode_cursor = (m_mode_cursor + 7) % 8;
        play_ui_sound(SOUND_OK);
    } else if (trig.down || is_any_player_key_just_pressed(ctrl_action_t::DOWN)) {
        m_mode_cursor = (m_mode_cursor + 1) % 8;
        play_ui_sound(SOUND_OK);
    }

    const bool clicked = (hovered >= 0 && is_mouse_lbutton_just_pressed());
    if (clicked || trig.attack || is_any_player_key_just_pressed(ctrl_action_t::ATTACK)) {
        play_ui_sound(SOUND_OK);
        if (m_mode_cursor == MODE_QUIT) {
            change_scene(scene_t::TITLE);
        } else if (m_mode_cursor == MODE_DEMO) {
            start_demo_battle();
        } else if (m_mode_cursor == MODE_1ON1 || m_mode_cursor == MODE_2ON2) {
            enter_tournament_scene(static_cast<game_mode_t>(m_mode_cursor));
        } else if (m_mode_cursor == MODE_PLAYBACK) {
            enter_replay_browser();
        } else {
            m_selected_mode = static_cast<game_mode_t>(m_mode_cursor);
            change_scene(scene_t::CHAR_SELECT);
        }
    }""",
    r"""    // kVisibleModes_skip_playback: 7 clean modes skipping MODE_PLAYBACK (6)
    static constexpr int kVisibleModes[7] = { 0, 1, 2, 3, 4, 5, 7 };
    if (m_mode_cursor < 0 || m_mode_cursor >= 7) m_mode_cursor = 0;

    if (m_mouse_x >= 250 && m_mouse_x <= 580) {
        for (int i = 0; i < 7; ++i) {
            const int y_top = 208 + i * 30;
            if (m_mouse_y >= y_top && m_mouse_y <= y_top + 24) {
                hovered = i;
                m_mode_cursor = i;
                break;
            }
        }
    }

    if (trig.up || is_player_key_just_pressed(0, ctrl_action_t::UP) || is_player_key_just_pressed(1, ctrl_action_t::UP)) {
        m_mode_cursor = (m_mode_cursor + 6) % 7;
        play_ui_sound(SOUND_OK);
    } else if (trig.down || is_player_key_just_pressed(0, ctrl_action_t::DOWN) || is_player_key_just_pressed(1, ctrl_action_t::DOWN)) {
        m_mode_cursor = (m_mode_cursor + 1) % 7;
        play_ui_sound(SOUND_OK);
    }

    const bool clicked = (hovered >= 0 && is_mouse_lbutton_just_pressed());
    if (clicked || trig.attack || is_player_key_just_pressed(0, ctrl_action_t::ATTACK) || is_player_key_just_pressed(1, ctrl_action_t::ATTACK)) {
        play_ui_sound(SOUND_OK);
        const int chosen_mode = kVisibleModes[m_mode_cursor];
        if (chosen_mode == MODE_QUIT) {
            change_scene(scene_t::TITLE);
        } else if (chosen_mode == MODE_DEMO) {
            start_demo_battle();
        } else if (chosen_mode == MODE_1ON1 || chosen_mode == MODE_2ON2) {
            enter_tournament_scene(static_cast<game_mode_t>(chosen_mode));
        } else {
            m_selected_mode = static_cast<game_mode_t>(chosen_mode);
            change_scene(scene_t::CHAR_SELECT);
        }
    }"""
)

patch_once(
    "src/app/app.cpp",
    "render_7_visible_modes",
    r"""    for (int i = 0; i < 8; ++i) {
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
    }""",
    r"""    // render_7_visible_modes
    static constexpr int kRenderModes[7] = { 0, 1, 2, 3, 4, 5, 7 };
    for (int row = 0; row < 7; ++row) {
        const int i = kRenderModes[row];
        const int y = 208 + row * 30;
        if (row == m_mode_cursor) {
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

# 4b. Fix CPU Count off-by-one (only poll joined human players + arrow/enter keys, clamp [0, 8 - H], guard passive mouse hover)
patch_once(
    "src/app/app.cpp",
    "joined_human_cpu_count_fix",
    r"""    // 1. CPU Modal Dialog
    if (m_char_phase == char_select_phase_t::CPU_COUNT || m_modal_cpu_open) {
        m_char_phase = char_select_phase_t::CPU_COUNT;
        m_modal_cpu_open = true;

        int clicked_cpu = -1;
        for (int n = 0; n <= 7; ++n) {
            const int nx = 280 + n * 30;
            if (m_mouse_x >= nx && m_mouse_x <= nx + 21 && m_mouse_y >= 283 && m_mouse_y <= 304) {
                m_cpu_count = n;
                if (is_mouse_lbutton_just_pressed()) {
                    clicked_cpu = n;
                }
                break;
            }
        }

        if (trig.left || is_any_player_key_just_pressed(ctrl_action_t::LEFT)) {
            m_cpu_count = (m_cpu_count > 0) ? (m_cpu_count - 1) : 0;
            play_ui_sound(SOUND_OK);
        } else if (trig.right || is_any_player_key_just_pressed(ctrl_action_t::RIGHT)) {
            m_cpu_count = (m_cpu_count < 7) ? (m_cpu_count + 1) : 7;
            play_ui_sound(SOUND_OK);
        }

        if (clicked_cpu >= 0 || trig.attack || is_any_player_key_just_pressed(ctrl_action_t::ATTACK)) {
            // Fill CPU slots for remaining unjoined slots
            int cpus_needed = m_cpu_count;""",
    r"""    // joined_human_cpu_count_fix
    auto is_joined_human_pressed = [&](ctrl_action_t act) -> bool {
        bool any_h = false;
        for (int p = 0; p < 4; ++p) {
            if (m_slots[p].joined && m_slots[p].is_human) {
                any_h = true;
                if (is_player_key_just_pressed(p, act)) return true;
            }
        }
        return !any_h && is_player_key_just_pressed(0, act);
    };
    int human_joined_count = 0;
    for (int p = 0; p < 4; ++p) {
        if (m_slots[p].joined && m_slots[p].is_human) human_joined_count++;
    }
    const int max_cpus_allowed = std::clamp(8 - human_joined_count, 0, 7);

    // 1. CPU Modal Dialog
    if (m_char_phase == char_select_phase_t::CPU_COUNT || m_modal_cpu_open) {
        m_char_phase = char_select_phase_t::CPU_COUNT;
        m_modal_cpu_open = true;
        m_cpu_count = std::clamp(m_cpu_count, 0, max_cpus_allowed);

        static int16_t s_last_cpu_mx = -1;
        static int16_t s_last_cpu_my = -1;
        const bool mouse_moved = (m_mouse_x != s_last_cpu_mx || m_mouse_y != s_last_cpu_my);
        s_last_cpu_mx = m_mouse_x;
        s_last_cpu_my = m_mouse_y;

        int clicked_cpu = -1;
        for (int n = 0; n <= max_cpus_allowed; ++n) {
            const int nx = 280 + n * 30;
            if (m_mouse_x >= nx && m_mouse_x <= nx + 21 && m_mouse_y >= 283 && m_mouse_y <= 304) {
                if (mouse_moved || is_mouse_lbutton_just_pressed()) {
                    m_cpu_count = n;
                }
                if (is_mouse_lbutton_just_pressed()) {
                    clicked_cpu = n;
                }
                break;
            }
        }

        if (is_key_just_pressed(VK_LF2_LEFT) || is_joined_human_pressed(ctrl_action_t::LEFT)) {
            m_cpu_count = (m_cpu_count > 0) ? (m_cpu_count - 1) : 0;
            play_ui_sound(SOUND_OK);
        } else if (is_key_just_pressed(VK_LF2_RIGHT) || is_joined_human_pressed(ctrl_action_t::RIGHT)) {
            m_cpu_count = (m_cpu_count < max_cpus_allowed) ? (m_cpu_count + 1) : max_cpus_allowed;
            play_ui_sound(SOUND_OK);
        }

        if (clicked_cpu >= 0 || is_key_just_pressed(VK_LF2_RETURN) || is_joined_human_pressed(ctrl_action_t::ATTACK)) {
            for (int i = 0; i < 8; ++i) {
                if (!m_slots[i].is_human) {
                    m_slots[i].joined = false;
                    m_slots[i].is_ready = false;
                }
            }
            int cpus_needed = std::clamp(m_cpu_count, 0, max_cpus_allowed);"""
)

# Also prevent poll_menu_input() from latching unjoined P3/P4 keys ('J' == P4 LEFT in control.txt!)
patch_once(
    "src/app/app.cpp",
    "poll_menu_input_avoid_p3_p4_collision",
    r"""        if (p < 4) {
            up     = up     || is_player_key_down(p, ctrl_action_t::UP);
            down   = down   || is_player_key_down(p, ctrl_action_t::DOWN);
            right  = right  || is_player_key_down(p, ctrl_action_t::RIGHT);
            left   = left   || is_player_key_down(p, ctrl_action_t::LEFT);
            attack = attack || is_player_key_down(p, ctrl_action_t::ATTACK);
            jump   = jump   || is_player_key_down(p, ctrl_action_t::JUMP);
            defend = defend || is_player_key_down(p, ctrl_action_t::DEFEND);
        }""",
    r"""        // poll_menu_input_avoid_p3_p4_collision: only P1 (or joined human slots) drive global menu cursor
        if (p == 0 || (p < 4 && m_slots[p].joined && m_slots[p].is_human)) {
            up     = up     || is_player_key_down(p, ctrl_action_t::UP);
            down   = down   || is_player_key_down(p, ctrl_action_t::DOWN);
            right  = right  || is_player_key_down(p, ctrl_action_t::RIGHT);
            left   = left   || is_player_key_down(p, ctrl_action_t::LEFT);
            attack = attack || is_player_key_down(p, ctrl_action_t::ATTACK);
            jump   = jump   || is_player_key_down(p, ctrl_action_t::JUMP);
            defend = defend || is_player_key_down(p, ctrl_action_t::DEFEND);
        }"""
)

# Also make apply_p1_key_preset configure all 4 players without key collisions!
patch_once(
    "src/app/app.cpp",
    "non_overlapping_4p_presets",
    r"""void app_t::apply_p1_key_preset(int preset_id) {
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
    }""",
    r"""void app_t::apply_p1_key_preset(int preset_id) {
    // non_overlapping_4p_presets
    m_p1_key_preset = preset_id;
    auto bind_p = [&](int p, int u, int d, int l, int r, int a, int j, int df) {
        m_control_cfg.players[p].device = 0;
        m_control_cfg.players[p].keys[1] = u;
        m_control_cfg.players[p].keys[2] = d;
        m_control_cfg.players[p].keys[3] = l;
        m_control_cfg.players[p].keys[4] = r;
        m_control_cfg.players[p].keys[5] = a;
        m_control_cfg.players[p].keys[6] = j;
        m_control_cfg.players[p].keys[7] = df;
    };
    if (preset_id == 0) {
        bind_p(0, 'W', 'S', 'A', 'D', 'J', 'K', 'L');
        bind_p(1, VK_LF2_UP, VK_LF2_DOWN, VK_LF2_LEFT, VK_LF2_RIGHT, VK_LF2_NUMPAD1, VK_LF2_NUMPAD2, VK_LF2_NUMPAD3);
        bind_p(2, VK_LF2_NUMPAD8, VK_LF2_NUMPAD5, VK_LF2_NUMPAD4, VK_LF2_NUMPAD6, VK_LF2_NUMPAD7, VK_LF2_NUMPAD9, VK_LF2_ADD);
        bind_p(3, 'T', 'G', 'F', 'H', 'R', 'Y', 'U');
    } else if (preset_id == 1) {
        bind_p(0, VK_LF2_UP, VK_LF2_DOWN, VK_LF2_LEFT, VK_LF2_RIGHT, 'Z', 'X', 'C');
        bind_p(1, 'W', 'S', 'A', 'D', 'F', 'G', 'H');
        bind_p(2, 'I', 'K', 'J', 'L', 'U', 'O', 'P');
        bind_p(3, VK_LF2_NUMPAD8, VK_LF2_NUMPAD5, VK_LF2_NUMPAD4, VK_LF2_NUMPAD6, VK_LF2_NUMPAD1, VK_LF2_NUMPAD2, VK_LF2_NUMPAD3);
    } else {
        m_control_cfg.load_from_file("data/control.txt");
    }"""
)

# 4c. Pass human player count into stage_manager_t and drive tick_active_spawns + has_pending_required_enemies
patch_once(
    "src/app/app.cpp",
    "stage_mgr_set_human_player_count",
    r"""        m_stage_mgr.set_difficulty(m_difficulty);
        m_stage_mgr.set_bg_bounds(m_background.width, m_background.zboundary_min, m_background.zboundary_max);""",
    r"""        // stage_mgr_set_human_player_count
        int32_t stage_humans = 0;
        for (int s = 0; s < 4; ++s) {
            if (m_slots[s].joined && m_slots[s].is_human) stage_humans++;
        }
        m_stage_mgr.set_human_player_count(std::max(1, stage_humans));
        m_stage_mgr.set_difficulty(m_difficulty);
        m_stage_mgr.set_bg_bounds(m_background.width, m_background.zboundary_min, m_background.zboundary_max);"""
)

patch_once(
    "src/app/app.cpp",
    "stage_tick_active_spawns_and_pending_gate",
    r"""            bool enemies_alive = false;
            for (uint32_t i = 10; i < MAX_OBJECTS; ++i) {
                // stage_enemies_only_type_character
                if (m_world.is_object_exists[i] && m_world.objects[i] &&
                    m_world.objects[i]->file && m_world.objects[i]->file->type == TYPE_CHARACTER &&
                    m_world.objects[i]->team == 5 && m_world.objects[i]->hp > 0) {
                    enemies_alive = true;
                    break;
                }
            }""",
    r"""            // stage_tick_active_spawns_and_pending_gate
            m_stage_mgr.tick_active_spawns(&m_world);
            bool enemies_alive = m_stage_mgr.has_pending_required_enemies(&m_world);
            for (uint32_t i = 10; i < MAX_OBJECTS && !enemies_alive; ++i) {
                // stage_enemies_only_type_character
                if (m_world.is_object_exists[i] && m_world.objects[i] &&
                    m_world.objects[i]->file && m_world.objects[i]->file->type == TYPE_CHARACTER &&
                    m_world.objects[i]->team == 5 && m_world.objects[i]->hp > 0) {
                    enemies_alive = true;
                    break;
                }
            }"""
)

# 4d. Birth-tick opoint protection & positive-shaking opoint allowance + runaway edge velocity clamp
patch_once(
    "src/app/app.cpp",
    "opoint_birth_tick_guard",
    r"""    // 9. Per-object Loop 3: transforms, regen, frame advance, opoint/weapon break/team orders, ice/fire FX
    for (uint32_t i = 0; i < MAX_OBJECTS; ++i) {
        if (!m_world.is_object_exists[i] || !m_world.objects[i] || !m_world.objects[i]->file) continue;
        object_t* obj = m_world.objects[i];""",
    r"""    // opoint_birth_tick_guard
    uint8_t spawned_this_tick[MAX_OBJECTS]{};
    // 9. Per-object Loop 3: transforms, regen, frame advance, opoint/weapon break/team orders, ice/fire FX
    for (uint32_t i = 0; i < MAX_OBJECTS; ++i) {
        if (!m_world.is_object_exists[i] || !m_world.objects[i] || !m_world.objects[i]->file) continue;
        if (spawned_this_tick[i]) continue;
        object_t* obj = m_world.objects[i];"""
)

patch_once(
    "src/app/app.cpp",
    "opoint_allow_positive_attacker_shaking",
    r"""        const frame_t& cf = obj->file->frames[obj->frame_id1];
        if (cf.opoint.kind > 0 && cf.opoint.oid > 0 && obj->wait_counter == 0 &&
            !(obj->shaking != 0 && obj->file->type == TYPE_CHARACTER)) {""",
    r"""        const frame_t& cf = obj->file->frames[obj->frame_id1];
        // opoint_allow_positive_attacker_shaking
        if (cf.opoint.kind > 0 && cf.opoint.oid > 0 && obj->wait_counter == 0 &&
            !(obj->shaking < 0 && obj->file->type == TYPE_CHARACTER)) {"""
)

patch_once(
    "src/app/app.cpp",
    "mark_opoint_spawned_slot_birth",
    r"""                no->frame_id1 = cf.opoint.action;
                no->y_velocity = static_cast<double>(cf.opoint.dvy);""",
    r"""                // mark_opoint_spawned_slot_birth
                spawned_this_tick[ns] = 1;
                no->frame_id1 = cf.opoint.action;
                no->frame_id2 = 0xFFFFu;
                no->frame_id3 = cf.opoint.action;
                no->frame_id4 = cf.opoint.action;
                no->y_velocity = static_cast<double>(cf.opoint.dvy);"""
)

patch_once(
    "src/app/app.cpp",
    "clamp_runaway_edge_velocity",
    r"""        } else if (obj_type == TYPE_CHARACTER) {
            if (idx < 20) {
                const double min_x = (obj->team == 5) ? -300.0 : 0.0;
                if (obj->x_position < min_x) obj->x_position = min_x;
                if (static_cast<double>(bg_width) < obj->x_position) obj->x_position = static_cast<double>(bg_width);
            } else {
                if (obj->x_position < -100.0) obj->x_position = -100.0;
                if (static_cast<double>(bg_width) + 100.0 < obj->x_position) obj->x_position = static_cast<double>(bg_width) + 100.0;
            }""",
    r"""        } else if (obj_type == TYPE_CHARACTER) {
            // clamp_runaway_edge_velocity: never leave huge velocity oscillating out-of-bounds during collision!
            if (obj->x_velocity < -120.0 || obj->x_velocity > 120.0) obj->x_velocity = 0.0;
            if (obj->y_velocity < -120.0 || obj->y_velocity > 120.0) obj->y_velocity = 0.0;
            if (obj->z_velocity < -120.0 || obj->z_velocity > 120.0) obj->z_velocity = 0.0;
            if (idx < 20) {
                const double min_x = (obj->team == 5) ? -300.0 : 0.0;
                if (obj->x_position < min_x) { obj->x_position = min_x; if (obj->x_velocity < 0.0) obj->x_velocity = 0.0; }
                if (static_cast<double>(bg_width) < obj->x_position) { obj->x_position = static_cast<double>(bg_width); if (obj->x_velocity > 0.0) obj->x_velocity = 0.0; }
            } else {
                if (obj->x_position < -100.0) { obj->x_position = -100.0; if (obj->x_velocity < 0.0) obj->x_velocity = 0.0; }
                if (static_cast<double>(bg_width) + 100.0 < obj->x_position) { obj->x_position = static_cast<double>(bg_width) + 100.0; if (obj->x_velocity > 0.0) obj->x_velocity = 0.0; }
            }"""
)

# ==============================================================================
# P3-5. Export humanPlayers (P1..P4) & Reliable UI Sound Reload in main_web.cpp
# ==============================================================================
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

void ensure_ui_sounds_loaded() {
    auto& aud = lf2::get_audio_system();
    if (!aud.is_initialized()) {
        aud.init();
    }
    if (aud.get_loaded_count() < 5) {
        aud.load_sound(lf2::SOUND_JOIN, "data/m_join.wav");
        aud.load_sound(lf2::SOUND_OK, "data/m_ok.wav");
        aud.load_sound(lf2::SOUND_CANCEL, "data/m_cancel.wav");
        aud.load_sound(lf2::SOUND_PASS, "data/m_pass.wav");
        aud.load_sound(lf2::SOUND_END, "data/m_end.wav");
        aud.preload_fixed_battle_sounds();
    }
}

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
    ensure_ui_sounds_loaded();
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
    ensure_ui_sounds_loaded();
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

EMSCRIPTEN_KEEPALIVE int lf2_web_test_sound() {
    if (!g_app) return 0;
    ensure_ui_sounds_loaded();
    if (g_app->get_web_master_volume() == 0) {
        g_app->set_web_master_volume(85);
    }
    lf2::get_audio_system().set_mute(false);
    g_app->play_ui_sound(lf2::SOUND_PASS);
    g_app->play_ui_sound(lf2::SOUND_JOIN);
    if (!g_app->is_in_battle() && lf2::get_audio_system().get_active_kate_bgm_path().empty()) {
        if (!lf2::get_bgm_manager().is_playing()) {
            lf2::get_bgm_manager().play_track(lf2::BGM_TRACK_MAIN);
        }
    }
    return static_cast<int>(lf2::get_audio_system().get_loaded_count());
}

EMSCRIPTEN_KEEPALIVE void lf2_web_refill_mp() {
    if (!g_app) return;
    ensure_ui_sounds_loaded();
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
    ensure_ui_sounds_loaded();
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
    ensure_ui_sounds_loaded();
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
    const int scene_id = static_cast<int>(g_app->get_scene());

    ss << "{";
    ss << "\"scene\":" << scene_id << ",";
    ss << "\"modeCursor\":" << g_app->get_mode_cursor() << ",";
    ss << "\"charPhase\":" << static_cast<int>(g_app->get_char_select_phase()) << ",";
    ss << "\"editionIdx\":" << g_app->get_edition_index() << ",";
    ss << "\"p1Preset\":" << g_app->get_p1_key_preset() << ",";
    ss << "\"p1UpVk\":" << cfg.players[0].keys[1] << ",";
    ss << "\"inBattle\":" << (g_app->is_in_battle() ? "true" : "false") << ",";
    ss << "\"stageId\":" << g_app->get_current_stage_id() << ",";
    ss << "\"stagePhase\":" << g_app->get_stage_manager().get_current_phase_index() << ",";
    ss << "\"activeBgId\":" << abg.id << ",";
    ss << "\"activeBgName\":\"" << json_escape(abg.name) << "\",";
    ss << "\"activeBgWidth\":" << abg.width << ",";
    ss << "\"loadedFiles\":" << g_app->get_loaded_file_count() << ",";
    ss << "\"rosterCount\":" << roster.size() << ",";
    ss << "\"bgCount\":" << g_app->get_backgrounds().size() << ",";
    ss << "\"lf2net\":" << (g_app->is_lf2net_unlocked() ? "true" : "false") << ",";
    ss << "\"paused\":" << (g_app->is_battle_paused() ? "true" : "false") << ",";
    ss << "\"fastForward\":" << (g_app->is_fast_forward() ? "true" : "false") << ",";
    ss << "\"unlimitedMp\":" << (g_app->is_unlimited_mp() ? "true" : "false") << ",";
    ss << "\"functionLocked\":" << (g_app->get_fkey_lock_state() == 2 ? "true" : "false") << ",";
    ss << "\"functionUnlocked\":" << (g_app->can_use_battle_helpers() ? "true" : "false") << ",";
    ss << "\"stageMode\":" << (g_app->get_selected_mode() == lf2::MODE_STAGE ? "true" : "false") << ",";
    ss << "\"roundEnding\":" << (g_app->get_round_counter() != 0 ? "true" : "false") << ",";
    ss << "\"playback\":" << (g_app->get_replay_player().is_open() ? "true" : "false") << ",";
    ss << "\"hudVisible\":" << (g_app->is_hud_visible() ? "true" : "false") << ",";
    ss << "\"functionUses\":[" << g_app->get_f6_uses() << "," << g_app->get_f7_uses() << ","
       << g_app->get_f8_uses() << "," << g_app->get_f9_uses() << "],";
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

    // Export joined human players P1..P4 in CHAR_SELECT / LOADING / BATTLE / TOURNAMENT
    ss << "\"humanPlayers\":[";
    bool first_hp = true;
    const bool track_slots = (scene_id == 2 || scene_id == 3 || scene_id == 4 || scene_id == 6 || scene_id == 7);
    if (track_slots) {
        for (int p = 0; p < 4; ++p) {
            const auto& sl = g_app->get_slot(p);
            if (!sl.joined || !sl.is_human) continue;

            int resolved_char_id = -1;
            std::string resolved_name = "Random";
            bool is_random = false;

            if (g_app->is_in_battle()) {
                for (int o = 0; o < 8; ++o) {
                    if (world.is_object_exists[o] && world.objects[o] && world.objects[o]->file &&
                        static_cast<int>(world.objects[o]->owner) == p) {
                        resolved_char_id = static_cast<int>(world.objects[o]->file->id);
                        resolved_name = world.objects[o]->file->name;
                        break;
                    }
                }
            }
            if (resolved_char_id < 0) {
                if (sl.roster_idx > 0 && sl.roster_idx < static_cast<int>(roster.size()) &&
                    roster[static_cast<size_t>(sl.roster_idx)].id != lf2::RANDOM_ROSTER_ID) {
                    resolved_char_id = static_cast<int>(roster[static_cast<size_t>(sl.roster_idx)].id);
                    resolved_name = roster[static_cast<size_t>(sl.roster_idx)].name;
                } else {
                    is_random = true;
                }
            }

            if (!first_hp) ss << ",";
            first_hp = false;
            ss << "{\"slot\":" << p
               << ",\"label\":\"P" << (p + 1) << "\""
               << ",\"team\":" << sl.team
               << ",\"ready\":" << (sl.is_ready ? "true" : "false")
               << ",\"isRandom\":" << (is_random ? "true" : "false")
               << ",\"charId\":" << resolved_char_id
               << ",\"name\":\"" << json_escape(resolved_name) << "\"}";
        }
    }
    ss << "],";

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
               << ",\"team\":" << o->team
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
    for (uint32_t i = 8; i < lf2::MAX_OBJECTS && shown < 25; ++i) {
        if (world.is_object_exists[i] && world.objects[i] && world.objects[i]->file) {
            if (!first_s) ss << ",";
            first_s = false;
            shown++;
            const auto* o = world.objects[i];
            ss << "{\"slot\":" << i
               << ",\"id\":" << o->file->id
               << ",\"type\":" << o->file->type
               << ",\"name\":\"" << json_escape(o->file->name) << "\""
               << ",\"hp\":" << o->hp
               << ",\"x\":" << o->x
               << ",\"y\":" << o->y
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
    ensure_ui_sounds_loaded();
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
print("[OK-P3] Wrote updated src/app/main_web.cpp")
print("[ALL PHASE 3 C++ PATCHES DONE]")
