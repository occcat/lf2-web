"""Reuse normal local battle setup for F7 after a result, without rerolling selections."""
from apply_phase6_patches import patch_once

header = "src/app/app.h"
app = "src/app/app.cpp"

patch_once(
    header, "bool can_rematch() const;",
    "    int32_t get_round_counter() const { return m_round_counter; }",
    """    int32_t get_round_counter() const { return m_round_counter; }
    bool can_rematch() const;""",
)
patch_once(
    header, "m_round_roster",
    "    void start_battle();",
    """    int m_round_roster[8]{};
    int32_t m_round_bg{0};
    void start_battle(bool rematch = false);""",
)
patch_once(
    app, "bool app_t::can_rematch() const",
    "void app_t::start_battle() {",
    """bool app_t::can_rematch() const {
    return m_in_battle && m_round_counter > 0 && m_round_counter < 350 &&
        (m_selected_mode == MODE_VS || m_selected_mode == MODE_STAGE) &&
        can_use_battle_helpers() && m_fkey_state < 2 && !m_has_playback_replay &&
        !(m_net_mgr && m_net_mgr->is_connected());
}

void app_t::start_battle(bool rematch) {""",
)
patch_once(
    app, "rematch ? m_round_bg",
    "    int32_t chosen_bg_id = m_selected_bg_id;",
    "    int32_t chosen_bg_id = rematch ? m_round_bg : m_selected_bg_id;",
)
patch_once(
    app, "m_round_bg = chosen_bg_id",
    "    if (const background_t* selected_bg = find_background(chosen_bg_id)) {",
    """    m_round_bg = chosen_bg_id;
    if (const background_t* selected_bg = find_background(chosen_bg_id)) {""",
)
patch_once(
    app, "rematch ? m_round_roster",
    """        int r_idx = m_slots[i].roster_idx;
        if (r_idx <= 0 || r_idx >= static_cast<int>(roster.size())) {""",
    """        int r_idx = rematch ? m_round_roster[i] : m_slots[i].roster_idx;
        if (r_idx <= 0 || r_idx >= static_cast<int>(roster.size())) {""",
)
patch_once(
    app, "m_round_roster[i] = r_idx",
    "        const auto& entry = roster[r_idx];",
    """        m_round_roster[i] = r_idx;
        const auto& entry = roster[r_idx];""",
)
patch_once(
    app, "m_stage_mgr.reset_runtime(stage_id);",
    "            m_stage_mgr.spawn_custom_wave(&m_world, wave.spawns);",
    """            // Custom survival bypasses start_stage. Drop the previous stage's queue.
            m_stage_mgr.reset_runtime(stage_id);
            m_stage_mgr.spawn_custom_wave(&m_world, wave.spawns);""",
)
patch_once(
    app, "fk == VK_LF2_F7 && can_rematch()",
    "                        dispatch_fkey_action(fk, local_rec);",
    """                        // Do not write a rematch into either round's replay input.
                        if (fk == VK_LF2_F7 && can_rematch()) {
                            if (m_replay_recorder.is_recording()) {
                                m_replay_recorder.finish_recording();
                                trigger_recording_notify(2, m_rec_notify_filename);
                            }
                            reset_input();
                            get_audio_system().stop_all();
                            get_audio_system().set_kate_bgm_paused(false);
                            get_bgm_manager().set_paused(false);
                            m_graphics.set_bg_anim_paused(false);
                            m_graphics.reset_bg_anim();
                            start_battle(true);
                            return;
                        }
                        dispatch_fkey_action(fk, local_rec);""",
)
patch_once(
    "src/app/main_web.cpp", "g_app->can_rematch()",
    r'''    ss << "\"roundEnding\":" << (g_app->get_round_counter() != 0 ? "true" : "false") << ",";''',
    r'''    ss << "\"roundEnding\":" << (g_app->get_round_counter() != 0 ? "true" : "false") << ",";
    ss << "\"canRematch\":" << (g_app->can_rematch() ? "true" : "false") << ",";''',
)
