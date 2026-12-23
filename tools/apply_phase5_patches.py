import pathlib

ROOT = pathlib.Path(__file__).resolve().parent.parent / "LF2-decomp" / "lifted"

def read_text(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")

def write_text(rel: str, content: str) -> None:
    (ROOT / rel).write_text(content, encoding="utf-8", newline="\n")

def patch_once(rel: str, tag: str, old: str, new: str) -> None:
    txt = read_text(rel)
    if tag in txt:
        print(f"[SKIP-P5] {rel} already has {tag}")
        return
    txt_norm = txt.replace("\r\n", "\n")
    old_norm = old.replace("\r\n", "\n")
    new_norm = new.replace("\r\n", "\n")
    if old_norm not in txt_norm:
        raise RuntimeError(f"[FAIL-P5] Could not find target block for {tag} in {rel}")
    txt_norm = txt_norm.replace(old_norm, new_norm, 1)
    write_text(rel, txt_norm)
    print(f"[OK-P5] Patched {rel} ({tag})")

# ==============================================================================
# P5-0. Global Active Edition Index Helper (0=vanilla, 1..3=kate, 4=ntsd)
# ==============================================================================
patch_once(
    "src/core/constants.h",
    "active_edition_index_helper_p5",
    "constexpr uint32_t EFFECT_FREEZE           = 30;\n\n} // namespace lf2",
    """constexpr uint32_t EFFECT_FREEZE           = 30;

// active_edition_index_helper_p5
int get_active_edition_index();
void set_active_edition_index(int idx);

} // namespace lf2"""
)

patch_once(
    "src/gameplay/entity.cpp",
    "active_edition_index_impl_p5",
    "namespace lf2 {\n\n// VERIFIED: LF2 0x004061d0",
    """namespace lf2 {

// active_edition_index_impl_p5
namespace {
int g_active_edition_idx = 1;
}
int get_active_edition_index() { return g_active_edition_idx; }
void set_active_edition_index(int idx) { g_active_edition_idx = idx; }

// VERIFIED: LF2 0x004061d0"""
)

patch_once(
    "src/app/app.h",
    "sync_active_edition_idx_p5",
    "    void set_edition_index(int idx) { m_edition_idx = idx; }",
    "    void set_edition_index(int idx) { m_edition_idx = idx; set_active_edition_index(idx); } // sync_active_edition_idx_p5"
)

# ==============================================================================
# P5-1. Airborne non-character state==0 jump-212 hijack & edition-safe DJA/hoe
# ==============================================================================
patch_once(
    "src/gameplay/entity.cpp",
    "char_only_airborne_212_and_ntsd_dja_p5",
    "        if (obj->file->id != LOUIS_DAT || target != 300 || obj->hp < 178 || unlock_chars != 0) {",
    "        // char_only_airborne_212_and_ntsd_dja_p5\n        if (get_active_edition_index() == 4 || obj->file->id != LOUIS_DAT || target != 300 || obj->hp < 178 || unlock_chars != 0) {"
)

patch_once(
    "src/gameplay/entity.cpp",
    "char_only_standing_to_212_p5",
    """    if (static_cast<int32_t>(file->type) >= 0 && obj->frame_id1 < MAX_FRAMES &&
        file->frames[obj->frame_id1].state == STATE_STANDING && obj->y < 0) {
        obj->frame_id1 = 212;
    }""",
    """    // char_only_standing_to_212_p5
    if (file->type == TYPE_CHARACTER && obj->frame_id1 < MAX_FRAMES &&
        file->frames[obj->frame_id1].state == STATE_STANDING && obj->y < 0) {
        obj->frame_id1 = 212;
    }"""
)

patch_once(
    "src/gameplay/entity.cpp",
    "ntsd_hoe_drag_gate_p5",
    """    if (file->id == HOE_DAT) {
        obj->x_position -= obj->x_velocity * 0.2;
    }""",
    """    // ntsd_hoe_drag_gate_p5
    if (get_active_edition_index() != 4 && file->id == HOE_DAT) {
        obj->x_position -= obj->x_velocity * 0.2;
    }"""
)

# ==============================================================================
# P5-2. Weapon hand-height drop (y - 40, not -1000) & undefined frame fallback
# ==============================================================================
patch_once(
    "src/gameplay/weapon.cpp",
    "weapon_drop_hand_height_and_present_frame_p5",
    """    } else if (wp.kind == 0) {
        // Frame omits wpoint: keep weapon attached to holder without resetting frame_id1 to 0 (disappear)
        weapon->x = holder->x;
        weapon->y = holder->y - 1000;
        weapon->z = holder->z;
        weapon->x_position = static_cast<double>(weapon->x);
        weapon->y_position = static_cast<double>(weapon->y);
        weapon->z_position = static_cast<double>(weapon->z);
    }

    // 3. Drop weapon when holder is falling (STATE_FALLING = 12) or caught (STATE_PICKED_CAUGHT = 10)
    if (holder_frame->state == STATE_FALLING || holder_frame->state == STATE_PICKED_CAUGHT) {
        holder->weapon_type = 0;
        weapon->weapon_type = 0;
        weapon->frame_id1 = static_cast<uint32_t>(lf2_random(0x8a, 16));""",
    """    } else if (wp.kind == 0) {
        // weapon_drop_hand_height_and_present_frame_p5: keep at hand height (hidden in render_battle while held)
        weapon->x = holder->x;
        weapon->y = holder->y - 40;
        weapon->z = holder->z;
        weapon->x_position = static_cast<double>(weapon->x);
        weapon->y_position = static_cast<double>(weapon->y);
        weapon->z_position = static_cast<double>(weapon->z);
    }

    // 3. Drop weapon when holder is falling (STATE_FALLING = 12) or caught (STATE_PICKED_CAUGHT = 10)
    if (holder_frame->state == STATE_FALLING || holder_frame->state == STATE_PICKED_CAUGHT) {
        holder->weapon_type = 0;
        weapon->weapon_type = 0;
        const uint32_t rf = static_cast<uint32_t>(lf2_random(0x8a, 16));
        weapon->frame_id1 = (rf < MAX_FRAMES && weapon->file->frames[rf].present != 0) ? rf : 0u;"""
)

patch_once(
    "src/gameplay/weapon.cpp",
    "weapon_kind3_drop_present_frame_p5",
    """    // 5. Explicit weapon drop (wpoint.kind == 3)
    if (wp.kind == 3) {
        weapon->weapon_type = 0;
        holder->weapon_type = 0;
        weapon->frame_id1 = static_cast<uint32_t>(lf2_random(0x8c, 6));""",
    """    // 5. Explicit weapon drop (wpoint.kind == 3) // weapon_kind3_drop_present_frame_p5
    if (wp.kind == 3) {
        weapon->weapon_type = 0;
        holder->weapon_type = 0;
        const uint32_t rf3 = static_cast<uint32_t>(lf2_random(0x8c, 6));
        weapon->frame_id1 = (rf3 < MAX_FRAMES && weapon->file->frames[rf3].present != 0) ? rf3 : 0u;"""
)

# ==============================================================================
# P5-3. Vanilla-only 7+8->51 Firzen fusion gate in grapple.cpp
# ==============================================================================
patch_once(
    "src/gameplay/grapple.cpp",
    "vanilla_only_firzen_fusion_p5",
    """void world_process_firzen_fusion(global_t* world, int32_t unlock_chars)
{
    if (!world) return;""",
    """void world_process_firzen_fusion(global_t* world, int32_t unlock_chars)
{
    // vanilla_only_firzen_fusion_p5: IDs 7+8->51 are Kate+Freeze->KateEX in Kate and Lee+Chiyo->Sasori in NTSD
    if (!world || get_active_edition_index() != 0) return;"""
)

# ==============================================================================
# P5-4. Cross-edition projectile collision safety & Kate Julian (#38) armor
# ==============================================================================
patch_once(
    "src/gameplay/attack.cpp",
    "edition_safe_energy_ball_and_julian38_armor_p5",
    """bool is_convertible_energy_ball(uint32_t fid)
{
    return (fid == JOHN_BALL_DAT || fid == DEEP_BALL_DAT || fid == DENNIS_BALL_DAT ||
            fid == WOODY_BALL_DAT || fid == DAVIS_BALL_DAT ||
            fid == DENNIS_CHASE_DAT || fid == JACK_BALL_DAT);
}""",
    """// edition_safe_energy_ball_and_julian38_armor_p5
bool is_convertible_energy_ball(uint32_t fid)
{
    if (get_active_edition_index() == 4) return false;
    return (fid == JOHN_BALL_DAT || fid == DEEP_BALL_DAT || fid == DENNIS_BALL_DAT ||
            fid == WOODY_BALL_DAT || fid == DAVIS_BALL_DAT ||
            fid == DENNIS_CHASE_DAT || fid == JACK_BALL_DAT);
}"""
)

patch_once(
    "src/gameplay/attack.cpp",
    "kate_julian_38_super_armor_p5",
    """    bool elem_or_pierce = (eff.effect / 10 == 2 || eff.effect / 10 == 3 ||
                           eff.effect == 2 || eff.effect == 3 ||
                           att_fid == JOHN_BISCUIT_DAT || att_fid == HENRY_ARROW2_DAT);

    if (inj_fid == KNIGHT_DAT && injured->bdefend < 16 && !elem_or_pierce) {
        return true;
    }
    if (inj_fid == LOUIS_DAT && injured->bdefend < 2 && !elem_or_pierce &&
        (injured->frame_id1 < 20 || inj_f1->state == 5 || inj_f1->state == 4 || inj_f1->state == 7)) {
        return true;
    }
    if (inj_fid == JULIAN_DAT && injured->bdefend <= 15 &&
        att_fid != JOHN_BISCUIT_DAT && att_fid != HENRY_ARROW2_DAT) {
        return true;
    }""",
    """    // kate_julian_38_super_armor_p5
    const int ed_armor = get_active_edition_index();
    const bool vanilla_pierce_proj = (ed_armor != 4) &&
        (att_fid == JOHN_BISCUIT_DAT || att_fid == HENRY_ARROW2_DAT);
    bool elem_or_pierce = (eff.effect / 10 == 2 || eff.effect / 10 == 3 ||
                           eff.effect == 2 || eff.effect == 3 ||
                           vanilla_pierce_proj);

    if (inj_fid == KNIGHT_DAT && injured->bdefend < 16 && !elem_or_pierce) {
        return true;
    }
    if (inj_fid == LOUIS_DAT && injured->bdefend < 2 && !elem_or_pierce &&
        (injured->frame_id1 < 20 || inj_f1->state == 5 || inj_f1->state == 4 || inj_f1->state == 7)) {
        return true;
    }
    const bool is_julian_armor_id = (inj_fid == JULIAN_DAT) ||
        (ed_armor >= 1 && ed_armor <= 3 && inj_fid == 38);
    if (is_julian_armor_id && injured->bdefend <= 15 && !vanilla_pierce_proj) {
        return true;
    }"""
)

patch_once(
    "src/gameplay/attack.cpp",
    "ntsd_arrow_biscuit_id_guard_p5",
    """    if (attacker->file->id == HENRY_ARROW1_DAT && injured_type == TYPE_CHARACTER) {
        world->is_object_exists[attacker_id] = 0;
    }
    if (attacker->file->id == JOHN_BISCUIT_DAT && injured_type == TYPE_CHARACTER) {
        attacker->hp = 0;
    }""",
    """    // ntsd_arrow_biscuit_id_guard_p5: in NTSD 201 is death.dat and 214 is flash.dat
    if (get_active_edition_index() != 4) {
        if (attacker->file->id == HENRY_ARROW1_DAT && injured_type == TYPE_CHARACTER) {
            world->is_object_exists[attacker_id] = 0;
        }
        if (attacker->file->id == JOHN_BISCUIT_DAT && injured_type == TYPE_CHARACTER) {
            attacker->hp = 0;
        }
    }"""
)

# ==============================================================================
# P5-5. Stage when_clear_goto_phase: branching & reserve/join clear guard
# ==============================================================================
patch_once(
    "src/app/stage.cpp",
    "stage_when_clear_goto_phase_p5",
    """bool stage_manager_t::advance_phase_and_spawn(global_t* world)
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
    }""",
    """bool stage_manager_t::advance_phase_and_spawn(global_t* world)
{
    // stage_when_clear_goto_phase_p5
    const stage_definition_t* stage = get_stage(m_current_stage_id);
    if (!stage) {
        m_cleared = true;
        return false;
    }
    int32_t goto_p = -1;
    if (m_current_phase < stage->phases.size()) {
        goto_p = stage->phases[m_current_phase].when_clear_goto_phase;
    }
    if (goto_p >= 0 && static_cast<size_t>(goto_p) < stage->phases.size()) {
        m_current_phase = static_cast<uint32_t>(goto_p);
    } else {
        m_current_phase++;
    }
    if (m_current_phase >= stage->phases.size()) {
        m_cleared = true;
        m_active_queue.clear();
        return false;
    }"""
)

patch_once(
    "src/app/stage.cpp",
    "stage_update_reserve_join_and_goto_p5",
    """    if (!enemies_alive) {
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
        m_current_phase++;""",
    """    // stage_update_reserve_join_and_goto_p5
    if (!enemies_alive) {
        for (uint32_t i = 10; i < MAX_OBJECTS; ++i) {
            if (world->is_object_exists[i] && world->objects[i] &&
                (!world->objects[i]->file || world->objects[i]->file->type == TYPE_CHARACTER) &&
                world->objects[i]->clone < 0 &&
                world->objects[i]->team == 5 &&
                (world->objects[i]->hp > 0 || world->objects[i]->reserve >= 2 || world->objects[i]->join_hp > 0)) {
                enemies_alive = true;
                break;
            }
        }
    }

    if (!enemies_alive) {
        const int32_t goto_p = stage->phases[m_current_phase].when_clear_goto_phase;
        if (goto_p >= 0 && static_cast<size_t>(goto_p) < stage->phases.size()) {
            m_current_phase = static_cast<uint32_t>(goto_p);
        } else {
            m_current_phase++;
        }"""
)

# ==============================================================================
# P5-6. Survival ver1 missing ID 52 -> 38 fallback
# ==============================================================================
patch_once(
    "src/app/survival.cpp",
    "survival_ver1_boss_id_fallback_p5",
    """            case 5:
            default:
                boss.id = JULIAN_DAT; // Julian (52)
                boss.hp = static_cast<int32_t>(1500.0 * boss_hp_scale);
                break;""",
    """            case 5:
            default:
                // survival_ver1_boss_id_fallback_p5: in ver1 Julian is 38 (ID 52 does not exist)
                boss.id = (get_active_edition_index() == 1) ? 38u : JULIAN_DAT;
                boss.hp = static_cast<int32_t>(1500.0 * boss_hp_scale);
                break;"""
)

# ==============================================================================
# P5-7. Battle Mode HUD edition-aware soldier palettes & NTSD token skip
# ==============================================================================
patch_once(
    "src/app/hud_overlays.cpp",
    "battle_hud_edition_palette_and_token_skip_p5",
    """                if (ctx.reserve_counts[cell] > 0 && active_counts[cell] < ctx.active_caps[cell]) {
                    int32_t free_slot = -1;""",
    """                // battle_hud_edition_palette_and_token_skip_p5
                if (get_active_edition_index() == 4 && (ctx.unit_ids[slot] == 122 || ctx.unit_ids[slot] == 123)) {
                    ctx.reserve_counts[cell] = 0;
                    continue;
                }
                if (ctx.reserve_counts[cell] > 0 && active_counts[cell] < ctx.active_caps[cell]) {
                    int32_t free_slot = -1;"""
)

patch_once(
    "src/app/hud_overlays.cpp",
    "battle_hud_team1_pic_no_gain_p5",
    """                                int32_t hp_val = 500;
                                if (team_base == 0 && tpl->type == TYPE_CHARACTER) {
                                    obj->pic_no_gain = (want_id == 0x25) ? 0x72 : 0x8c;
                                    goto assign_troop_hp;""",
    """                                // battle_hud_team1_pic_no_gain_p5
                                int32_t hp_val = 500;
                                if (team_base == 0 && tpl->type == TYPE_CHARACTER) {
                                    const int ed_b = get_active_edition_index();
                                    if (ed_b == 4) {
                                        obj->pic_no_gain = (want_id == 30) ? 140 : 0;
                                    } else if (ed_b >= 1 && ed_b <= 3 && want_id == 30) {
                                        obj->pic_no_gain = 280;
                                    } else {
                                        obj->pic_no_gain = (want_id == 0x25) ? 0x72 : 0x8c;
                                    }
                                    goto assign_troop_hp;"""
)

# ==============================================================================
# P5-8. app.cpp: Survival compact arena, Stage reserve/join/goto, Pein revert,
#                teleport wall clamp, NTSD sky-weapon filter, hidden wpoint==0
# ==============================================================================
patch_once(
    "src/app/app.cpp",
    "survival_compact_arena_bg_p5",
    """        const size_t stage_bg_idx = static_cast<size_t>(std::clamp(static_cast<int32_t>(stage_id / 10), 0, 5) + 1);
        if (stage_bg_idx < m_backgrounds.size()) {
            m_background = m_backgrounds[stage_bg_idx];
            m_stage_loaded = true;
            m_camera.set_stage_width(m_background.width);
        } else if (const background_t* st_bg = find_background(static_cast<int32_t>(stage_bg_idx))) {
            m_background = *st_bg;
            m_stage_loaded = true;
            m_camera.set_stage_width(m_background.width);
        }""",
    """        // survival_compact_arena_bg_p5: choose compact Coliseum/single-screen arena for procedural Survival
        size_t stage_bg_idx = static_cast<size_t>(std::clamp(static_cast<int32_t>(stage_id / 10), 0, 5) + 1);
        if (m_is_survival_stage && !m_stage_mgr.get_stage(50)) {
            for (size_t bi = 0; bi < m_backgrounds.size(); ++bi) {
                if (m_backgrounds[bi].width >= 794 && m_backgrounds[bi].width <= 1280) {
                    stage_bg_idx = bi;
                    break;
                }
            }
        }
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

patch_once(
    "src/app/app.cpp",
    "app_stage_reserve_join_goto_p5",
    """            for (uint32_t i = 10; i < MAX_OBJECTS && !enemies_alive; ++i) {
                // stage_and_vs_exclude_clones_p4
                if (m_world.is_object_exists[i] && m_world.objects[i] &&
                    m_world.objects[i]->file && m_world.objects[i]->file->type == TYPE_CHARACTER &&
                    m_world.objects[i]->clone < 0 &&
                    m_world.objects[i]->team == 5 && m_world.objects[i]->hp > 0) {
                    enemies_alive = true;
                    break;
                }
            }

            if (!enemies_alive) {
                const uint32_t cur_sid = m_stage_mgr.get_current_stage_id();
                const stage_definition_t* cur_stage = m_stage_mgr.get_stage(cur_sid);
                const uint32_t cur_phase_idx = m_stage_mgr.get_current_phase_index();
                const bool has_next_phase = (cur_stage != nullptr && (cur_phase_idx + 1) < cur_stage->phases.size());""",
    """            // app_stage_reserve_join_goto_p5
            for (uint32_t i = 10; i < MAX_OBJECTS && !enemies_alive; ++i) {
                if (m_world.is_object_exists[i] && m_world.objects[i] &&
                    m_world.objects[i]->file && m_world.objects[i]->file->type == TYPE_CHARACTER &&
                    m_world.objects[i]->clone < 0 &&
                    m_world.objects[i]->team == 5 &&
                    (m_world.objects[i]->hp > 0 || m_world.objects[i]->reserve >= 2 || m_world.objects[i]->join_hp > 0)) {
                    enemies_alive = true;
                    break;
                }
            }

            if (!enemies_alive) {
                const uint32_t cur_sid = m_stage_mgr.get_current_stage_id();
                const stage_definition_t* cur_stage = m_stage_mgr.get_stage(cur_sid);
                const uint32_t cur_phase_idx = m_stage_mgr.get_current_phase_index();
                const int32_t goto_p = (cur_stage != nullptr && cur_phase_idx < cur_stage->phases.size())
                    ? cur_stage->phases[cur_phase_idx].when_clear_goto_phase
                    : -1;
                const uint32_t next_phase_idx = (goto_p >= 0 && cur_stage != nullptr && static_cast<size_t>(goto_p) < cur_stage->phases.size())
                    ? static_cast<uint32_t>(goto_p)
                    : (cur_phase_idx + 1u);
                const bool has_next_phase = (cur_stage != nullptr && next_phase_idx < cur_stage->phases.size());"""
)

patch_once(
    "src/app/app.cpp",
    "app_stage_next_phase_idx_and_survival_bgm_p5",
    """                    if (has_next_phase) {
                        m_stage_mgr.advance_phase_and_spawn(&m_world);
                    } else {
                        const auto wave = m_survival_mgr.generate_wave(next_wave);
                        m_stage_mgr.spawn_custom_wave(&m_world, wave.spawns);
                        get_bgm_manager().play(wave.bgm);
                    }
                    get_bgm_manager().play(survival_manager_t::get_milestone_bgm(next_wave));
                    m_stage_banner_timer = 70;
                } else if (has_next_phase) {
                    const stage_phase_t& cur_phase = cur_stage->phases[cur_phase_idx];
                    const stage_phase_t& next_phase = cur_stage->phases[cur_phase_idx + 1];
                    bool player_crossed = (cur_phase.bound <= 0 || next_phase.bound <= cur_phase.bound);""",
    """                    // app_stage_next_phase_idx_and_survival_bgm_p5
                    if (has_next_phase) {
                        m_stage_mgr.advance_phase_and_spawn(&m_world);
                        if (cur_stage->phases[m_stage_mgr.get_current_phase_index()].music.empty()) {
                            get_bgm_manager().play(survival_manager_t::get_milestone_bgm(next_wave));
                        }
                    } else {
                        const auto wave = m_survival_mgr.generate_wave(next_wave);
                        m_stage_mgr.spawn_custom_wave(&m_world, wave.spawns);
                        get_bgm_manager().play(wave.bgm);
                    }
                    m_stage_banner_timer = 70;
                } else if (has_next_phase) {
                    const stage_phase_t& cur_phase = cur_stage->phases[cur_phase_idx];
                    const stage_phase_t& next_phase = cur_stage->phases[next_phase_idx];
                    bool player_crossed = (next_phase_idx <= cur_phase_idx || cur_phase.bound <= 0 || next_phase.bound <= cur_phase.bound);"""
)

patch_once(
    "src/app/app.cpp",
    "ntsd_pein_no_louis_revert_p5",
    "                if (obj->file->id == LOUISE_EX_DAT && m_cheat_lf2net != 'd') {",
    "                // ntsd_pein_no_louis_revert_p5\n                if (get_edition_index() != 4 && obj->file->id == LOUISE_EX_DAT && m_cheat_lf2net != 'd') {"
)

patch_once(
    "src/app/app.cpp",
    "teleport_stage_wall_clamp_p5",
    """            if (state == 400 && m_shake == 0) {
                m_world.teleport(i, TELEPORT_TO_ENEMY);
            } else if (state == 401 && m_shake == 0) {
                m_world.teleport(i, TELEPORT_TO_TEAM);
            }""",
    """            // teleport_stage_wall_clamp_p5
            if ((state == 400 || state == 401) && m_shake == 0) {
                m_world.teleport(i, (state == 400) ? TELEPORT_TO_ENEMY : TELEPORT_TO_TEAM);
                const int32_t min_tx = 20;
                const int32_t max_tx = std::max<int32_t>(20, stage_w - 20);
                if (obj->x < min_tx) obj->x = min_tx;
                else if (obj->x > max_tx) obj->x = max_tx;
                if (obj->z < z_min) obj->z = z_min;
                else if (obj->z > z_max) obj->z = z_max;
                obj->x_position = static_cast<double>(obj->x);
                obj->z_position = static_cast<double>(obj->z);
            }"""
)

patch_once(
    "src/app/app.cpp",
    "ntsd_sky_weapon_skip_chakra_tokens_p5",
    """            file_t* fp = m_world.files[f] ? m_world.files[f] : m_loaded_files[f];
            if (fp && fp->id >= 100 && fp->id < 200) {""",
    """            // ntsd_sky_weapon_skip_chakra_tokens_p5
            file_t* fp = m_world.files[f] ? m_world.files[f] : m_loaded_files[f];
            if (fp && fp->id >= 100 && fp->id < 200 &&
                !(get_edition_index() == 4 && (fp->id == MILK_DAT || fp->id == BEER_DAT))) {"""
)

patch_once(
    "src/app/app.cpp",
    "edition_boss_mp_regen_and_old_kind2_frame0_p5",
    """                if (obj->file->id == FIRZEN_DAT || obj->file->id == JULIAN_DAT) {
                    eff_hp /= 2;
                }""",
    """                // edition_boss_mp_regen_and_old_kind2_frame0_p5
                const int ed_mp = get_edition_index();
                if ((ed_mp == 0 && (obj->file->id == FIRZEN_DAT || obj->file->id == JULIAN_DAT)) ||
                    (ed_mp >= 1 && ed_mp <= 3 && (obj->file->id == 38 || obj->file->id == FIRZEN_DAT || obj->file->id == JULIAN_DAT))) {
                    eff_hp /= 2;
                }"""
)

patch_once(
    "src/app/app.cpp",
    "opoint_kind2_old_weapon_frame0_reset_p5",
    """                        object_t* old_w = m_world.objects[obj->weapon_id];
                        old_w->weapon_type = 0;
                        old_w->holder_id = 0;
                        if (get_edition_index() == 4 && old_w->file && old_w->file->id == BEER_DAT) {
                            m_world.is_object_exists[obj->weapon_id] = 0;
                        }""",
    """                        // opoint_kind2_old_weapon_frame0_reset_p5
                        object_t* old_w = m_world.objects[obj->weapon_id];
                        old_w->weapon_type = 0;
                        old_w->holder_id = 0;
                        old_w->frame_id1 = 0;
                        if (old_w->file && (old_w->file->frames[0].next >= 1000 ||
                            (get_edition_index() == 4 && (old_w->file->id == BEER_DAT || old_w->file->id == MILK_DAT)))) {
                            m_world.is_object_exists[obj->weapon_id] = 0;
                        }"""
)

patch_once(
    "src/app/app.cpp",
    "f8_rain_skip_ntsd_chakra_tokens_p5",
    "            if (wf->id >= 100 && wf->id < 200 && (wf->id != MILK_DAT || lf2_random(0, 2) != 0)) {",
    "            // f8_rain_skip_ntsd_chakra_tokens_p5\n            if (wf->id >= 100 && wf->id < 200 && !(get_edition_index() == 4 && (wf->id == MILK_DAT || wf->id == BEER_DAT)) && (wf->id != MILK_DAT || lf2_random(0, 2) != 0)) {"
)

patch_once(
    "src/app/app.cpp",
    "hide_held_weapon_when_holder_wpoint_zero_p5",
    """        if (is_entity_visible(obj->blink_time)) {
            m_graphics.draw_character(obj->file, obj, m_camera.x, m_camera.y, 0, m_shake, bars_tex);
        }""",
    """        // hide_held_weapon_when_holder_wpoint_zero_p5
        bool hide_held_no_wpoint = false;
        if (obj->weapon_type < 0 && obj->holder_id >= 0 && obj->holder_id < static_cast<int32_t>(MAX_OBJECTS) &&
            m_world.is_object_exists[obj->holder_id] && m_world.objects[obj->holder_id] &&
            m_world.objects[obj->holder_id]->file && m_world.objects[obj->holder_id]->frame_id1 < MAX_FRAMES &&
            m_world.objects[obj->holder_id]->file->frames[m_world.objects[obj->holder_id]->frame_id1].wpoint.kind == 0) {
            hide_held_no_wpoint = true;
        }
        if (!hide_held_no_wpoint && is_entity_visible(obj->blink_time)) {
            m_graphics.draw_character(obj->file, obj, m_camera.x, m_camera.y, 0, m_shake, bars_tex);
        }"""
)

print("[ALL PHASE 5 C++ PATCHES DONE]")
