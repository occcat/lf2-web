import pathlib

ROOT = pathlib.Path(__file__).resolve().parent.parent / "LF2-decomp" / "lifted"

def read_text(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")

def write_text(rel: str, content: str) -> None:
    (ROOT / rel).write_text(content, encoding="utf-8", newline="\n")

def patch_once(rel: str, tag: str, old: str, new: str) -> None:
    txt = read_text(rel)
    txt_norm = txt.replace("\r\n", "\n")
    old_norm = old.replace("\r\n", "\n")
    new_norm = new.replace("\r\n", "\n")
    if tag in txt_norm or new_norm in txt_norm:
        print(f"[SKIP-P6] {rel} already has {tag}")
        return
    if old_norm not in txt_norm:
        raise RuntimeError(f"[FAIL-P6] Could not find target block for {tag} in {rel}")
    txt_norm = txt_norm.replace(old_norm, new_norm, 1)
    write_text(rel, txt_norm)
    print(f"[OK-P6] Patched {rel} ({tag})")

# ==============================================================================
# P6-1. 64-bit Overflow-Safe Overlap Math for Off-Screen y:80000 Conditional Boxes
# ==============================================================================
patch_once(
    "src/core/overlap.h",
    "int64_safe_itr_bdy_overlap_p6",
    """inline bool is_itr_bdy_overlap(int32_t bdy_x, int32_t bdy_y, int32_t bdy_w, int32_t bdy_h,
                               int32_t itr_x, int32_t itr_y, int32_t itr_w, int32_t itr_h) {
    if ((itr_x - bdy_x < bdy_w) && (bdy_x - itr_x < itr_w)) {
        if ((itr_y - bdy_y < bdy_h) && (bdy_y - itr_y < itr_h)) {
            return true;
        }
    }
    return false;
}""",
    """// int64_safe_itr_bdy_overlap_p6
inline bool is_itr_bdy_overlap(int32_t bdy_x, int32_t bdy_y, int32_t bdy_w, int32_t bdy_h,
                               int32_t itr_x, int32_t itr_y, int32_t itr_w, int32_t itr_h) {
    const int64_t bx = bdy_x, by = bdy_y, bw = bdy_w, bh = bdy_h;
    const int64_t ix = itr_x, iy = itr_y, iw = itr_w, ih = itr_h;
    if ((ix - bx < bw) && (bx - ix < iw)) {
        if ((iy - by < bh) && (by - iy < ih)) {
            return true;
        }
    }
    return false;
}"""
)

# ==============================================================================
# P6-2. Kate WAV BGM Pause on F1 Battle Pause (audio.h + audio.cpp)
# ==============================================================================
patch_once(
    "src/audio/audio.h",
    "kate_bgm_pause_api_p6",
    """    std::string get_active_kate_bgm_path() const;
    void stop_kate_bgm();""",
    """    // kate_bgm_pause_api_p6
    std::string get_active_kate_bgm_path() const;
    void stop_kate_bgm();
    void set_kate_bgm_paused(bool paused) { m_kate_bgm_paused = paused; }
    bool is_kate_bgm_paused() const { return m_kate_bgm_paused; }"""
)

patch_once(
    "src/audio/audio.h",
    "kate_bgm_pause_field_p6",
    """    bool m_muted = false;
    bool m_clean_kate_bgm = true;""",
    """    bool m_muted = false;
    bool m_clean_kate_bgm = true;
    bool m_kate_bgm_paused = false; // kate_bgm_pause_field_p6"""
)

patch_once(
    "src/audio/audio.cpp",
    "kate_bgm_pause_callback_p6",
    """    for (uint32_t i = 0; i < MAX_CHANNELS; ++i) {
        if (!m_channels[i].active || m_channels[i].remaining == 0) continue;""",
    """    for (uint32_t i = 0; i < MAX_CHANNELS; ++i) {
        if (!m_channels[i].active || m_channels[i].remaining == 0) continue;
        // kate_bgm_pause_callback_p6: freeze Kate looping/stage WAV BGM while battle is F1-paused
        if (m_kate_bgm_paused && is_kate_music_track_id(m_channels[i].sound_id)) continue;"""
)

patch_once(
    "src/audio/audio.cpp",
    "kate_bgm_pause_reset_p6",
    """void audio_system_t::stop_kate_bgm()
{
    if (m_device_id != 0) {""",
    """void audio_system_t::stop_kate_bgm()
{
    m_kate_bgm_paused = false; // kate_bgm_pause_reset_p6
    if (m_device_id != 0) {"""
)

# ==============================================================================
# P6-3. Renderer Animated Background Pause-Gating & Hot-Switch Reset
# ==============================================================================
patch_once(
    "src/graphics/renderer.h",
    "bg_anim_pause_api_p6",
    """    void draw_background(const background_t* bg, int32_t camera_x, int32_t camera_y);""",
    """    // bg_anim_pause_api_p6
    void set_bg_anim_paused(bool paused) { m_bg_anim_paused = paused; }
    void reset_bg_anim() { m_bg_anim_counter = 0; }
    void draw_background(const background_t* bg, int32_t camera_x, int32_t camera_y);"""
)

patch_once(
    "src/graphics/renderer.h",
    "bg_anim_pause_fields_p6",
    """    SDL_Renderer* m_renderer{nullptr};
    std::unordered_map<std::string, SDL_Texture*> m_textures;""",
    """    SDL_Renderer* m_renderer{nullptr};
    std::unordered_map<std::string, SDL_Texture*> m_textures;
    std::unordered_map<std::string, std::string> m_texture_paths;
    int32_t m_bg_anim_counter{0}; // bg_anim_pause_fields_p6
    bool m_bg_anim_paused{false};"""
)

# Resolve a VFS alias only while its texture is alive. Never cache failed loads.
patch_once(
    "src/graphics/renderer.cpp",
    "texture_path_lookup_p6",
    """std::string renderer_t::normalize_path(const std::string& path) const {""",
    """std::string renderer_t::normalize_path(const std::string& path) const {
    auto cached = m_texture_paths.find(path);
    if (cached != m_texture_paths.end()) return cached->second;"""
)

patch_once(
    "src/graphics/renderer.cpp",
    "texture_path_alias_p6",
    """    if (it != m_textures.end()) {
        return it->second;
    }

    SDL_Surface* surface = load_bitmap_surface(path);""",
    """    if (it != m_textures.end()) {
        m_texture_paths.try_emplace(path, norm);
        return it->second;
    }

    SDL_Surface* surface = load_bitmap_surface(path);"""
)

patch_once(
    "src/graphics/renderer.cpp",
    "texture_path_store_p6",
    """        m_textures[norm] = texture;""",
    """        m_textures[norm] = texture;
        m_texture_paths[path] = norm;"""
)

for op in ("erase(it)", "clear()"):
    patch_once(
        "src/graphics/renderer.cpp",
        f"texture_path_{op}_p6",
        f"    m_textures.{op};",
        f"    m_textures.{op};\n    m_texture_paths.clear();"
    )

patch_once(
    "src/graphics/renderer.cpp",
    "bg_anim_pause_impl_p6",
    """void renderer_t::draw_background(const background_t* bg, int32_t camera_x, int32_t camera_y) {
    if (!m_renderer || !bg) return;

    static int32_t s_bg_anim_counter = 0;

    for (size_t i = 0; i < bg->layers.size(); ++i) {
        const auto& layer = bg->layers[i];

        // Animated layer cycle check (cc / c1 / c2 in FUN_0041a250)
        if (layer.cc > 0) {
            int32_t phase = s_bg_anim_counter % layer.cc;""",
    """void renderer_t::draw_background(const background_t* bg, int32_t camera_x, int32_t camera_y) {
    if (!m_renderer || !bg) return;

    // bg_anim_pause_impl_p6
    for (size_t i = 0; i < bg->layers.size(); ++i) {
        const auto& layer = bg->layers[i];

        // Animated layer cycle check (cc / c1 / c2 in FUN_0041a250)
        if (layer.cc > 0) {
            int32_t phase = m_bg_anim_counter % layer.cc;"""
)

patch_once(
    "src/graphics/renderer.cpp",
    "bg_anim_pause_step_p6",
    """    s_bg_anim_counter++;
}""",
    """    // bg_anim_pause_step_p6
    if (!m_bg_anim_paused) {
        m_bg_anim_counter = (m_bg_anim_counter + 1) & 0x3FFFFFFF;
    }
}"""
)

# ==============================================================================
# P6-4. Edition-Aware Firzen Fusion (Vanilla 7+8->51, Kate 3+8->55, NTSD off) & Defusion
# ==============================================================================
patch_once(
    "src/gameplay/grapple.cpp",
    "kate_and_vanilla_firzen_fusion_p6",
    """void world_process_firzen_fusion(global_t* world, int32_t unlock_chars)
{
    // vanilla_only_firzen_fusion_p5: IDs 7+8->51 are Kate+Freeze->KateEX in Kate and Lee+Chiyo->Sasori in NTSD
    if (!world || get_active_edition_index() != 0) return;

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
                            }""",
    """void world_process_firzen_fusion(global_t* world, int32_t unlock_chars)
{
    // kate_and_vanilla_firzen_fusion_p6:
    // - Vanilla (0): Firen(7) + Freeze(8) -> Firzen(51)
    // - Kate (1..3): Firen(3) + Freeze(8) -> Firzen(55) (Kate is #7, KateEX is #51!)
    // - NTSD (4): disabled (Lee=7, Chiyo=8, Sasori=51)
    const int ed = get_active_edition_index();
    if (!world || ed == 4) return;
    const uint32_t firen_id  = (ed >= 1 && ed <= 3) ? 3U  : FIREN_DAT;
    const uint32_t freeze_id = FREEZE_DAT;
    const uint32_t firzen_id = (ed >= 1 && ed <= 3) ? 55U : FIRZEN_DAT;

    for (int32_t i = 0; i < 20; ++i) {
        object_t* obj = world->objects[i];
        if (!obj) continue;
        if (obj->firen_counter > 0) {
            obj->firen_counter--;
        }
        if (world->is_object_exists[i] != 1 || !obj->file) continue;

        uint32_t fid = obj->file->id;
        const uint32_t want_partner_id = (fid == firen_id) ? freeze_id : ((fid == freeze_id) ? firen_id : 0U);
        if (want_partner_id != 0U &&
            obj->hp > 0 &&
            obj->frame_id1 < MAX_FRAMES &&
            obj->file->frames[obj->frame_id1].state == STATE_RUNNING &&
            obj->firen_counter == 0 &&
            (obj->hp < 177 || unlock_chars == 1)) {
            for (int32_t j = 0; j < 20; ++j) {
                if (j == i || world->is_object_exists[j] != 1) continue;
                object_t* partner = world->objects[j];
                if (!partner || !partner->file) continue;
                if (partner->file->id == want_partner_id &&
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
                        if (dx < 50 && dz < 8 && (partner->x <= obj->x || j > 9) && i < 10) {
                            file_t* firzen_file = nullptr;
                            for (uint32_t k = 0; k < MAX_FILES; ++k) {
                                if (world->files[k] && world->files[k]->id == firzen_id) {
                                    firzen_file = world->files[k];
                                    break;
                                }
                            }"""
)

patch_once(
    "src/gameplay/grapple.cpp",
    "kate_and_vanilla_firzen_defusion_p6",
    """        } else if (fid == FIRZEN_DAT &&
                   obj->fusion_state == 1 &&""",
    """        } else if (fid == firzen_id && // kate_and_vanilla_firzen_defusion_p6
                   obj->fusion_state == 1 &&"""
)

# ==============================================================================
# P6-5. app.h + app.cpp: F1..F9 Sub-Phase Latch, 7-Bit Menu Trigger Mask,
#       NTSD Roster/Battle Hygiene, Submenu Keyboard+Mouse, Net Lobby & Options
# ==============================================================================
patch_once(
    "src/app/app.h",
    "fkey_latched_field_p6",
    """    uint8_t m_key_pressed_since_update[256]{};
    uint8_t m_key_pending_up[256]{};""",
    """    uint8_t m_key_pressed_since_update[256]{};
    uint8_t m_key_pending_up[256]{};
    uint8_t m_fkey_latched[12]{}; // fkey_latched_field_p6"""
)

patch_once(
    "src/app/app.cpp",
    "reset_input_fkey_latch_p6",
    """    m_menu_triggers = menu_input_triggers_t{};
    std::memset(m_menu_join_latch, 0, sizeof(m_menu_join_latch));""",
    """    m_menu_triggers = menu_input_triggers_t{};
    std::memset(m_menu_join_latch, 0, sizeof(m_menu_join_latch));
    std::memset(m_fkey_latched, 0, sizeof(m_fkey_latched)); // reset_input_fkey_latch_p6"""
)

patch_once(
    "src/app/app.cpp",
    "per_action_bitmask_poll_menu_input_p6",
    """        if (up) {
            if (m_menu_join_latch[p] == 0) m_menu_triggers.up = true;
            m_menu_join_latch[p] = 1;
        } else if (down) {
            if (m_menu_join_latch[p] == 0) m_menu_triggers.down = true;
            m_menu_join_latch[p] = 1;
        } else if (right) {
            if (m_menu_join_latch[p] == 0) m_menu_triggers.right = true;
            m_menu_join_latch[p] = 1;
        } else if (left) {
            if (m_menu_join_latch[p] == 0) m_menu_triggers.left = true;
            m_menu_join_latch[p] = 1;
        } else if (attack) {
            if (m_menu_join_latch[p] == 0) m_menu_triggers.attack = true;
            m_menu_join_latch[p] = 1;
        } else if (jump) {
            if (m_menu_join_latch[p] == 0) m_menu_triggers.jump = true;
            m_menu_join_latch[p] = 1;
        } else if (defend) {
            if (m_menu_join_latch[p] == 0) m_menu_triggers.defend = true;
            m_menu_join_latch[p] = 1;
        } else {
            m_menu_join_latch[p] = 0;
        }""",
    """        // per_action_bitmask_poll_menu_input_p6: independent 7-bit rising-edge detector (no priority drop on key rolls)
        int32_t cur_mask = 0;
        if (up)     cur_mask |= (1 << 0);
        if (down)   cur_mask |= (1 << 1);
        if (right)  cur_mask |= (1 << 2);
        if (left)   cur_mask |= (1 << 3);
        if (attack) cur_mask |= (1 << 4);
        if (jump)   cur_mask |= (1 << 5);
        if (defend) cur_mask |= (1 << 6);

        const int32_t rising = cur_mask & ~m_menu_join_latch[p];
        m_menu_join_latch[p] = cur_mask;

        if (rising & (1 << 0)) m_menu_triggers.up     = true;
        if (rising & (1 << 1)) m_menu_triggers.down   = true;
        if (rising & (1 << 2)) m_menu_triggers.right  = true;
        if (rising & (1 << 3)) m_menu_triggers.left   = true;
        if (rising & (1 << 4)) m_menu_triggers.attack = true;
        if (rising & (1 << 5)) m_menu_triggers.jump   = true;
        if (rising & (1 << 6)) m_menu_triggers.defend = true;"""
)

patch_once(
    "src/app/app.cpp",
    "filter_ntsd_helper_summons_from_roster_p6",
    """    for (uint32_t i = 0; i < count; ++i) {
        const file_t* f = m_loaded_files[i];
        if (f && f->type == TYPE_CHARACTER && f->id >= 30 && f->frames[0].next != 1000) {
            push_char(f);
        }
    }""",
    """    for (uint32_t i = 0; i < count; ++i) {
        const file_t* f = m_loaded_files[i];
        if (f && f->type == TYPE_CHARACTER && f->id >= 30 && f->frames[0].next != 1000) {
            // filter_ntsd_helper_summons_from_roster_p6: exclude NTSD summon helpers (33 Clone, 39 y:80000 Sand_Creature, 55 Puppet)
            if (m_edition_idx == 4 && (f->id == 33 || f->id == 39 || f->id == 55)) {
                continue;
            }
            push_char(f);
        }
    }"""
)

patch_once(
    "src/app/app.cpp",
    "web_safe_toggle_fullscreen_p6",
    """void app_t::toggle_fullscreen() {
    m_fullscreen = !m_fullscreen;
    if (m_window) {
        SDL_SetWindowFullscreen(m_window, m_fullscreen ? SDL_WINDOW_FULLSCREEN_DESKTOP : 0);
    }
}""",
    """void app_t::toggle_fullscreen() {
    m_fullscreen = !m_fullscreen;
#ifdef __EMSCRIPTEN__
    // web_safe_toggle_fullscreen_p6
    EM_ASM({
        const el = document.getElementById('gameShell') || Module.canvas || document.querySelector('canvas');
        if (!document.fullscreenElement) {
            if (el && el.requestFullscreen) el.requestFullscreen().catch(() => {});
        } else {
            if (document.exitFullscreen) document.exitFullscreen().catch(() => {});
        }
    });
#else
    if (m_window) {
        SDL_SetWindowFullscreen(m_window, m_fullscreen ? SDL_WINDOW_FULLSCREEN_DESKTOP : 0);
    }
#endif
}"""
)

patch_once(
    "src/app/app.h",
    "can_use_battle_helpers",
    """    bool is_unlimited_mp() const { return m_unlimited_mp; }""",
    """    bool is_unlimited_mp() const { return m_unlimited_mp; }
    bool can_use_battle_helpers() const { return m_selected_mode == MODE_VS || is_herofighter_unlocked(); }"""
)

patch_once(
    "src/app/app.cpp",
    "shared_battle_helper_rule_p6",
    """    const bool stage_fkeys_ok = (m_selected_mode == MODE_VS || m_cheat_herofighter == 'd');""",
    """    const bool stage_fkeys_ok = can_use_battle_helpers();"""
)

patch_once(
    "src/app/app.cpp",
    "keep_music_on_f7_p6",
    """            obj->hp = obj->dark_hp;
            obj->mp = 500;
            get_bgm_manager().stop();""",
    """            obj->hp = obj->dark_hp;
            obj->mp = 500; // keep_music_on_f7_p6"""
)

patch_once(
    "src/app/app.cpp",
    "clear_battle_keys_p6",
    """    m_in_battle = (m_scene == scene_t::BATTLE);""",
    """    m_in_battle = (m_scene == scene_t::BATTLE);
    std::memset(m_fkey_latched, 0, sizeof(m_fkey_latched)); // clear_battle_keys_p6"""
)

patch_once(
    "src/app/app.cpp",
    "latch_f1_f9_on_key_down_p6",
    """    // Developer Frame Debugger toggle (requires A-B-C dev mode unlocked)""",
    """    // latch_f1_f9_on_key_down_p6: ensure <33ms F1..F9 taps on m_input_phase == 1 are never dropped
    if (m_in_battle && vk >= VK_LF2_F1 && vk <= VK_LF2_F9) {
        m_fkey_latched[vk - VK_LF2_F1] = 1;
    }

    // Developer Frame Debugger toggle (requires A-B-C dev mode unlocked)"""
)

patch_once(
    "src/app/app.cpp",
    "consume_f1_f9_latch_and_kate_bgm_pause_p6",
    """    const bool paused = (m_pause_state == 1);
    m_battle_paused = paused;
    if (paused != prev_paused) {
        get_bgm_manager().set_paused(paused);
    }""",
    """    const bool paused = (m_pause_state == 1);
    m_battle_paused = paused;
    m_graphics.set_bg_anim_paused(paused);
    if (paused != prev_paused) {
        // consume_f1_f9_latch_and_kate_bgm_pause_p6
        get_bgm_manager().set_paused(paused);
        get_audio_system().set_kate_bgm_paused(paused);
    }"""
)

# Replay controls also sample only on phase 0. F6 is read every tick for the HUD.
for key in (1, 2, 4, 5):
    vk = f"VK_LF2_F{key}"
    patch_once(
        "src/app/app.cpp",
        f"replay_latch_{vk}_p6",
        f"if (is_key_down({vk})) {{ m_key_states[{vk}] = 'u'; dispatch_fkey_action",
        f"if (is_key_down({vk}) || m_fkey_latched[{key-1}]) {{ m_fkey_latched[{key-1}] = 0; "
        f"m_key_states[{vk}] = 'u'; dispatch_fkey_action"
    )

patch_once(
    "src/app/app.cpp",
    "consume_f1_f9_in_phase0_p6",
    """                for (uint8_t fk : fkeys) {
                    if (is_key_down(fk)) {
                        m_key_states[fk] = 'u';
                        dispatch_fkey_action(fk, local_rec);
                    }
                }""",
    """                for (uint8_t fk : fkeys) {
                    const size_t fidx = static_cast<size_t>(fk - VK_LF2_F1);
                    // consume_f1_f9_in_phase0_p6
                    if (is_key_down(fk) || m_fkey_latched[fidx] != 0) {
                        m_key_states[fk] = 'u';
                        m_key_pending_up[fk] = 0;
                        m_fkey_latched[fidx] = 0;
                        dispatch_fkey_action(fk, local_rec);
                    }
                }"""
)

patch_once(
    "src/app/app.cpp",
    "protect_living_primary_fighter_curr_f_oob_p6",
    """        if (curr_f < 0 || curr_f > 399) {
            obj->frame_id1 = 0;
            m_world.is_object_exists[i] = 0;
            continue;
        }""",
    """        if (curr_f < 0 || curr_f > 399) {
            // protect_living_primary_fighter_curr_f_oob_p6: never silently erase a living non-clone player/CPU fighter on OOB/1000 frame
            const bool keep_primary_fighter =
                (i < 8 && obj->file && obj->file->type == TYPE_CHARACTER && obj->clone < 0 && obj->hp > 0);
            obj->frame_id1 = (keep_primary_fighter && obj->y < 0) ? 212U : 0U;
            obj->wait_counter = 0;
            if (!keep_primary_fighter) {
                m_world.is_object_exists[i] = 0;
            }
            continue;
        }"""
)

patch_once(
    "src/app/app.cpp",
    "options_virtual_key_exit_p6",
    """    case scene_t::OPTIONS:
        if (m_options_ui) {
            m_options_ui->update(this);
        }
        break;""",
    """    case scene_t::OPTIONS:
        if (m_options_ui) {
            m_options_ui->update(this);
            // options_virtual_key_exit_p6: allow virtual Escape or P1..P4 Defend ('L') to exit Control Settings / Recording Info
            if (!m_options_ui->is_rebinding() && !m_options_ui->is_editing_name()) {
                const menu_input_triggers_t opt_trig = poll_menu_input();
                if (opt_trig.defend || is_key_just_pressed(VK_LF2_ESCAPE) ||
                    is_any_player_key_just_pressed(ctrl_action_t::DEFEND)) {
                    m_options_ui->get_config() = m_control_cfg;
                    play_ui_sound(SOUND_CANCEL);
                    change_scene(scene_t::TITLE);
                }
            }
        }
        break;"""
)

patch_once(
    "src/app/app.cpp",
    "tournament_full_keys_and_mouse_p6",
    """void app_t::update_tournament() {
    const menu_input_triggers_t trig = poll_menu_input();
    const auto st = m_tournament_mgr.get_state();

    if (st == tournament_state_t::VICTORY) {
        if (trig.attack || trig.defend || is_key_just_pressed(VK_LF2_ESCAPE) || is_mouse_lbutton_just_pressed()) {
            play_ui_sound(SOUND_OK);
            change_scene(scene_t::MODE_SELECT);
        }
        return;
    }

    if (st == tournament_state_t::SELECT) {
        const auto& roster = get_game_roster();
        if (trig.up || is_any_player_key_just_pressed(ctrl_action_t::UP)) {
            m_tournament_cursor = (m_tournament_cursor + 8) % 9;
            play_ui_sound(SOUND_OK);
        } else if (trig.down || is_any_player_key_just_pressed(ctrl_action_t::DOWN)) {
            m_tournament_cursor = (m_tournament_cursor + 1) % 9;
            play_ui_sound(SOUND_OK);
        }

        if (m_tournament_cursor < 8) {
            auto& c = m_tournament_mgr.get_contestant(static_cast<uint32_t>(m_tournament_cursor));
            if (trig.jump || is_key_just_pressed(VK_LF2_TAB)) {
                c.controller = (c.controller == tournament_controller_t::HUMAN)
                    ? tournament_controller_t::COMPUTER
                    : tournament_controller_t::HUMAN;
                play_ui_sound(SOUND_OK);
            }
            if (trig.left || trig.right) {
                const int dir = trig.right ? 1 : -1;
                int cur_ridx = 0;
                for (size_t r = 1; r < roster.size(); ++r) {
                    if (static_cast<int32_t>(roster[r].id) == c.char_id) {
                        cur_ridx = static_cast<int>(r);
                        break;
                    }
                }
                const int next_ridx = step_roster_index(cur_ridx, dir);
                c.char_id = (next_ridx == 0) ? -1 : static_cast<int32_t>(roster[static_cast<size_t>(next_ridx)].id);
                c.name = (next_ridx == 0) ? "Random" : roster[static_cast<size_t>(next_ridx)].name;
                c.is_boss = (c.char_id >= 50);
                play_ui_sound(SOUND_OK);
            }
        }

        if (is_mouse_lbutton_just_pressed() && m_mouse_x >= 260 && m_mouse_x <= 534 && m_mouse_y >= 460 && m_mouse_y <= 494) {
            m_tournament_cursor = 8;
        }

        if ((trig.attack || is_mouse_lbutton_just_pressed()) && m_tournament_cursor == 8) {
            std::vector<int32_t> std_ids;
            for (const auto& entry : roster) {
                if (entry.id > 0 && entry.id < 30) {
                    std_ids.push_back(static_cast<int32_t>(entry.id));
                }
            }
            m_tournament_mgr.autofill_randoms(std_ids);
            m_tournament_mgr.shuffle_bracket();
            m_tournament_mgr.set_state(tournament_state_t::LADDER);
            play_ui_sound(SOUND_PASS);
            return;
        }

        if (trig.defend || is_key_just_pressed(VK_LF2_ESCAPE)) {
            play_ui_sound(SOUND_CANCEL);
            change_scene(scene_t::MODE_SELECT);
        }
        return;
    }

    // LADDER / MATCH_SELECT / CONTROLLER_ASSIGN
    if (trig.left || trig.right) {
        cycle_difficulty(trig.right ? 1 : -1);
        m_tournament_mgr.set_difficulty(static_cast<tournament_difficulty_t>(std::clamp(m_difficulty, 0, 2)));
        play_ui_sound(SOUND_OK);
    }
    if (trig.attack || is_mouse_lbutton_just_pressed()) {
        play_ui_sound(SOUND_PASS);
        step_tournament_next_match();
        return;
    }
    if (trig.defend || is_key_just_pressed(VK_LF2_ESCAPE)) {
        play_ui_sound(SOUND_CANCEL);
        change_scene(scene_t::MODE_SELECT);
    }
}""",
    """// tournament_full_keys_and_mouse_p6
void app_t::update_tournament() {
    const menu_input_triggers_t trig = poll_menu_input();
    const bool k_up     = trig.up     || is_any_player_key_just_pressed(ctrl_action_t::UP);
    const bool k_down   = trig.down   || is_any_player_key_just_pressed(ctrl_action_t::DOWN);
    const bool k_left   = trig.left   || is_any_player_key_just_pressed(ctrl_action_t::LEFT);
    const bool k_right  = trig.right  || is_any_player_key_just_pressed(ctrl_action_t::RIGHT);
    const bool k_attack = trig.attack || is_any_player_key_just_pressed(ctrl_action_t::ATTACK);
    const bool k_jump   = trig.jump   || is_any_player_key_just_pressed(ctrl_action_t::JUMP) || is_key_just_pressed(VK_LF2_TAB);
    const bool k_defend = trig.defend || is_any_player_key_just_pressed(ctrl_action_t::DEFEND) || is_key_just_pressed(VK_LF2_ESCAPE);

    const auto st = m_tournament_mgr.get_state();
    if (st == tournament_state_t::VICTORY) {
        if (k_attack || k_defend || is_mouse_lbutton_just_pressed()) {
            play_ui_sound(SOUND_OK);
            change_scene(scene_t::MODE_SELECT);
        }
        return;
    }

    const int32_t c_count = std::clamp(static_cast<int32_t>(m_tournament_mgr.get_contestant_count()), 1, 16);
    if (st == tournament_state_t::SELECT) {
        const auto& roster = get_game_roster();
        if (k_up) {
            m_tournament_cursor = (m_tournament_cursor + c_count) % (c_count + 1);
            play_ui_sound(SOUND_OK);
        } else if (k_down) {
            m_tournament_cursor = (m_tournament_cursor + 1) % (c_count + 1);
            play_ui_sound(SOUND_OK);
        }

        int clicked_row = -1;
        if (m_mouse_x >= 120 && m_mouse_x <= 674 && c_count <= 8) {
            for (int i = 0; i < c_count; ++i) {
                const int ry = 76 + i * 44;
                if (m_mouse_y >= ry && m_mouse_y <= ry + 36) {
                    if (is_mouse_lbutton_just_pressed()) {
                        m_tournament_cursor = i;
                        clicked_row = i;
                    }
                    break;
                }
            }
        }
        const bool clicked_start = is_mouse_lbutton_just_pressed() &&
            m_mouse_x >= 260 && m_mouse_x <= 534 && m_mouse_y >= 460 && m_mouse_y <= 494;
        if (clicked_start) {
            m_tournament_cursor = c_count;
        }

        if (m_tournament_cursor < c_count) {
            auto& c = m_tournament_mgr.get_contestant(static_cast<uint32_t>(m_tournament_cursor));
            const bool click_toggle_ctrl = (clicked_row >= 0 && m_mouse_x < 245);
            const bool click_cycle_char  = (clicked_row >= 0 && m_mouse_x >= 245);
            if (k_jump || click_toggle_ctrl) {
                c.controller = (c.controller == tournament_controller_t::HUMAN)
                    ? tournament_controller_t::COMPUTER
                    : tournament_controller_t::HUMAN;
                play_ui_sound(SOUND_OK);
            }
            if (k_left || k_right || click_cycle_char) {
                const int dir = (k_left && !k_right && !click_cycle_char) ? -1 : 1;
                int cur_ridx = 0;
                for (size_t r = 1; r < roster.size(); ++r) {
                    if (static_cast<int32_t>(roster[r].id) == c.char_id) {
                        cur_ridx = static_cast<int>(r);
                        break;
                    }
                }
                const int next_ridx = step_roster_index(cur_ridx, dir);
                c.char_id = (next_ridx == 0) ? -1 : static_cast<int32_t>(roster[static_cast<size_t>(next_ridx)].id);
                c.name = (next_ridx == 0) ? "Random" : roster[static_cast<size_t>(next_ridx)].name;
                c.is_boss = (c.char_id >= 50);
                play_ui_sound(SOUND_OK);
            }
        }

        if ((k_attack && m_tournament_cursor == c_count) || clicked_start) {
            std::vector<int32_t> std_ids;
            for (const auto& entry : roster) {
                if (entry.id > 0 && (entry.id < 30 || is_lf2net_unlocked())) {
                    std_ids.push_back(static_cast<int32_t>(entry.id));
                }
            }
            m_tournament_mgr.autofill_randoms(std_ids);
            m_tournament_mgr.shuffle_bracket();
            m_tournament_mgr.set_state(tournament_state_t::LADDER);
            play_ui_sound(SOUND_PASS);
            return;
        }

        if (k_defend) {
            play_ui_sound(SOUND_CANCEL);
            change_scene(scene_t::MODE_SELECT);
        }
        return;
    }

    // LADDER / MATCH_SELECT / CONTROLLER_ASSIGN
    if (k_left || k_right) {
        cycle_difficulty(k_right ? 1 : -1);
        m_tournament_mgr.set_difficulty(static_cast<tournament_difficulty_t>(std::clamp(m_difficulty, 0, 2)));
        play_ui_sound(SOUND_OK);
    }
    if (k_attack || is_mouse_lbutton_just_pressed()) {
        play_ui_sound(SOUND_PASS);
        step_tournament_next_match();
        return;
    }
    if (k_defend) {
        play_ui_sound(SOUND_CANCEL);
        change_scene(scene_t::MODE_SELECT);
    }
}"""
)

patch_once(
    "src/app/app.cpp",
    "ntsd_battle_setup_troop_filter_p6",
    """        m_battle_hud_ctx.reserve_counts[static_cast<size_t>(base + i)] = res;
        m_battle_hud_ctx.active_caps[static_cast<size_t>(base + i)] = cap;""",
    """        // ntsd_battle_setup_troop_filter_p6: never spawn 33(Clone), 39(y:80000 immortal Sand_Creature), or 122/123 tokens as army troops in NTSD
        if (m_edition_idx == 4 && (i == 3 || i >= 8)) {
            res = 0;
            cap = 0;
        }
        m_battle_hud_ctx.reserve_counts[static_cast<size_t>(base + i)] = res;
        m_battle_hud_ctx.active_caps[static_cast<size_t>(base + i)] = cap;"""
)

patch_once(
    "src/app/app.cpp",
    "battle_setup_full_keys_and_mouse_p6",
    """void app_t::update_battle_setup() {
    const menu_input_triggers_t trig = poll_menu_input();

    if (trig.up || is_any_player_key_just_pressed(ctrl_action_t::UP)) {
        m_battle_setup_cursor = (m_battle_setup_cursor + 5) % 6;
        play_ui_sound(SOUND_OK);
    } else if (trig.down || is_any_player_key_just_pressed(ctrl_action_t::DOWN)) {
        m_battle_setup_cursor = (m_battle_setup_cursor + 1) % 6;
        play_ui_sound(SOUND_OK);
    }

    const int team = m_battle_setup_team;
    int cur_form = (team == 0) ? m_battle_hud_ctx.team1_formation : m_battle_hud_ctx.team2_formation;
    int cur_ratio = (team == 0) ? m_battle_hud_ctx.team1_ratio_mode : m_battle_hud_ctx.team2_ratio_mode;
    int cur_def = (team == 0) ? m_battle_hud_ctx.team1_defense : m_battle_hud_ctx.team2_defense;

    if (trig.left || trig.right) {
        const int dir = trig.right ? 1 : -1;
        if (m_battle_setup_cursor == 0) {
            m_battle_setup_team = 1 - m_battle_setup_team;
        } else if (m_battle_setup_cursor == 1) {
            cur_form = (std::max(0, cur_form) + dir + 7) % 7;
            apply_battle_setup_preset(team, cur_form, cur_ratio, cur_def);
        } else if (m_battle_setup_cursor == 2) {
            cur_ratio = (cur_ratio + dir + 3) % 3;
            apply_battle_setup_preset(team, std::max(0, cur_form), cur_ratio, cur_def);
        } else if (m_battle_setup_cursor == 3) {
            cur_def = (dir > 0) ? cycle_battle_multiplier_next(cur_def) : cycle_battle_multiplier_prev(cur_def);
            if (team == 0) m_battle_hud_ctx.team1_defense = cur_def;
            else m_battle_hud_ctx.team2_defense = cur_def;
        } else if (m_battle_setup_cursor == 4) {
            cycle_arena_or_stage(dir);
        }
        play_ui_sound(SOUND_OK);
    }

    if (trig.attack || is_mouse_lbutton_just_pressed()) {
        if (m_battle_setup_cursor == 5 || (is_mouse_lbutton_just_pressed() && m_mouse_y >= 460)) {
            play_ui_sound(SOUND_PASS);
            change_scene(scene_t::LOADING);
            return;
        }
    }
    if (trig.defend || is_key_just_pressed(VK_LF2_ESCAPE)) {
        play_ui_sound(SOUND_CANCEL);
        change_scene(scene_t::MODE_SELECT);
    }
}""",
    """// battle_setup_full_keys_and_mouse_p6
void app_t::update_battle_setup() {
    const menu_input_triggers_t trig = poll_menu_input();
    const bool k_up     = trig.up     || is_any_player_key_just_pressed(ctrl_action_t::UP);
    const bool k_down   = trig.down   || is_any_player_key_just_pressed(ctrl_action_t::DOWN);
    const bool k_left   = trig.left   || is_any_player_key_just_pressed(ctrl_action_t::LEFT);
    const bool k_right  = trig.right  || is_any_player_key_just_pressed(ctrl_action_t::RIGHT);
    const bool k_attack = trig.attack || is_any_player_key_just_pressed(ctrl_action_t::ATTACK);
    const bool k_defend = trig.defend || is_any_player_key_just_pressed(ctrl_action_t::DEFEND) || is_key_just_pressed(VK_LF2_ESCAPE);

    static int16_t s_last_bs_mx = -1;
    static int16_t s_last_bs_my = -1;
    const bool mouse_moved = (m_mouse_x != s_last_bs_mx || m_mouse_y != s_last_bs_my);
    s_last_bs_mx = m_mouse_x;
    s_last_bs_my = m_mouse_y;

    int hovered_row = -1;
    if (m_mouse_x >= 210 && m_mouse_x <= 584) {
        for (int i = 0; i < 6; ++i) {
            const int ry = 128 + i * 44;
            if (m_mouse_y >= ry && m_mouse_y <= ry + 32) {
                hovered_row = i;
                if (mouse_moved || is_mouse_lbutton_just_pressed()) {
                    m_battle_setup_cursor = i;
                }
                break;
            }
        }
    }

    if (k_up) {
        m_battle_setup_cursor = (m_battle_setup_cursor + 5) % 6;
        play_ui_sound(SOUND_OK);
    } else if (k_down) {
        m_battle_setup_cursor = (m_battle_setup_cursor + 1) % 6;
        play_ui_sound(SOUND_OK);
    }

    const int team = m_battle_setup_team;
    int cur_form = (team == 0) ? m_battle_hud_ctx.team1_formation : m_battle_hud_ctx.team2_formation;
    int cur_ratio = (team == 0) ? m_battle_hud_ctx.team1_ratio_mode : m_battle_hud_ctx.team2_ratio_mode;
    int cur_def = (team == 0) ? m_battle_hud_ctx.team1_defense : m_battle_hud_ctx.team2_defense;

    const bool clicked_option_row = (hovered_row >= 0 && hovered_row < 5 && is_mouse_lbutton_just_pressed());
    if (k_left || k_right || clicked_option_row) {
        const int dir = (k_left && !k_right && !clicked_option_row) ? -1 : ((clicked_option_row && m_mouse_x < 320) ? -1 : 1);
        if (m_battle_setup_cursor == 0) {
            m_battle_setup_team = 1 - m_battle_setup_team;
        } else if (m_battle_setup_cursor == 1) {
            cur_form = (std::max(0, cur_form) + dir + 7) % 7;
            apply_battle_setup_preset(team, cur_form, cur_ratio, cur_def);
        } else if (m_battle_setup_cursor == 2) {
            cur_ratio = (cur_ratio + dir + 3) % 3;
            apply_battle_setup_preset(team, std::max(0, cur_form), cur_ratio, cur_def);
        } else if (m_battle_setup_cursor == 3) {
            cur_def = (dir > 0) ? cycle_battle_multiplier_next(cur_def) : cycle_battle_multiplier_prev(cur_def);
            if (team == 0) m_battle_hud_ctx.team1_defense = cur_def;
            else m_battle_hud_ctx.team2_defense = cur_def;
        } else if (m_battle_setup_cursor == 4) {
            cycle_arena_or_stage(dir);
        }
        play_ui_sound(SOUND_OK);
    }

    const bool clicked_fight = (hovered_row == 5 && is_mouse_lbutton_just_pressed());
    if ((k_attack && m_battle_setup_cursor == 5) || clicked_fight) {
        play_ui_sound(SOUND_PASS);
        change_scene(scene_t::LOADING);
        return;
    }
    if (k_defend) {
        play_ui_sound(SOUND_CANCEL);
        change_scene(scene_t::MODE_SELECT);
    }
}"""
)

patch_once(
    "src/app/app.cpp",
    "nonblocking_wasm_net_lobby_p6",
    """bool app_t::net_lobby_start_host(uint16_t port) {
    network_manager_t::initialize_subsystem();""",
    """bool app_t::net_lobby_start_host(uint16_t port) {
#ifdef __EMSCRIPTEN__
    // nonblocking_wasm_net_lobby_p6: raw TCP listen sockets are unavailable in browser sandbox
    (void)port;
    m_net_lobby_state = net_lobby_state_t::MENU;
    m_net_status_msg = "Browser build uses local 1-4P / AI modes (raw TCP unavailable)";
    play_ui_sound(SOUND_CANCEL);
    return false;
#endif
    network_manager_t::initialize_subsystem();"""
)

patch_once(
    "src/app/app.cpp",
    "nonblocking_wasm_net_connect_p6",
    """bool app_t::net_lobby_connect_client(const std::string& ip, uint16_t port) {
    network_manager_t::initialize_subsystem();""",
    """bool app_t::net_lobby_connect_client(const std::string& ip, uint16_t port) {
#ifdef __EMSCRIPTEN__
    // nonblocking_wasm_net_connect_p6: never spin-block browser main thread with SDL_Delay(2)
    (void)ip;
    (void)port;
    m_net_lobby_state = net_lobby_state_t::MENU;
    m_net_status_msg = "Browser build uses local 1-4P / AI modes (raw TCP unavailable)";
    play_ui_sound(SOUND_CANCEL);
    return false;
#endif
    network_manager_t::initialize_subsystem();"""
)

patch_once(
    "src/app/app.cpp",
    "net_lobby_full_keys_and_mouse_p6",
    """void app_t::update_net_lobby() {
    if (m_net_lobby_state == net_lobby_state_t::HOST_WAITING) {
        if (net_lobby_poll_host_accept()) {
            return;
        }
        if (is_key_just_pressed(VK_LF2_ESCAPE)) {
            net_lobby_cancel_and_exit();
        }
        return;
    }

    if (m_net_lobby_state == net_lobby_state_t::CLIENT_IP_INPUT) {
        if (m_net_lobby_input.active == 0) {
            net_lobby_connect_client(m_net_lobby_input.text);
            return;
        }
        if (is_key_just_pressed(VK_LF2_ESCAPE)) {
            m_net_lobby_state = net_lobby_state_t::MENU;
            play_ui_sound(SOUND_CANCEL);
        }
        return;
    }

    const menu_input_triggers_t trig = poll_menu_input();
    if (trig.up || is_any_player_key_just_pressed(ctrl_action_t::UP)) {
        m_net_lobby_cursor = (m_net_lobby_cursor + 2) % 3;
        play_ui_sound(SOUND_OK);
    } else if (trig.down || is_any_player_key_just_pressed(ctrl_action_t::DOWN)) {
        m_net_lobby_cursor = (m_net_lobby_cursor + 1) % 3;
        play_ui_sound(SOUND_OK);
    }

    if (trig.attack || is_mouse_lbutton_just_pressed()) {
        if (m_net_lobby_cursor == 0) {
            net_lobby_start_host();
        } else if (m_net_lobby_cursor == 1) {
            net_lobby_input_ctor(&m_net_lobby_input);
            m_net_lobby_input.text[0] = '\\0';
            m_net_lobby_input.active = 1;
            m_net_lobby_state = net_lobby_state_t::CLIENT_IP_INPUT;
        } else {
            net_lobby_cancel_and_exit();
        }
        return;
    }

    if (trig.defend || is_key_just_pressed(VK_LF2_ESCAPE)) {
        net_lobby_cancel_and_exit();
    }
}""",
    """// net_lobby_full_keys_and_mouse_p6
void app_t::update_net_lobby() {
    const menu_input_triggers_t trig = poll_menu_input();
    const bool k_up     = trig.up     || is_any_player_key_just_pressed(ctrl_action_t::UP);
    const bool k_down   = trig.down   || is_any_player_key_just_pressed(ctrl_action_t::DOWN);
    const bool k_attack = trig.attack || is_any_player_key_just_pressed(ctrl_action_t::ATTACK);
    const bool k_defend = trig.defend || is_any_player_key_just_pressed(ctrl_action_t::DEFEND) || is_key_just_pressed(VK_LF2_ESCAPE);

    if (m_net_lobby_state == net_lobby_state_t::HOST_WAITING) {
        if (net_lobby_poll_host_accept()) {
            return;
        }
        if (k_defend || is_mouse_lbutton_just_pressed()) {
            net_lobby_cancel_and_exit();
        }
        return;
    }

    if (m_net_lobby_state == net_lobby_state_t::CLIENT_IP_INPUT) {
        if (k_defend || is_mouse_lbutton_just_pressed()) {
            m_net_lobby_state = net_lobby_state_t::MENU;
            play_ui_sound(SOUND_CANCEL);
            return;
        }
        if (m_net_lobby_input.active == 0 || is_key_just_pressed(VK_LF2_RETURN)) {
            net_lobby_connect_client(m_net_lobby_input.text);
            return;
        }
        return;
    }

    int hovered = -1;
    if (m_mouse_x >= 230 && m_mouse_x <= 564) {
        for (int i = 0; i < 3; ++i) {
            const int ry = 210 + i * 48;
            if (m_mouse_y >= ry && m_mouse_y <= ry + 34) {
                hovered = i;
                m_net_lobby_cursor = i;
                break;
            }
        }
    }

    if (k_up) {
        m_net_lobby_cursor = (m_net_lobby_cursor + 2) % 3;
        play_ui_sound(SOUND_OK);
    } else if (k_down) {
        m_net_lobby_cursor = (m_net_lobby_cursor + 1) % 3;
        play_ui_sound(SOUND_OK);
    }

    if (k_attack || (hovered >= 0 && is_mouse_lbutton_just_pressed())) {
        if (m_net_lobby_cursor == 0) {
            net_lobby_start_host();
        } else if (m_net_lobby_cursor == 1) {
#ifdef __EMSCRIPTEN__
            net_lobby_connect_client("127.0.0.1");
#else
            net_lobby_input_ctor(&m_net_lobby_input);
            m_net_lobby_input.text[0] = '\\0';
            m_net_lobby_input.active = 1;
            m_net_lobby_state = net_lobby_state_t::CLIENT_IP_INPUT;
#endif
        } else {
            net_lobby_cancel_and_exit();
        }
        return;
    }

    if (k_defend) {
        net_lobby_cancel_and_exit();
    }
}"""
)

patch_once(
    "src/app/app.cpp",
    "reload_edition_reset_bg_anim_and_pause_p6",
    """    get_audio_system().stop_all();
    get_audio_system().clear_item_sounds();
    get_bgm_manager().stop();
    m_graphics.clear_textures();""",
    """    // reload_edition_reset_bg_anim_and_pause_p6
    get_audio_system().set_kate_bgm_paused(false);
    get_audio_system().stop_all();
    get_audio_system().clear_item_sounds();
    get_bgm_manager().stop();
    m_graphics.set_bg_anim_paused(false);
    m_graphics.reset_bg_anim();
    m_graphics.clear_textures();"""
)

# ==============================================================================
# P6-6. main_web.cpp: Safe _lf2_web_trigger_p1_frame & Pause/Lobby JSON State
# ==============================================================================
patch_once(
    "src/app/main_web.cpp",
    "safe_validated_trigger_p1_frame_p6",
    """EMSCRIPTEN_KEEPALIVE void lf2_web_trigger_p1_frame(int frame_id, int facing) {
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
}""",
    """// safe_validated_trigger_p1_frame_p6
EMSCRIPTEN_KEEPALIVE int lf2_web_trigger_p1_frame(int frame_id, int facing) {
    if (!g_app) return 0;
    auto& world = g_app->get_mutable_world();
    if (!world.is_object_exists[0] || !world.objects[0] || !world.objects[0]->file) return 0;
    auto* o = world.objects[0];
    if (o->hp <= 0 || o->weapon_type == 2 || o->cpoint_caught >= 0) return -2;

    auto is_safe_chain = [&](int start_f) -> bool {
        if (start_f < 0 || start_f > 399) return false;
        int cur = start_f;
        for (int hop = 0; hop < 8; ++hop) {
            if (cur < 0 || cur > 399) return false;
            const auto& cf = o->file->frames[cur];
            if (cf.present == 0 || cf.state == 9998) return false;
            if (cf.next == 0 || cf.next == 999 || cf.next == cur) return true;
            if (cf.next < 0 || cf.next > 399) return false;
            cur = cf.next;
        }
        return true;
    };

    int chosen = frame_id;
    if (!is_safe_chain(chosen)) {
        // Fallback: check standing frame hit_* special links, then 235..360, then standard punch 60
        const auto& f0 = o->file->frames[0];
        const int candidates[] = {
            static_cast<int>(f0.hit_Fa), static_cast<int>(f0.hit_Ua), static_cast<int>(f0.hit_Da),
            static_cast<int>(f0.hit_Fj), static_cast<int>(f0.hit_Uj), static_cast<int>(f0.hit_Dj),
            static_cast<int>(f0.hit_ja), 240, 235, 250, 260, 270, 280, 290, 300, 60
        };
        chosen = -1;
        for (int cand : candidates) {
            if (cand > 0 && is_safe_chain(cand)) {
                chosen = cand;
                break;
            }
        }
        if (chosen < 0) return -1;
    }

    o->mp = 500;
    if (o->hp < 200) { o->hp = 500; o->dark_hp = 500; }
    if (facing == 0 || facing == 1) o->facing = static_cast<uint8_t>(facing);
    o->frame_id1 = static_cast<uint32_t>(chosen);
    o->wait_counter = 0;
    return 1;
}"""
)

patch_once(
    "src/app/main_web.cpp",
    "export_paused_and_subcursors_json_p6",
    r'''    ss << "\"inBattle\":" << (g_app->is_in_battle() ? "true" : "false") << ",";''',
    r'''    // export_paused_and_subcursors_json_p6
    ss << "\"inBattle\":" << (g_app->is_in_battle() ? "true" : "false") << ",";
    ss << "\"paused\":" << (g_app->is_battle_paused() ? "true" : "false") << ",";
    ss << "\"titleCursor\":" << g_app->get_title_cursor() << ",";
    ss << "\"netLobbyState\":" << static_cast<int>(g_app->get_net_lobby_state()) << ",";'''
)


# ==============================================================================
# P6-7. Naruto Held-Rasengan & All 14 NTSD Held-Item Self-Catch Jutsus:
#       Authentic 1:1 0x00417f80 unconditional wpoint_sync centerx/wpoint.x math
# ==============================================================================
patch_once(
    "src/gameplay/weapon.cpp",
    "unconditional_00417f80_wpoint_sync_p6",
    """        const frame_t* w_frame = &weapon->file->frames[weapon->frame_id1];
        if (w_frame->wpoint.kind == 2) {
            if (weapon->facing == FACING_RIGHT) {
                weapon->x = (w_frame->centerx - w_frame->wpoint.x) + world_wx;
            } else {
                weapon->x = (w_frame->wpoint.x - w_frame->centerx) + world_wx;
            }
            weapon->y = (w_frame->centery - w_frame->wpoint.y) + world_wy;
        } else {
            weapon->x = world_wx;
            weapon->y = world_wy;
        }""",
    """        // unconditional_00417f80_wpoint_sync_p6: authentic lf2.exe 0x00417f80 never gates on w_frame->wpoint.kind == 2
        const frame_t* w_frame = &weapon->file->frames[weapon->frame_id1];
        if (weapon->facing == FACING_RIGHT) {
            weapon->x = (w_frame->centerx - w_frame->wpoint.x) + world_wx;
        } else {
            weapon->x = (w_frame->wpoint.x - w_frame->centerx) + world_wx;
        }
        weapon->y = (w_frame->centery - w_frame->wpoint.y) + world_wy;"""
)

# ==============================================================================
# P6-8. Itachi & NTSD Multi-Digit Off-Screen Y-Channel VFX:
#       Win32 VC6 fscanf("%d") 32-bit Wrapping Int Parser + Full 64-Bit Overlap
# ==============================================================================
patch_once(
    "src/data/dat_loader.cpp",
    "vc6_fscanf_wrapping_int32_parser_p6",
    """    template <typename IntT>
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
        if (endp && *endp != '\\0') {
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
    }""",
    """    template <typename IntT>
    bool read_int_any(IntT& out, bool preserve_cpoint_sentinel = false) {
        // vc6_fscanf_wrapping_int32_parser_p6: authentic Win32 VC6 fscanf("%d") 32-bit decimal wrapping
        std::string t;
        if (!next(t)) return false;
        if (!starts_numeric(t)) {
            push_back(std::move(t));
            out = static_cast<IntT>(0);
            return false;
        }
        size_t pos = 0;
        bool neg = false;
        if (t[pos] == '+' || t[pos] == '-') {
            neg = (t[pos] == '-');
            ++pos;
        }
        const size_t digit_start = pos;
        uint32_t acc = 0;
        while (pos < t.size() && std::isdigit(static_cast<unsigned char>(t[pos]))) {
            acc = acc * 10u + static_cast<uint32_t>(t[pos] - '0');
            ++pos;
        }
        const size_t digit_count = pos - digit_start;
        const bool is_float_tok = (pos < t.size() && (t[pos] == '.' || t[pos] == 'e' || t[pos] == 'E'));
        if (!is_float_tok && digit_count > 0) {
            if (pos < t.size()) {
                std::string rest = t.substr(pos);
                if (rest.back() == ':' || rest[0] == '<' || std::isalpha(static_cast<unsigned char>(rest[0]))) {
                    push_back(std::move(rest));
                }
            }
            const int32_t iv = neg ? static_cast<int32_t>(0u - acc) : static_cast<int32_t>(acc);
            if (digit_count <= 10 && (iv == -842150451 || iv == -559038737)) {
                out = static_cast<IntT>(preserve_cpoint_sentinel ? -0x21524111 : 0);
                return true;
            }
            out = static_cast<IntT>(iv);
            return true;
        }
        char* endp = nullptr;
        double val = std::strtod(t.c_str(), &endp);
        if (!std::isfinite(val)) val = 0.0;
        if (endp && *endp != '\\0') {
            std::string rest(endp);
            if (rest.back() == ':' || rest[0] == '<' || std::isalpha(static_cast<unsigned char>(rest[0]))) {
                push_back(std::move(rest));
            }
        }
        const long long ll = static_cast<long long>(val);
        if (ll == -842150451LL || ll == -559038737LL) {
            out = static_cast<IntT>(preserve_cpoint_sentinel ? -0x21524111 : 0);
            return true;
        }
        if (val > 10000000.0) val = 10000000.0;
        else if (val < -10000000.0) val = -10000000.0;
        out = static_cast<IntT>(static_cast<int32_t>(val));
        return true;
    }"""
)

patch_once(
    "src/core/overlap.h",
    "int64_params_itr_bdy_overlap_p6",
    """inline bool is_itr_bdy_overlap(int32_t bdy_x, int32_t bdy_y, int32_t bdy_w, int32_t bdy_h,
                               int32_t itr_x, int32_t itr_y, int32_t itr_w, int32_t itr_h) {
    const int64_t bx = bdy_x, by = bdy_y, bw = bdy_w, bh = bdy_h;
    const int64_t ix = itr_x, iy = itr_y, iw = itr_w, ih = itr_h;""",
    """// int64_params_itr_bdy_overlap_p6
inline bool is_itr_bdy_overlap(int64_t bx, int64_t by, int64_t bw, int64_t bh,
                               int64_t ix, int64_t iy, int64_t iw, int64_t ih) {"""
)

patch_once(
    "src/gameplay/entity.cpp",
    "int64_broadphase_overlap_p6",
    """    // Dynamic union AABB across injured bdys (0x8EC..0x8F8 in 0x0040ef70)
    int32_t bdy_min_x = inj_f4->bdys[0].x;
    int32_t bdy_min_y = inj_f4->bdys[0].y;
    int32_t bdy_max_x = inj_f4->bdys[0].x + inj_f4->bdys[0].w;
    int32_t bdy_max_y = inj_f4->bdys[0].y + inj_f4->bdys[0].h;
    for (uint32_t k = 1; k < inj_f4->bdys_size; ++k) {
        const bdy_t& b = inj_f4->bdys[k];
        if (b.x < bdy_min_x) bdy_min_x = b.x;
        if (b.y < bdy_min_y) bdy_min_y = b.y;
        if (b.x + b.w > bdy_max_x) bdy_max_x = b.x + b.w;
        if (b.y + b.h > bdy_max_y) bdy_max_y = b.y + b.h;
    }
    int32_t bdy_bw = bdy_max_x - bdy_min_x;
    int32_t bdy_bh = bdy_max_y - bdy_min_y;

    // Dynamic union AABB across attacker itrs (0x8DC..0x8E8 in 0x0040ef70)
    int32_t itr_min_x = att_f4->itrs[0].x;
    int32_t itr_min_y = att_f4->itrs[0].y;
    int32_t itr_max_x = att_f4->itrs[0].x + att_f4->itrs[0].w;
    int32_t itr_max_y = att_f4->itrs[0].y + att_f4->itrs[0].h;
    for (uint32_t k = 1; k < att_f4->itrs_size; ++k) {
        const itr_t& it = att_f4->itrs[k];
        if (it.x < itr_min_x) itr_min_x = it.x;
        if (it.y < itr_min_y) itr_min_y = it.y;
        if (it.x + it.w > itr_max_x) itr_max_x = it.x + it.w;
        if (it.y + it.h > itr_max_y) itr_max_y = it.y + it.h;
    }
    int32_t itr_bw = itr_max_x - itr_min_x;
    int32_t itr_bh = itr_max_y - itr_min_y;

    int32_t inj_left = (injured->facing == FACING_RIGHT)
        ? (bdy_min_x + (injured->x - inj_f4->centerx))
        : (((inj_f4->centerx + injured->x) - bdy_bw) - bdy_min_x);
    int32_t inj_top = bdy_min_y + (injured->y - inj_f4->centery);

    int32_t att_left = (attacker->facing == FACING_RIGHT)
        ? (itr_min_x + (attacker->x - att_f4->centerx))
        : (((att_f4->centerx + attacker->x) - itr_bw) - itr_min_x);
    int32_t att_top = itr_min_y + (attacker->y - att_f4->centery);

    return is_itr_bdy_overlap(inj_left, inj_top, bdy_bw, bdy_bh,
                              att_left, att_top, itr_bw, itr_bh);""",
    """    // int64_broadphase_overlap_p6: 64-bit safe union AABB for VC6-wrapped off-screen coordinates
    int64_t bdy_min_x = inj_f4->bdys[0].x;
    int64_t bdy_min_y = inj_f4->bdys[0].y;
    int64_t bdy_max_x = static_cast<int64_t>(inj_f4->bdys[0].x) + inj_f4->bdys[0].w;
    int64_t bdy_max_y = static_cast<int64_t>(inj_f4->bdys[0].y) + inj_f4->bdys[0].h;
    for (uint32_t k = 1; k < inj_f4->bdys_size; ++k) {
        const bdy_t& b = inj_f4->bdys[k];
        const int64_t bx1 = b.x, by1 = b.y;
        const int64_t bx2 = bx1 + b.w, by2 = by1 + b.h;
        if (bx1 < bdy_min_x) bdy_min_x = bx1;
        if (by1 < bdy_min_y) bdy_min_y = by1;
        if (bx2 > bdy_max_x) bdy_max_x = bx2;
        if (by2 > bdy_max_y) bdy_max_y = by2;
    }
    int64_t bdy_bw = bdy_max_x - bdy_min_x;
    int64_t bdy_bh = bdy_max_y - bdy_min_y;

    int64_t itr_min_x = att_f4->itrs[0].x;
    int64_t itr_min_y = att_f4->itrs[0].y;
    int64_t itr_max_x = static_cast<int64_t>(att_f4->itrs[0].x) + att_f4->itrs[0].w;
    int64_t itr_max_y = static_cast<int64_t>(att_f4->itrs[0].y) + att_f4->itrs[0].h;
    for (uint32_t k = 1; k < att_f4->itrs_size; ++k) {
        const itr_t& it = att_f4->itrs[k];
        const int64_t ix1 = it.x, iy1 = it.y;
        const int64_t ix2 = ix1 + it.w, iy2 = iy1 + it.h;
        if (ix1 < itr_min_x) itr_min_x = ix1;
        if (iy1 < itr_min_y) itr_min_y = iy1;
        if (ix2 > itr_max_x) itr_max_x = ix2;
        if (iy2 > itr_max_y) itr_max_y = iy2;
    }
    int64_t itr_bw = itr_max_x - itr_min_x;
    int64_t itr_bh = itr_max_y - itr_min_y;

    int64_t inj_left = (injured->facing == FACING_RIGHT)
        ? (bdy_min_x + (static_cast<int64_t>(injured->x) - inj_f4->centerx))
        : (((static_cast<int64_t>(inj_f4->centerx) + injured->x) - bdy_bw) - bdy_min_x);
    int64_t inj_top = bdy_min_y + (static_cast<int64_t>(injured->y) - inj_f4->centery);

    int64_t att_left = (attacker->facing == FACING_RIGHT)
        ? (itr_min_x + (static_cast<int64_t>(attacker->x) - att_f4->centerx))
        : (((static_cast<int64_t>(att_f4->centerx) + attacker->x) - itr_bw) - itr_min_x);
    int64_t att_top = itr_min_y + (static_cast<int64_t>(attacker->y) - att_f4->centery);

    return is_itr_bdy_overlap(inj_left, inj_top, bdy_bw, bdy_bh,
                              att_left, att_top, itr_bw, itr_bh);"""
)

patch_once(
    "src/gameplay/attack.cpp",
    "int64_narrowphase_and_spark_p6",
    """    const frame_t* att_f1 = &attacker->file->frames[attacker->frame_id1];
    int32_t sx;
    if (attacker->facing == FACING_RIGHT) {
        sx = (attacker->x - att_f1->centerx) + eff.w + eff.x;
        if (injured->x < sx) sx = injured->x;
    } else {
        sx = ((att_f1->centerx - eff.w) - eff.x) + attacker->x;
        if (sx < injured->x) sx = injured->x;
    }

    int32_t sy = (eff.h / 2 + attacker->y + eff.y) - att_f1->centery;
    int32_t min_y = injured->y - att_f1->centery;
    if (sy < min_y || injured->y < sy) {
        int32_t clamp_y = (sy < min_y) ? min_y : injured->y;
        sy = (sy + clamp_y) / 2;
    }

    so->spark_x[idx] = sx + (std::rand() % 9) - 4;
    so->spark_y[idx] = sy + attacker->z + (std::rand() % 9) - 4;""",
    """    // int64_narrowphase_and_spark_p6
    const frame_t* att_f1 = &attacker->file->frames[attacker->frame_id1];
    int64_t sx;
    if (attacker->facing == FACING_RIGHT) {
        sx = (static_cast<int64_t>(attacker->x) - att_f1->centerx) + eff.w + eff.x;
        if (injured->x < sx) sx = injured->x;
    } else {
        sx = ((static_cast<int64_t>(att_f1->centerx) - eff.w) - eff.x) + attacker->x;
        if (sx < injured->x) sx = injured->x;
    }

    int64_t sy = (static_cast<int64_t>(eff.h) / 2 + attacker->y + eff.y) - att_f1->centery;
    int64_t min_y = static_cast<int64_t>(injured->y) - att_f1->centery;
    if (sy < min_y || injured->y < sy) {
        int64_t clamp_y = (sy < min_y) ? min_y : static_cast<int64_t>(injured->y);
        sy = (sy + clamp_y) / 2;
    }

    const int64_t fx = std::clamp<int64_t>(sx + (std::rand() % 9) - 4, -100000, 100000);
    const int64_t fy = std::clamp<int64_t>(sy + attacker->z + (std::rand() % 9) - 4, -100000, 100000);
    so->spark_x[idx] = static_cast<int32_t>(fx);
    so->spark_y[idx] = static_cast<int32_t>(fy);"""
)

patch_once(
    "src/gameplay/attack.cpp",
    "int64_does_attack_success_coords_p6",
    """            int32_t bdy_left;
            if (injured->facing == FACING_RIGHT) {
                bdy_left = bdy->x + (injured->x - i_frame4->centerx);
            } else {
                bdy_left = ((i_frame4->centerx + injured->x) - bdy->w) - bdy->x;
            }
            int32_t bdy_top = bdy->y + (injured->y - i_frame4->centery);

            int32_t itr_left;
            if (attacker->facing == FACING_RIGHT) {
                itr_left = itr->x + (attacker->x - a_frame4->centerx);
            } else {
                itr_left = ((attacker->x + a_frame4->centerx) - itr->w) - itr->x;
            }
            int32_t itr_top = itr->y + (attacker->y - a_frame4->centery);""",
    """            // int64_does_attack_success_coords_p6
            int64_t bdy_left;
            if (injured->facing == FACING_RIGHT) {
                bdy_left = static_cast<int64_t>(bdy->x) + (static_cast<int64_t>(injured->x) - i_frame4->centerx);
            } else {
                bdy_left = ((static_cast<int64_t>(i_frame4->centerx) + injured->x) - bdy->w) - bdy->x;
            }
            int64_t bdy_top = static_cast<int64_t>(bdy->y) + (static_cast<int64_t>(injured->y) - i_frame4->centery);

            int64_t itr_left;
            if (attacker->facing == FACING_RIGHT) {
                itr_left = static_cast<int64_t>(itr->x) + (static_cast<int64_t>(attacker->x) - a_frame4->centerx);
            } else {
                itr_left = ((static_cast<int64_t>(attacker->x) + a_frame4->centerx) - itr->w) - itr->x;
            }
            int64_t itr_top = static_cast<int64_t>(itr->y) + (static_cast<int64_t>(attacker->y) - a_frame4->centery);"""
)

# ==============================================================================
# P6-9. AI Long-Range Freeze & Cross-Edition Attack/Approach Logic Fixes:
#       1) Gate D-D-D-D ("Stay!") team orders strictly to human-controlled slots
#       2) Fix signed (target->x - self->x < 100) missing std::abs in kite checks
#       3) Edition-aware cid mapping (Kate 3/38/55/56, NTSD melee approach + jutsu AI)
# ==============================================================================
patch_once(
    "src/app/app.cpp",
    "human_only_team_order_commands_p6",
    """        } else if (i < 10 && obj->hp > 0 && obj->file->type == TYPE_CHARACTER) {
            int32_t cmd = 0;""",
    """        // human_only_team_order_commands_p6: never let CPU fighters in slots 0..7 issue D-D-D-D Stay! (follow_order=1) to themselves!
        } else if (i < 8 && obj->hp > 0 && obj->file->type == TYPE_CHARACTER &&
                   obj->owner >= 0 && obj->owner < 4 &&
                   m_slots[obj->owner].joined && m_slots[obj->owner].is_human &&
                   m_selected_mode != MODE_DEMO && !m_has_playback_replay) {
            int32_t cmd = 0;"""
)

patch_once(
    "src/app/app.cpp",
    "summary_hud_human_slot_tag_p6",
    """            const std::string ptag = (obj_idx < 10) ? ("P" + std::to_string(obj_idx + 1)) : "Com";""",
    """            // summary_hud_human_slot_tag_p6
            const bool is_human_summary = (obj_idx < 4 && m_slots[obj_idx].joined && m_slots[obj_idx].is_human);
            const std::string ptag = is_human_summary ? ("P" + std::to_string(obj_idx + 1)) : "Com";"""
)

patch_once(
    "src/gameplay/ai.cpp",
    "ai_include_entity_and_edition_helpers_p6",
    """#include "gameplay/ai.h"
#include "core/random.h"
#include <cstdlib>""",
    """#include "gameplay/ai.h"
#include "gameplay/entity.h"
#include "core/random.h"
#include <cstdlib>"""
)

patch_once(
    "src/gameplay/ai.cpp",
    "ai_edition_aware_special_and_ntsd_jutsu_p6",
    """    int32_t cid = static_cast<int32_t>(self->file->id);
    int32_t tid = static_cast<int32_t>(target->file->id);
    int32_t dx = std::abs(target->x - self->x);
    int32_t dz = std::abs(target->z - self->z);
    bool facing_toward = (self->facing == FACING_RIGHT && self->x < target->x) ||
                         (self->facing == FACING_LEFT && target->x < self->x);""",
    """    // ai_edition_aware_special_and_ntsd_jutsu_p6
    const int ed_ai = get_active_edition_index();
    int32_t raw_cid = static_cast<int32_t>(self->file->id);
    int32_t cid = raw_cid;
    int32_t tid = static_cast<int32_t>(target->file->id);
    int32_t dx = std::abs(target->x - self->x);
    int32_t dz = std::abs(target->z - self->z);
    bool facing_toward = (self->facing == FACING_RIGHT && self->x < target->x) ||
                         (self->facing == FACING_LEFT && target->x < self->x);

    if (ed_ai >= 1 && ed_ai <= 3) {
        // Kate edition remapped IDs: Firen=3, Kate=7, Julian=38, KateEX=51, Katian=52, Firzen=55, Bat=56
        if (raw_cid == 3) cid = static_cast<int32_t>(FIREN_DAT);
        else if (raw_cid == 38) cid = static_cast<int32_t>(JULIAN_DAT);
        else if (raw_cid == 55) cid = static_cast<int32_t>(FIRZEN_DAT);
        else if (raw_cid == 56) cid = static_cast<int32_t>(BAT_DAT);
        else if (raw_cid == 7 || raw_cid == 51 || raw_cid == 52) {
            // Kate / KateEX / Katian: use frame-verified hit_* specials within combat range without Firen/Julian frame-number collisions
            const frame_t& cf = self->file->frames[self->frame_id1];
            if ((self_state == static_cast<int32_t>(STATE_STANDING) || self_state == static_cast<int32_t>(STATE_WALKING)) &&
                target_state != static_cast<int32_t>(STATE_LYING)) {
                if (cf.hit_Fa > 0 && cf.hit_Fa < MAX_FRAMES && dx > 70 && dx < 480 && dz < 35 &&
                    self->mp >= (self->file->frames[cf.hit_Fa].mp % 1000) && lf2_random(0x56, 10) == 0) {
                    if (self->x < target->x) self->click_DRA = 3;
                    else self->click_DLA = 3;
                    return 1;
                }
                if (cf.hit_Fj > 0 && cf.hit_Fj < MAX_FRAMES && dx > 60 && dx < 380 && dz < 45 &&
                    self->mp >= (self->file->frames[cf.hit_Fj].mp % 1000) && lf2_random(0x57, 12) == 0) {
                    if (self->x < target->x) self->click_DRJ = 3;
                    else self->click_DLJ = 3;
                    return 1;
                }
                if (cf.hit_Ua > 0 && cf.hit_Ua < MAX_FRAMES && dx < 240 && dz < 45 && facing_toward &&
                    self->mp >= (self->file->frames[cf.hit_Ua].mp % 1000) && lf2_random(0x58, 12) == 0) {
                    self->click_DUA = 3;
                    return 1;
                }
                if (cf.hit_Uj > 0 && cf.hit_Uj < MAX_FRAMES && dx < 180 && dz < 45 &&
                    self->mp >= (self->file->frames[cf.hit_Uj].mp % 1000) && lf2_random(0x5b, 12) == 0) {
                    self->click_DUJ = 3;
                    return 1;
                }
            }
            return 0;
        }
    } else if (ed_ai == 4) {
        // NTSD 2.4 frame-driven jutsu & stance follow-up AI:
        // Never stall at long range (dx > 420); always close distance first, then cast verified hit_* jutsus!
        const frame_t& cf = self->file->frames[self->frame_id1];
        // 1) Release chakra charge (state 17) once MP is sufficient or enemy closes in
        if (self_state == 17) {
            if (self->mp >= 320 || dx < 190 || incoming_proj != 0) {
                self->holding_attack = 0;
                self->click_attack = 1;
                return 1;
            }
            return 1;
        }
        // 2) Follow-up inputs on multi-stage jutsu stance frames (e.g. Itachi F280 Katon, F293 Amaterasu, F121 Tsukuyomi)
        if (self->frame_id1 >= 120 &&
            (self_state == 3 || self_state == 9 || self_state == 15)) {
            if (cf.hit_d >= 140 && cf.hit_d < MAX_FRAMES &&
                self->mp >= (self->file->frames[cf.hit_d].mp % 1000) && lf2_random(0x61, 3) == 0) {
                self->holding_defend = 0;
                self->click_defend = 1;
                return 1;
            }
            if (cf.hit_j >= 140 && cf.hit_j < MAX_FRAMES &&
                self->mp >= (self->file->frames[cf.hit_j].mp % 1000) && lf2_random(0x62, 3) == 0) {
                self->holding_jump = 0;
                self->click_jump = 1;
                return 1;
            }
            if (cf.hit_a >= 140 && cf.hit_a < MAX_FRAMES &&
                self->mp >= (self->file->frames[cf.hit_a].mp % 1000)) {
                self->holding_attack = 0;
                self->click_attack = 1;
                return 1;
            }
        }
        // 3) Neutral jutsu triggers within active combat range (dx <= 420)
        if ((self_state == static_cast<int32_t>(STATE_STANDING) || self_state == static_cast<int32_t>(STATE_WALKING)) &&
            target_state != static_cast<int32_t>(STATE_LYING)) {
            auto can_cast = [&](uint32_t fid) -> bool {
                if (fid == 0 || fid >= MAX_FRAMES) return false;
                const frame_t& tf = self->file->frames[fid];
                if (tf.present == 0) return false;
                const int32_t mp_need = (tf.mp > 0) ? (tf.mp % 1000) : 0;
                const int32_t hp_need = (tf.mp >= 1000) ? ((tf.mp / 1000) * 10) : 0;
                return self->mp >= mp_need && self->hp > hp_need + 40;
            };
            if (dx <= 420 && dz < 42) {
                if (dx > 90 && can_cast(cf.hit_Fa) && lf2_random(0x65, 14) == 0) {
                    if (self->x < target->x) self->click_DRA = 3;
                    else self->click_DLA = 3;
                    return 1;
                }
                if (dx > 75 && can_cast(cf.hit_Fj) && lf2_random(0x66, 14) == 0) {
                    if (self->x < target->x) self->click_DRJ = 3;
                    else self->click_DLJ = 3;
                    return 1;
                }
                if (dx < 320 && facing_toward && can_cast(cf.hit_Ua) && lf2_random(0x67, 14) == 0) {
                    self->click_DUA = 3;
                    return 1;
                }
                if (dx < 260 && facing_toward && can_cast(cf.hit_Da) && lf2_random(0x68, 16) == 0) {
                    self->click_DDA = 3;
                    return 1;
                }
                if (dx < 260 && facing_toward && can_cast(cf.hit_Dj) && lf2_random(0x69, 18) == 0) {
                    self->click_DDJ = 3;
                    return 1;
                }
                if (dx < 220 && facing_toward && can_cast(cf.hit_Uj) && lf2_random(0x6a, 18) == 0) {
                    self->click_DUJ = 3;
                    return 1;
                }
            } else if (dx > 420 && self->mp < 110 && incoming_proj == 0 &&
                       can_cast(cf.hit_ja) && self->file->frames[cf.hit_ja].state < 4000 &&
                       lf2_random(0x6b, 35) == 0) {
                self->click_DJA = 3;
                return 1;
            }
        }
        return 0;
    }"""
)

patch_once(
    "src/gameplay/ai.cpp",
    "ai_jan_no_empty_return_p6",
    """                    if (ally->file->type == TYPE_CHARACTER && ally->team == self->team &&
                        (ally->hp < ally->dark_hp - 200 || (ally->hp < 200 && ally->hp < ally->dark_hp - 100))) {
                        self->click_DUJ = 3;
                        return 1;
                    }
                }
            }
            return 1;
        }""",
    """                    if (ally->file->type == TYPE_CHARACTER && ally->team == self->team &&
                        (ally->hp < ally->dark_hp - 200 || (ally->hp < 200 && ally->hp < ally->dark_hp - 100))) {
                        self->click_DUJ = 3;
                        return 1;
                    }
                }
            }
            // ai_jan_no_empty_return_p6: if no ally needs healing, continue normal combat/approach instead of freezing!
        }"""
)

patch_once(
    "src/gameplay/ai.cpp",
    "ai_unbounded_nearest_dist_p6",
    """    uint32_t best_target = MAX_OBJECTS;
    int32_t best_dist = 10000;""",
    """    uint32_t best_target = MAX_OBJECTS;
    int32_t best_dist = 100000; // ai_unbounded_nearest_dist_p6"""
)

patch_once(
    "src/gameplay/ai.cpp",
    "ai_ctrl_unbounded_dist_p6",
    """    int32_t nearest_distance = 10000;
    int32_t moving_distance = 10000;
    int32_t special_distance = 10000;""",
    """    // ai_ctrl_unbounded_dist_p6
    int32_t nearest_distance = 100000;
    int32_t moving_distance = 100000;
    int32_t special_distance = 100000;"""
)

patch_once(
    "src/gameplay/ai.cpp",
    "ai_abs_kite_and_ntsd_melee_approach_p6",
    """                bool keep_dist = (cid == HENRY_DAT || cid == RUDOLF_DAT || cid == HUNTER_DAT) ||
                                 (mode == 1 && target->file->type == TYPE_CHARACTER && ai_id >= 20 &&
                                  self->team != 5 &&
                                  (target->hp > self->hp * 2 || (self->hp <= 100 && self->max_hp > 100)));""",
    """                // ai_abs_kite_and_ntsd_melee_approach_p6: in NTSD (ed==4), IDs 4(Sai)/5(Shino)/31(Sound_Nin2) are melee ninjas, not 170px-standoff archers!
                const bool is_ranged_archer = (get_active_edition_index() != 4) &&
                                              (cid == HENRY_DAT || cid == RUDOLF_DAT || cid == HUNTER_DAT);
                bool keep_dist = is_ranged_archer ||
                                 (mode == 1 && target->file->type == TYPE_CHARACTER && ai_id >= 20 &&
                                  self->team != 5 &&
                                  (target->hp > self->hp * 2 || (self->hp <= 100 && self->max_hp > 100)));"""
)

patch_once(
    "src/gameplay/ai.cpp",
    "ai_abs_kite_ranged_and_cancel_p6",
    """            // Melee punch
            bool archer_or_ninja = (cid == HENRY_DAT || cid == RUDOLF_DAT || cid == HUNTER_DAT);
            if (!(archer_or_ninja && target_state != BINARY_STATE_DIZZY)) {
                if (std::abs((target->x - static_cast<int32_t>(self->x_velocity) * 2) - self->x) < 80 &&
                    std::abs(target->z - self->z) < 5 &&
                    lf2_random(0x21, skill3 + 3) == 0 &&
                    target_state != static_cast<int32_t>(STATE_LYING)) {
                    self->click_attack = 1;
                }
            }

            // Ranged attacks & corner kite
            bool face_attack = false;
            if (self->weapon_type == 0 && target_state == BINARY_STATE_DIZZY && archer_or_ninja) {
                if (std::abs((target->x - static_cast<int32_t>(self->x_velocity) * 2) - self->x) < 350 &&
                    std::abs(target->z - self->z) < 5 &&
                    lf2_random(0x22, skill3 + 3) == 0) {
                    face_attack = true;
                }
            } else if (self->weapon_type == 0 && target_state != BINARY_STATE_DIZZY &&
                       (archer_or_ninja || cid == JAN_DAT)) {
                int32_t kite = ((target->x - self->x < 100) &&
                                std::abs(target->z - self->z) < 80 &&
                                lf2_random(0x23, skill3 + 2) == 0) ? 1 : 0;
                if (kite != 0 && self_state != static_cast<int32_t>(STATE_DEFEND)) {
                    if (!(self->follow_order != 0 && far_from(self, target))) {
                        edge_move(self, target, width_limit);
                    }
                    if (!(self->follow_order != 0 && far_from(self, target))) {
                        if (lf2_random(0x24, 17) == 0) self->click_jump = 1;
                    }
                } else if (std::abs((target->x - static_cast<int32_t>(self->x_velocity) * 2) - self->x) < 300 &&
                           std::abs(target->z - self->z) < 5 &&
                           lf2_random(0x25, skill3 + 3) == 0 &&
                           target_state != static_cast<int32_t>(STATE_LYING)) {
                    face_attack = true;
                }
            } else if ((target->hp > self->hp * 2 || (self->hp <= 100 && self->max_hp > 100)) &&
                       mode == 1 && target->file->type == TYPE_CHARACTER &&
                       ai_id >= 20 && self->team != 5) {
                int32_t kite = ((target->x - self->x < 100) &&
                                std::abs(target->z - self->z) < 80 &&
                                lf2_random(0x26, skill3 + 2) == 0) ? 1 : 0;""",
    """            // ai_abs_kite_ranged_and_cancel_p6
            const bool ed_is_ntsd = (get_active_edition_index() == 4);
            bool archer_or_ninja = !ed_is_ntsd && (cid == HENRY_DAT || cid == RUDOLF_DAT || cid == HUNTER_DAT);
            if (!(archer_or_ninja && target_state != BINARY_STATE_DIZZY)) {
                if (std::abs((target->x - static_cast<int32_t>(self->x_velocity) * 2) - self->x) < 80 &&
                    std::abs(target->z - self->z) < 5 &&
                    lf2_random(0x21, skill3 + 3) == 0 &&
                    target_state != static_cast<int32_t>(STATE_LYING)) {
                    self->click_attack = 1;
                }
            }

            // Ranged attacks & corner kite (with std::abs(target->x - self->x) < 100 fix!)
            bool face_attack = false;
            if (self->weapon_type == 0 && target_state == BINARY_STATE_DIZZY && archer_or_ninja) {
                if (std::abs((target->x - static_cast<int32_t>(self->x_velocity) * 2) - self->x) < 350 &&
                    std::abs(target->z - self->z) < 5 &&
                    lf2_random(0x22, skill3 + 3) == 0) {
                    face_attack = true;
                }
            } else if (self->weapon_type == 0 && target_state != BINARY_STATE_DIZZY &&
                       (archer_or_ninja || (!ed_is_ntsd && cid == JAN_DAT))) {
                int32_t kite = ((std::abs(target->x - self->x) < 100) &&
                                std::abs(target->z - self->z) < 80 &&
                                lf2_random(0x23, skill3 + 2) == 0) ? 1 : 0;
                if (kite != 0 && self_state != static_cast<int32_t>(STATE_DEFEND)) {
                    if (!(self->follow_order != 0 && far_from(self, target))) {
                        edge_move(self, target, width_limit);
                    }
                    if (!(self->follow_order != 0 && far_from(self, target))) {
                        if (lf2_random(0x24, 17) == 0) self->click_jump = 1;
                    }
                } else if (std::abs((target->x - static_cast<int32_t>(self->x_velocity) * 2) - self->x) < 300 &&
                           std::abs(target->z - self->z) < 5 &&
                           lf2_random(0x25, skill3 + 3) == 0 &&
                           target_state != static_cast<int32_t>(STATE_LYING)) {
                    face_attack = true;
                }
            } else if ((target->hp > self->hp * 2 || (self->hp <= 100 && self->max_hp > 100)) &&
                       mode == 1 && target->file->type == TYPE_CHARACTER &&
                       ai_id >= 20 && self->team != 5) {
                int32_t kite = ((std::abs(target->x - self->x) < 100) &&
                                std::abs(target->z - self->z) < 80 &&
                                lf2_random(0x26, skill3 + 2) == 0) ? 1 : 0;"""
)

patch_once(
    "src/gameplay/ai.cpp",
    "ai_no_target_cancel_edition_gate_p6",
    """    uint32_t self_cid = self->file->id;
    int32_t f1 = static_cast<int32_t>(self->frame_id1);
    if ((self_cid == FIREN_DAT && f1 >= 255 && f1 <= 261) ||
        (self_cid == DENNIS_DAT && f1 >= 280 && f1 <= 290) ||
        (self_cid == MARK_DAT && f1 >= 240 && f1 <= 245)) {
        self->click_defend = 1;
    }""",
    """    // ai_no_target_cancel_edition_gate_p6
    const int ed_end = get_active_edition_index();
    if (ed_end != 4) {
        uint32_t self_cid = self->file->id;
        if (ed_end >= 1 && ed_end <= 3 && self_cid == 3U) self_cid = FIREN_DAT;
        else if (ed_end >= 1 && ed_end <= 3 && self_cid == 7U) self_cid = 0U;
        int32_t f1 = static_cast<int32_t>(self->frame_id1);
        if ((self_cid == FIREN_DAT && f1 >= 255 && f1 <= 261) ||
            (self_cid == DENNIS_DAT && f1 >= 280 && f1 <= 290) ||
            (self_cid == MARK_DAT && f1 >= 240 && f1 <= 245)) {
            self->click_defend = 1;
        }
    }"""
)

# ==============================================================================
# P6-10. main_web.cpp: Support negative-next transitions & active cpoint.kind==2
#        check in lf2_web_trigger_p1_frame + export follow_order/enemy for QA
# ==============================================================================
patch_once(
    "src/app/main_web.cpp",
    "trigger_p1_frame_neg_next_and_cpoint_p6",
    """    if (o->hp <= 0 || o->weapon_type == 2 || o->cpoint_caught >= 0) return -2;

    auto is_safe_chain = [&](int start_f) -> bool {
        if (start_f < 0 || start_f > 399) return false;
        int cur = start_f;
        for (int hop = 0; hop < 8; ++hop) {
            if (cur < 0 || cur > 399) return false;
            const auto& cf = o->file->frames[cur];
            if (cf.present == 0 || cf.state == 9998) return false;
            if (cf.next == 0 || cf.next == 999 || cf.next == cur) return true;
            if (cf.next < 0 || cf.next > 399) return false;
            cur = cf.next;
        }
        return true;
    };""",
    """    // trigger_p1_frame_neg_next_and_cpoint_p6
    const bool actively_caught = (o->frame_id1 < lf2::MAX_FRAMES && o->file->frames[o->frame_id1].cpoint.kind == 2);
    if (o->hp <= 0 || o->weapon_type == 2 || actively_caught) return -2;

    auto is_safe_chain = [&](int start_f) -> bool {
        if (start_f < 0 || start_f > 399) return false;
        int cur = start_f;
        for (int hop = 0; hop < 8; ++hop) {
            if (cur < 0 || cur > 399) return false;
            const auto& cf = o->file->frames[cur];
            if (cf.present == 0 || cf.state == 9998) return false;
            const int nxt = (cf.next < 0) ? -cf.next : cf.next;
            if (nxt == 0 || nxt == 999 || nxt == cur) return true;
            if (nxt > 399) return false;
            cur = nxt;
        }
        return true;
    };"""
)

patch_once(
    "src/app/main_web.cpp",
    "export_fighter_weapon_and_follow_order_p6",
    r'''               << ",\"facing\":" << static_cast<int>(o->facing)
               << ",\"frame\":" << o->frame_id1
               << "}";''',
    r'''               << ",\"facing\":" << static_cast<int>(o->facing)
               << ",\"frame\":" << o->frame_id1
               << ",\"wtype\":" << o->weapon_type
               << ",\"follow\":" << o->follow_order
               << "}";'''
)


# ==============================================================================
# P6-11. Cross-Edition Hot-Switch Battle/Arena Reset & NTSD Troop Guard
# ==============================================================================
patch_once(
    "src/app/app.cpp",
    "reload_edition_reset_battle_ctx_and_arena_p6",
    """    m_char_phase = char_select_phase_t::PLAYERS;
    m_modal_cpu_open = false;
    m_in_battle = false;
    m_battle_paused = false;""",
    """    // reload_edition_reset_battle_ctx_and_arena_p6
    m_battle_hud_ctx = battle_hud_context_t{};
    m_selected_bg_id = -1;
    m_arena_choice_idx = 0;
    m_selected_stage_choice = 0;
    m_char_phase = char_select_phase_t::PLAYERS;
    m_modal_cpu_open = false;
    m_in_battle = false;
    m_battle_paused = false;"""
)

patch_once(
    "src/app/app.cpp",
    "adjust_battle_unit_ntsd_guard_and_tourn_pkmnt_p6",
    """void app_t::adjust_battle_unit_count(int team_idx, int unit_slot, int delta) {
    if (team_idx < 0 || team_idx > 1 || unit_slot < 0 || unit_slot >= 11) return;""",
    """void app_t::adjust_battle_unit_count(int team_idx, int unit_slot, int delta) {
    // adjust_battle_unit_ntsd_guard_and_tourn_pkmnt_p6
    if (team_idx < 0 || team_idx > 1 || unit_slot < 0 || unit_slot >= 11) return;
    if (m_edition_idx == 4 && (unit_slot == 3 || unit_slot >= 8)) return;"""
)

patch_once(
    "src/app/hud_overlays.cpp",
    "battle_hud_skip_ntsd_33_39_122_123_p6",
    """                // battle_hud_edition_palette_and_token_skip_p5
                if (get_active_edition_index() == 4 && (ctx.unit_ids[slot] == 122 || ctx.unit_ids[slot] == 123)) {
                    ctx.reserve_counts[cell] = 0;
                    continue;
                }""",
    """                // battle_hud_skip_ntsd_33_39_122_123_p6
                if (get_active_edition_index() == 4 &&
                    (ctx.unit_ids[slot] == 33 || ctx.unit_ids[slot] == 39 ||
                     ctx.unit_ids[slot] == 122 || ctx.unit_ids[slot] == 123)) {
                    ctx.reserve_counts[cell] = 0;
                    continue;
                }"""
)

patch_once(
    "src/app/app.cpp",
    "tourn_autofill_exclude_stage57_pkmnt99_p6",
    """                if (entry.id > 0 && (entry.id < 30 || is_lf2net_unlocked())) {""",
    """                // tourn_autofill_exclude_stage57_pkmnt99_p6
                if (entry.id > 0 && entry.id != 99 && (entry.id < 30 || is_lf2net_unlocked())) {"""
)


# ==============================================================================
# P6-12. AI Dodge Tautology Fix (|| -> &&), Sticky Enemy Hostility Gate,
#        Edition Reload Cursor Reset & Transformation-Safe Frame Validator
# ==============================================================================
patch_once(
    "src/gameplay/ai.cpp",
    "ai_dodge_ranged_conjunction_and_ntsd_p6",
    """    if (((cid != static_cast<int32_t>(HENRY_DAT) && cid != static_cast<int32_t>(RUDOLF_DAT)) &&
         cid != static_cast<int32_t>(HUNTER_DAT)) || cid != static_cast<int32_t>(JAN_DAT)) {""",
    """    // ai_dodge_ranged_conjunction_and_ntsd_p6
    const bool dodge_is_ranged = (get_active_edition_index() != 4) &&
        (cid == static_cast<int32_t>(HENRY_DAT) || cid == static_cast<int32_t>(RUDOLF_DAT) ||
         cid == static_cast<int32_t>(HUNTER_DAT) || cid == static_cast<int32_t>(JAN_DAT));
    if (!dodge_is_ranged) {"""
)

patch_once(
    "src/gameplay/ai.cpp",
    "ai_sticky_enemy_hostility_gate_p6",
    """    // 6. Sticky target retention
    int32_t prev = self->enemy;
    if (prev >= 0 && prev < static_cast<int32_t>(MAX_OBJECTS) && world->is_object_exists[prev] == 1 &&
        world->objects[prev] && world->objects[prev]->hp > 0 &&
        lf2_random(0x13, 30) > 0 && world->objects[prev]->file &&
        world->objects[prev]->file->type == TYPE_CHARACTER) {
        target_id = prev;
    } else {
        self->enemy = target_id;
    }""",
    """    // 6. Sticky target retention (ai_sticky_enemy_hostility_gate_p6)
    int32_t prev = self->enemy;
    const object_t* prev_obj = (prev >= 0 && prev < static_cast<int32_t>(MAX_OBJECTS) && world->is_object_exists[prev] == 1)
        ? world->objects[prev] : nullptr;
    const bool prev_hostile = prev_obj && prev != ai_id &&
        !((prev_obj->team == self->team) || (mode == 1 && self->team != 5 && prev_obj->team != 5));
    if (prev_hostile && prev_obj->hp > 0 &&
        lf2_random(0x13, 30) > 0 && prev_obj->file &&
        prev_obj->file->type == TYPE_CHARACTER) {
        target_id = prev;
    } else {
        self->enemy = target_id;
    }"""
)

patch_once(
    "src/app/app.cpp",
    "reload_edition_reset_menu_cursors_p6",
    """    m_selected_bg_id = -1;
    m_arena_choice_idx = 0;
    m_selected_stage_choice = 0;""",
    """    m_selected_bg_id = -1;
    m_arena_choice_idx = 0;
    m_selected_stage_choice = 0;
    m_title_cursor = 0;
    m_mode_cursor = 0;"""
)

patch_once(
    "src/app/main_web.cpp",
    "trigger_p1_frame_accept_transform_states_p6",
    """            const auto& cf = o->file->frames[cur];
            if (cf.present == 0 || cf.state == 9998) return false;
            const int nxt = (cf.next < 0) ? -cf.next : cf.next;""",
    """            const auto& cf = o->file->frames[cur];
            if (cf.present == 0 || cf.state == 9998) return false;
            // trigger_p1_frame_accept_transform_states_p6
            if (cf.state == 9995 || (cf.state >= 4000 && cf.state < 5000) || (cf.state > 7999 && cf.state < 9000)) return true;
            const int nxt = (cf.next < 0) ? -cf.next : cf.next;"""
)

print("[PHASE 6 PATCHES APPLIED SUCCESSFULLY]")
