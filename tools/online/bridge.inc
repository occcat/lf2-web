// Browser and headless tests use the same synchronous simulation interface.
EMSCRIPTEN_KEEPALIVE int lf2_web_online_begin(int mode, int map, int difficulty, uint32_t seed,
        int local, uint32_t s0, uint32_t s1, uint32_t s2, uint32_t s3,
        uint32_t s4, uint32_t s5, uint32_t s6, uint32_t s7) {
    if (!g_app) return 0;
    ensure_ui_sounds_loaded();
    return g_app->online_begin(mode, map, difficulty, seed, local, {s0,s1,s2,s3,s4,s5,s6,s7});
}

EMSCRIPTEN_KEEPALIVE int lf2_web_online_step(uint32_t frame, uint32_t p0, uint32_t p1,
                                            uint32_t p2, uint32_t p3) {
    return g_app ? g_app->online_step(frame, {p0, p1, p2, p3}) : 0;
}

EMSCRIPTEN_KEEPALIVE int lf2_web_online_input() {
    return g_app ? g_app->online_input() : 0;
}

EMSCRIPTEN_KEEPALIVE void lf2_web_online_clear_input() {
    if (g_app) g_app->online_clear_input();
}

EMSCRIPTEN_KEEPALIVE void lf2_web_online_catchup(int enabled) {
    if (g_app) g_app->online_catchup(enabled != 0);
}

EMSCRIPTEN_KEEPALIVE uint32_t lf2_web_online_hash() {
    return g_app ? g_app->online_hash() : 0;
}

EMSCRIPTEN_KEEPALIVE void lf2_web_online_end() {
    if (!g_app || !g_app->is_online()) return;
    g_app->online_end();
    g_last_time = SDL_GetTicks();
    g_app->render();
}

EMSCRIPTEN_KEEPALIVE const char* lf2_web_online_options() {
    if (!g_app || !g_app->is_manifest_loaded()) return "{}";
    std::ostringstream ss;
    ss << "{\"fighters\":[";
    const auto& roster = lf2::get_game_roster();
    for (size_t i = 1; i < roster.size(); ++i) {
        if (i > 1) ss << ",";
        ss << roster[i].id;
    }
    ss << "],\"maps\":[";
    for (const auto& bg : g_app->get_backgrounds()) {
        ss << "{\"id\":" << bg.id << ",\"name\":\"" << json_escape(bg.name) << "\"},";
    }
    ss << "{\"id\":99,\"name\":\"Arena 99\"}],\"stages\":[";
    bool first = true;
    for (uint32_t id = 0; id < 50; ++id) {
        const auto* stage = g_app->get_stage_manager().get_stage(id);
        if (!stage || stage->phases.empty()) continue;
        if (!first) ss << ",";
        ss << id;
        first = false;
    }
    ss << "]}";
    g_state_json_buf = ss.str();
    return g_state_json_buf.c_str();
}
