// Included by the scratch visual QA build only.
#include <cstdio>
#include <cstdlib>
#include <set>
#include <vector>

namespace lf2 {
SDL_Surface* qa_visual_surface = nullptr;

SDL_Renderer* qa_visual_device() {
    SDL_Surface* surface = SDL_CreateRGBSurfaceWithFormat(
        0, WINDOW_WIDTH, WINDOW_HEIGHT, 32, SDL_PIXELFORMAT_RGB888);
    if (!surface) return nullptr;
    SDL_Renderer* renderer = SDL_CreateSoftwareRenderer(surface);
    if (!renderer) {
        SDL_FreeSurface(surface);
        return nullptr;
    }
    qa_visual_surface = surface;
    return renderer;
}
}

namespace {
std::set<uint32_t> visual_requested;
std::vector<std::string> visual_records;
std::string visual_json;
bool visual_enabled = false;
bool visual_entered = false;

void qa_visual_capture(const char* phase, int tick, const lf2::object_t& p) {
    if (!visual_enabled || !p.file || visual_records.size() >= 16) return;
    g_app->render();
    if (!lf2::qa_visual_surface) return;
    const auto& camera = g_app->get_camera();
    const int pic = p.frame_id1 < lf2::MAX_FRAMES ? int(p.file->frames[p.frame_id1].pic) : -1;
    const auto name = "/frame-" + std::to_string(visual_records.size()) + ".bmp";
    if (SDL_SaveBMP(lf2::qa_visual_surface, name.c_str()) != 0) return;
    std::ostringstream record;
    record << R"({"path":")" << name << R"(","phase":")" << phase
           << R"(","tick":)" << tick << R"(,"fighter":)" << p.file->id
           << R"(,"frame":)" << p.frame_id1 << R"(,"facing":)" << int(p.facing)
           << R"(,"x":)" << p.x - camera.x << R"(,"y":)" << p.z + p.y - camera.y
           << R"(,"palette":)" << p.pic_no_gain << R"(,"pic":)" << pic
           << R"(,"blink":)" << p.blink_time << "}";
    visual_records.push_back(record.str());
}

void qa_visual_step(int tick, int held, const lf2::object_t& p, bool injured, bool first_hit) {
    if (!visual_enabled) return;
    if (visual_requested.erase(p.frame_id1)) {
        qa_visual_capture("action", tick, p);
        visual_entered = true;
    }
    if (held > 1 && tick == held - 1) qa_visual_capture("held", tick, p);
    if (held > 1 && tick == held + 3) qa_visual_capture("released", tick, p);
    if (injured && first_hit) qa_visual_capture("impact", tick, p);
    if (!visual_entered && tick == 0) qa_visual_capture("first-tick", tick, p);
}
}

extern "C" EMSCRIPTEN_KEEPALIVE void qa_visual_select(const char* frames) {
    visual_enabled = true;
    visual_entered = false;
    visual_requested.clear();
    for (const char* next = frames; *next;) {
        char* end = nullptr;
        const auto frame = std::strtoul(next, &end, 10);
        if (end == next) break;
        visual_requested.insert(frame);
        next = *end == ',' ? end + 1 : end;
    }
    for (size_t i = 0; i < visual_records.size(); ++i) {
        std::remove(("/frame-" + std::to_string(i) + ".bmp").c_str());
    }
    visual_records.clear();
}

extern "C" EMSCRIPTEN_KEEPALIVE const char* qa_visual_result() {
    visual_json = "[";
    for (const auto& record : visual_records) {
        if (visual_json.size() > 1) visual_json += ",";
        visual_json += record;
    }
    visual_json += "]";
    return visual_json.c_str();
}
