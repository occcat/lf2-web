"""Give the Web room a deterministic, externally clocked battle loop."""
from pathlib import Path

SOURCE = Path(__file__).resolve().parent / "online"
SRC = SOURCE.parent.parent / "LF2-decomp/lifted/src"


def edit(path, before, after):
    target = SRC / path
    text = target.read_text(encoding="utf-8")
    if text.count(before) != 1:
        raise RuntimeError(f"Expected one online patch anchor in {path}: {before[:90]!r}")
    target.write_text(text.replace(before, after), encoding="utf-8", newline="\n")


header = "app/app.h"
app = "app/app.cpp"
web = "app/main_web.cpp"

edit(header, "    void step_battle_frame();", """    void step_battle_frame();
    bool online_begin(int mode, int map, int difficulty, uint32_t seed,
                      int local, const uint32_t (&slots)[8]);
    int online_step(uint32_t frame, const uint32_t (&actions)[4]);
    int online_input();
    void online_clear_input() { m_online.held = m_online.pressed = 0; }
    void online_catchup(bool enabled);
    void online_end();
    uint32_t online_hash() const;
    bool is_online() const { return m_online.active; }
    int online_local_slot() const { return m_online.local; }
    int online_result() const { return m_online.result; }
    uint32_t online_frame() const { return m_online.frame; }
    bool is_catching_up() const { return m_online.catching_up; }""")
edit(header, "    void on_key_down(uint8_t vk);", """    struct online_state_t {
        bool active = false, catching_up = false;
        int local = -1, result = 0;
        uint32_t frame = 0, seed = 0;
        uint8_t inputs[4]{}, held = 0, pressed = 0;
        game_mode_t saved_mode = MODE_VS;
        int saved_map = 0, saved_stage = 0, saved_difficulty = 1;
        bool saved_unlock = false, saved_helpers = false, saved_debug = false;
        char_slot_ui_t saved_slots[8]{};
    } m_online;
    void online_key(uint8_t vk, bool down);
    void on_key_down(uint8_t vk);""")
edit(header, "        return renderer_t::opponent_hp(m_world, team,",
     """        if (is_online()) team = m_slots[m_online.local].team;
        return renderer_t::opponent_hp(m_world, team,""")
edit(header, "return m_selected_mode == MODE_VS || is_herofighter_unlocked();",
     "return !is_online() && (m_selected_mode == MODE_VS || is_herofighter_unlocked());")

# A procedural survival wave does not call start_stage. Reset its queue and
# cursors as well as the visible stage ID, even if a previous game was cleared.
edit("app/stage.h", "    void start_stage(uint32_t stage_id, global_t* world);",
     """    void reset_runtime(uint32_t stage_id);
    uint32_t online_hash() const;
    void start_stage(uint32_t stage_id, global_t* world);""")
edit("app/stage.cpp", "void stage_manager_t::start_stage(uint32_t stage_id, global_t* world)",
     "void stage_manager_t::reset_runtime(uint32_t stage_id)")
edit("app/stage.cpp", """    m_phase_spawned = false;
    m_active_queue.clear();

    const stage_definition_t* stage = get_stage(stage_id);""",
     """    m_phase_spawned = false;
    m_phase_has_boss = false;
    m_active_queue.clear();
}

uint32_t stage_manager_t::online_hash() const {
    uint32_t h = 2166136261u;
    auto add = [&](uint32_t v) { h = (h ^ v) * 16777619u; };
    add(m_current_stage_id);
    add(m_current_phase);
    add(m_phase_ticks);
    add(m_phase_spawned);
    add(m_phase_has_boss);
    add(m_cleared);
    add(m_failed);
    add(s_hero_bag_cursor);
    for (int32_t id : s_hero_bag) add(id);
    for (const auto& q : m_active_queue) {
        add(q.unit_state.id);
        add(q.unit_state.spawned_count);
        add(q.active_obj_slot);
        add(q.remaining_times);
        add(q.cooldown);
    }
    return h;
}

void stage_manager_t::start_stage(uint32_t stage_id, global_t* world)
{
    reset_runtime(stage_id);
    const stage_definition_t* stage = get_stage(stage_id);""")
edit("core/random.h", "uint32_t lf2_random_get_index();",
     "uint32_t lf2_random_first_index();\nuint32_t lf2_random_get_index();")
edit("core/random.cpp", "uint32_t lf2_random_get_index() {",
     "uint32_t lf2_random_first_index() { return s_random_i; }\n\nuint32_t lf2_random_get_index() {")

