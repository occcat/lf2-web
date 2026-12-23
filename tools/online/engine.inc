// Included in app.cpp inside namespace lf2. Network I/O stays in the Web client.
// No wall clock, SDL key state or local player preference enters an online tick.
bool app_t::online_begin(int mode, int map, int difficulty, uint32_t seed,
                         int local, const uint32_t (&slots)[8]) {
    if (!m_manifest_loaded || mode < 0 || mode > 2 || difficulty < -1 || difficulty > 2 ||
        local < 0 || local >= 4) return false;
    if (mode == 0 && !find_background(map)) return false;
    if (mode == 1) {
        const auto* stage = m_stage_mgr.get_stage(map);
        if (map < 0 || map >= 50 || !stage || stage->phases.empty()) return false;
    }
    if (mode == 2 && map != 50) return false;

    const auto& roster = get_game_roster();
    char_slot_ui_t players[8]{};
    uint32_t teams = 0;
    for (int i = 0; i < 8; ++i) {
        if (!slots[i]) continue;
        const uint32_t id = slots[i] & 0xffffu;
        const uint32_t team = (slots[i] >> 16) & 0xffu;
        const bool ai = (slots[i] & 0x1000000u) != 0;
        if ((slots[i] >> 25) || team < 1 || team > 4 || (mode && team != 1) ||
            (!ai && i >= 4) || (ai && i == local)) return false;
        const auto it = std::find_if(roster.begin(), roster.end(),
            [id](const auto& entry) { return entry.id == id; });
        if (it == roster.begin() || it == roster.end() || !find_loaded_file(id)) return false;
        players[i].joined = players[i].is_ready = true;
        players[i].is_human = !ai;
        players[i].team = team;
        players[i].roster_idx = static_cast<int>(it - roster.begin());
        teams |= 1u << team;
    }
    if (!players[local].joined || (!mode && !(teams & (teams - 1)))) return false;

    // Validate everything before replacing a live match. A new room or replay
    // always starts from the same state, even after an unrelated local game.
    if (m_online.active) online_end();
    if (m_in_battle || m_has_playback_replay) return_to_menu();
    m_online.active = true;
    m_online.local = local;
    m_online.seed = seed;
    m_online.saved_mode = m_selected_mode;
    m_online.saved_map = m_selected_bg_id;
    m_online.saved_stage = m_selected_stage_choice;
    m_online.saved_difficulty = m_difficulty;
    m_online.saved_unlock = is_lf2net_unlocked();
    m_online.saved_helpers = is_herofighter_unlocked();
    m_online.saved_debug = m_frame_debugger_active;
    std::copy_n(m_slots, 8, m_online.saved_slots);
    std::copy_n(players, 8, m_slots);
    m_frame_debugger_active = false;
    set_cheat_flags(true, false);
    m_selected_mode = mode == 0 ? MODE_VS : MODE_STAGE;
    m_selected_bg_id = mode == 0 ? map : 99;
    m_selected_stage_choice = mode == 0 ? 0 : map + 100;
    m_difficulty = difficulty;
    reset_input();
    std::srand(seed);
    lf2_random_reset();
    uint8_t table[3000];
    std::copy_n(lf2_random_active_table(), sizeof(table), table);
    lf2_random_load_table(table, seed * 83u, seed * 211u);
    reset_spawn_hero_bag();
    m_survival_mgr.reset();
    m_stage_mgr.reset_runtime(mode == 0 ? 0 : map);
    get_audio_system().stop_all();
    get_audio_system().set_kate_bgm_paused(false);
    get_bgm_manager().set_paused(false);
    m_graphics.set_bg_anim_paused(false);
    m_graphics.reset_bg_anim();
    change_scene(scene_t::LOADING);
    update_loading(); // Enters BATTLE, without consuming the first input frame.
    return true;
}

void app_t::online_catchup(bool enabled) {
    if (!m_online.active || enabled == m_online.catching_up) return;
    m_online.catching_up = enabled;
    online_clear_input();
    get_audio_system().stop_all();
    set_web_master_volume(get_web_master_volume());
}

