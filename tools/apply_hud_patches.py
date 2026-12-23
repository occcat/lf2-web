"""Draw health for opponents outside the eight fixed player slots, including stages."""
from apply_phase6_patches import patch_once

patch_once(
    "src/graphics/renderer.h", "struct opponent_hp_t",
    "struct global_t;",
    """struct global_t;

struct opponent_hp_t {
    int slot, x, y, hp, maximum, width;
};""",
)
patch_once(
    "src/graphics/renderer.h", "draw_opponent_hp",
    "    void draw_hud_panels(const global_t* world, int32_t counter_12 = 0);",
    """    void draw_hud_panels(const global_t* world, int32_t counter_12 = 0);
    static std::vector<opponent_hp_t> opponent_hp(const global_t& world, uint32_t team,
                                                int camera_x, int camera_y, int width, int height);
    void draw_opponent_hp(const std::vector<opponent_hp_t>& enemies);""",
)
patch_once(
    "src/graphics/renderer.cpp", "renderer_t::opponent_hp",
    "void renderer_t::draw_hud_panels(const global_t* world, int32_t counter_12) {",
    """std::vector<opponent_hp_t> renderer_t::opponent_hp(const global_t& world, uint32_t team,
                                                     int camera_x, int camera_y, int width, int height) {
    std::vector<opponent_hp_t> enemies;
    for (uint32_t i = 0; i < MAX_OBJECTS; ++i) {
        if (!world.is_object_exists[i]) continue;
        const auto* o = world.objects[i];
        if (!o || !o->file || o->file->type != TYPE_CHARACTER || o->team == team ||
            o->file->id == CRIMINAL_DAT || o->hp <= 0 || o->max_hp <= 0 ||
            o->blink_time <= -25 || o->frame_id1 >= MAX_FRAMES) continue;
        const auto& frame = o->file->frames[o->frame_id1];
        if (!frame.present || frame.pic == 999) continue;
        const int x = o->x + static_cast<int>(o->_unknown2) - camera_x;
        const int foot = o->z + o->y - camera_y;
        if (x < 0 || x >= width || foot < 108 || foot > height + 40) continue;
        // Anchor to the standing pose to keep the label steady through attack frames.
        const int left = std::clamp(x - 24, 1, width - 49);
        const int top = std::clamp(foot - std::clamp(o->file->frames[0].centery, 38, 105) - 20,
                                   111, height - 18);
        int y = top;
        for (const auto& prev : enemies) {
            if (std::abs(prev.x - left) < 49 && std::abs(prev.y - y) < 18)
                y = std::max(111, prev.y - 18);
        }
        const int fill = std::clamp<int64_t>((46LL * o->hp + o->max_hp - 1) / o->max_hp, 1, 46);
        enemies.push_back({static_cast<int>(i), left, std::max(111, y), o->hp, o->max_hp, fill});
    }
    return enemies;
}

void renderer_t::draw_opponent_hp(const std::vector<opponent_hp_t>& enemies) {
    for (const auto& bar : enemies) {
        const auto label = std::to_string(bar.hp);
        const int tx = bar.x + 24 - static_cast<int>(label.size()) * 4;
        draw_text(label, tx, bar.y, 255, 246, 232, 1, true);
        draw_rect(bar.x, bar.y + 10, 48, 6, 26, 17, 24, 220, true);
        draw_rect(bar.x + 1, bar.y + 11, bar.width, 4, 250, 84, 88, 255, true);
        draw_rect(bar.x + 1, bar.y + 11, bar.width, 1, 255, 146, 136, 255, true);
    }
}

void renderer_t::draw_hud_panels(const global_t* world, int32_t counter_12) {""",
)
patch_once(
    "src/app/app.h", "visible_opponents()",
    "    bool is_hud_visible() const { return m_hud_visible; }",
    """    bool is_hud_visible() const { return m_hud_visible; }
    std::vector<opponent_hp_t> visible_opponents() const {
        if (!m_in_battle || !m_hud_visible) return {};
        uint32_t team = 1;
        for (const auto& slot : m_slots) {
            if (slot.joined && slot.is_human) { team = slot.team; break; }
        }
        return renderer_t::opponent_hp(m_world, team, m_camera.x, m_camera.y, WINDOW_WIDTH, WINDOW_HEIGHT);
    }""",
)
patch_once(
    "src/app/app.cpp", "m_graphics.draw_opponent_hp(",
    "        m_graphics.draw_hud_panels(&m_world, m_counter_12);",
    """        m_graphics.draw_opponent_hp(visible_opponents());
        m_graphics.draw_hud_panels(&m_world, m_counter_12);""",
)
patch_once(
    "src/app/main_web.cpp", "g_app->visible_opponents()",
    r'''    ss << "\"fighters\":[";''',
    r'''    ss << "\"opponents\":[";
    bool first_enemy = true;
    for (const auto& enemy : g_app->visible_opponents()) {
        if (!first_enemy) ss << ",";
        first_enemy = false;
        ss << "{\"slot\":" << enemy.slot << ",\"hp\":" << enemy.hp
           << ",\"maxHp\":" << enemy.maximum << ",\"x\":" << enemy.x << ",\"y\":" << enemy.y << "}";
    }
    ss << "],";
    ss << "\"fighters\":[";''',
)
patch_once(
    "src/app/app.cpp", "const int enemy_x = WINDOW_WIDTH",
    "        m_graphics.draw_text_opaque(ebuf, 0x285, 0x6e, 0, 0xff00ff, 1);",
    """        const int enemy_x = WINDOW_WIDTH - 10 - static_cast<int>(std::strlen(ebuf)) * 8;
        m_graphics.draw_text_opaque(ebuf, enemy_x, 0x6e, 0, 0xff00ff, 1);""",
)