edit(app, "#include <chrono>", "#include <chrono>\n#include <cstdlib>")
edit(app, "void app_t::update_battle() {",
     (SOURCE / "engine.inc").read_text(encoding="utf-8") + "\nvoid app_t::update_battle() {")
edit(app, "            enter_net_lobby();", """#ifdef __EMSCRIPTEN__
            EM_ASM({ if (window.__lf2OpenOnline) window.__lf2OpenOnline(); });
#else
            enter_net_lobby();
#endif""")
edit(app, "    if (!m_has_playback_replay && m_control_cfg.replay_mode != 0",
     "    if (!is_online() && !m_has_playback_replay && m_control_cfg.replay_mode != 0")
edit(app, "void app_t::update() {", """void app_t::update() {
    if (is_online()) return; // A waiting client must not consume input or simulation ticks.""")
edit(app, "void app_t::reset_input() {",
     """void app_t::reset_input() {
    std::memset(m_key_pending_up, 0, sizeof(m_key_pending_up));
    std::memset(m_key_pressed_since_update, 0, sizeof(m_key_pressed_since_update));
    m_mouse_lbutton_pressed_since_update = m_mouse_lbutton_pending_up = false;""")
for action in ("down", "up"):
    signature = f"void app_t::on_key_{action}(uint8_t vk) {{"
    down = "true" if action == "down" else "false"
    edit(app, signature, signature + f"\n    if (is_online()) return online_key(vk, {down});")
edit(app, "                m_active_state = 0;",
     "                m_active_state = 0;\n                online_clear_input();")
edit(app, "                slot_types[i] = static_cast<int32_t>(slot) + 1;", """                if (is_online()) {
                    // -1 selects packed input. Index by owner, not compressed world index.
                    slot_types[i] = -1;
                    net_local_inputs[i] = m_online.inputs[slot];
                } else {
                    slot_types[i] = static_cast<int32_t>(slot) + 1;
                }""")
edit(app, "        input_dispatch_ctx_t dispatch_ctx{};", """        if (is_online()) {
            slot_latch_local_inputs(&m_world, slot_types, net_local_inputs, 0, false);
        }
        input_dispatch_ctx_t dispatch_ctx{};""")
edit(app, """    if (m_input_phase == 0) {
        if (!net_active) {""", """    if (!is_online() && m_input_phase == 0) {
        if (!net_active) {""")
edit(app, "    m_volume_level = pct * 10;", """    m_volume_level = pct * 10;
    if (is_catching_up()) pct = 0;""")

# Rendering is kept on SDL's original Web loop. Only online_step drives the
# simulation. Catch-up can consume a whole batch without drawing intermediate frames.
edit(web, "    g_app->process_events();", """    g_app->process_events();
    if (g_app->is_online()) {
        const uint32_t now = SDL_GetTicks();
        const uint32_t elapsed = now - g_last_time;
        if (elapsed >= lf2::TICK_STEP_BATTLE_MS) {
            g_last_time = now - elapsed % lf2::TICK_STEP_BATTLE_MS;
            if (!g_app->is_catching_up()) g_app->render();
        }
        return;
    }""")
edit(web, 'extern "C" {', 'extern "C" {\n\n' + (SOURCE / "bridge.inc").read_text(encoding="utf-8"))
for name in ("unlock_lf2net", "toggle_hitbox_debug", "set_edition_index", "reload_edition",
             "set_p1_preset", "refill_mp", "trigger_p1_frame", "quick_vs", "quick_stage"):
    signature, = (line for line in (SRC / web).read_text(encoding="utf-8").splitlines()
                  if line.startswith("EMSCRIPTEN_KEEPALIVE") and f" lf2_web_{name}(" in line)
    edit(web, signature + "\n    if (!g_app)", signature + "\n    if (!g_app || g_app->is_online())")
edit(web, '    ss << "{";', r'''    ss << "{";
    ss << "\"online\":" << (g_app->is_online() ? "true" : "false") << ",";
    ss << "\"localSlot\":" << g_app->online_local_slot() << ",";
    ss << "\"onlineFrame\":" << g_app->online_frame() << ",";
    ss << "\"onlineResult\":" << g_app->online_result() << ",";
    ss << "\"survivalWave\":" << (g_app->is_survival_stage() ?
        g_app->get_survival_manager().get_current_wave() : 0) << ",";''')
edit(web, r'''               << ",\"team\":" << o->team''',
     r'''               << ",\"owner\":" << o->owner
               << ",\"team\":" << o->team''')