void app_t::online_end() {
    if (!m_online.active) return;
    online_catchup(false);
    return_to_menu();
    std::copy_n(m_online.saved_slots, 8, m_slots);
    m_selected_mode = m_online.saved_mode;
    m_selected_bg_id = m_online.saved_map;
    m_selected_stage_choice = m_online.saved_stage;
    m_difficulty = m_online.saved_difficulty;
    set_cheat_flags(m_online.saved_unlock, m_online.saved_helpers);
    m_frame_debugger_active = m_online.saved_debug;
    m_online = {};
    reset_input();
    lf2_random_reset();
    reset_spawn_hero_bag();
    m_stage_mgr.reset_runtime(0);
    m_survival_mgr.reset();
    change_scene(scene_t::TITLE);
}

void app_t::online_key(uint8_t vk, bool down) {
    if (m_online.catching_up || m_online.result) return;
    for (int action = 1; action <= 7; ++action) {
        if (vk != m_control_cfg.players[0].keys[action]) continue;
        const uint8_t bit = 0x100u >> action;
        if (down) {
            m_online.held |= bit;
            m_online.pressed |= bit;
        } else {
            m_online.held &= ~bit;
        }
    }
}

int app_t::online_input() {
    const int input = m_online.held | m_online.pressed;
    m_online.pressed = 0;
    return input;
}

int app_t::online_step(uint32_t frame, const uint32_t (&actions)[4]) {
    if (!m_online.active || !m_in_battle || m_online.result ||
        frame == 0 || frame != m_online.frame + 1) return 0;
    for (int p = 0; p < 4; ++p) {
        if ((actions[p] & ~0xfeu) || (actions[p] && (!m_slots[p].joined || !m_slots[p].is_human)))
            return 0;
    }
    for (int p = 0; p < 4; ++p) m_online.inputs[p] = static_cast<uint8_t>(actions[p]);
    step_battle_frame();
    m_online.frame = frame;
    // Stop before the local "press any key" curtain can change scenes.
    if (m_selected_mode == MODE_STAGE && m_round_counter >= 80)
        m_online.result = m_stage_mgr.is_stage_cleared() ? 1 : -1;
    if (m_selected_mode == MODE_VS && m_round_counter >= 120)
        m_online.result = m_winning_team > 0 ? m_winning_team : -1;
    return m_online.result ? 2 : 1;
}

// Only compare simulation data within one build. Never include process addresses,
// local key latches, renderer-owned hit sparks, audio devices or the local slot.
uint32_t app_t::online_hash() const {
    if (!m_online.active) return 0;
    uint32_t h = 2166136261u;
    auto add = [&](uint32_t value) { h = (h ^ value) * 16777619u; };
    add(m_edition_idx);
    add(m_data_crc);
    add(m_online.seed);
    add(m_online.frame);
    add(m_online.result);
    add(m_selected_mode);
    add(m_difficulty);
    add(m_background.id);
    add(m_stage_camera_bound);
    add(m_stage_player_x_bound);
    add(m_stage_go_indicator);
    add(m_battle_elapsed);
    add(m_input_phase);
    add(m_counter_12);
    add(m_counter_3);
    add(m_round_counter);
    add(m_winning_team);
    add(m_camera.x);
    add(m_camera_vx);
    add(lf2_random_first_index());
    add(lf2_random_get_index());
    for (const auto& slot : m_slots) {
        add(slot.joined);
        add(slot.is_human);
        add(slot.team);
        add(slot.roster_idx);
    }
    if (m_selected_mode == MODE_STAGE) {
        add(m_stage_mgr.online_hash());
        add(m_survival_mgr.get_current_wave());
    }
    for (uint32_t i = 0; i < MAX_OBJECTS; ++i) {
        if (!m_world.is_object_exists[i]) continue;
        const object_t* o = m_world.objects[i];
        add(i);
        add(o->file ? o->file->id : UINT32_MAX);
        // object_t is a zero-initialized fixed layout. Hash both gameplay
        // regions around its file pointer and presentation-only spark arrays.
        const auto* bytes = reinterpret_cast<const uint8_t*>(o);
        auto words = [&](size_t first, size_t end) {
            for (size_t j = first; j < end; j += 4) {
                uint32_t word;
                std::memcpy(&word, bytes + j, sizeof(word));
                add(word);
            }
        };
        words(0, offsetof(object_t, file));
        words(offsetof(object_t, blocked_up), offsetof(object_t, _pad_41c));
    }
    return h;
}
