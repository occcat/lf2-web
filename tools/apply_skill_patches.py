"""Repair specific broken links in the in-memory roster without rewriting assets."""
from apply_phase6_patches import patch_once, read_text


patch_once(
    "src/gameplay/entity.cpp", "init_rudolf_copy_target",
    "    obj->uid = -1;                     // 0x324",
    """    obj->uid = -1;                     // 0x324
    // init_rudolf_copy_target: file 0 is valid, so no captured character uses -1.
    obj->transformed_to_id = -1;""",
)

patch_once(
    "src/app/app.cpp", "repair_missing_skill_links",
    "            m_loaded_files[count] = f;",
    """            // repair_missing_skill_links: only repair the known incomplete definitions.
            const int edition = get_edition_index();
            if (f->type == TYPE_CHARACTER) {
                auto& frames = f->frames;
                auto resume = [&](int source, int missing, int target) {
                    if (frames[source].present && frames[source].next == missing &&
                        !frames[missing].present && (target == 999 || frames[target].present))
                        frames[source].next = target;
                };
                if (edition >= 1 && edition <= 3 && f->id == 5) resume(360, 361, 362);
                // One input completes Amaterasu. Defend during startup still casts early.
                if (edition == 4 && f->id == 9 && frames[293].present &&
                    frames[293].next == 999 && frames[293].hit_d == 294 &&
                    frames[294].present && frames[294].next == 295 && frames[295].present)
                    frames[293].next = 294;
                if (edition == 4 && f->id == 15) {
                    resume(124, 297, 999);
                    resume(125, 297, 999);
                }
                if (edition == 4 && (f->id == 24 || f->id == 56) &&
                    !frames[29].present && frames[294].present &&
                    frames[292].hit_a == 294 && frames[292].hit_d == 294 && frames[292].hit_j == 294 &&
                    frames[293].hit_a == 294 && frames[293].hit_d == 294 && frames[293].hit_j == 29)
                    frames[293].hit_j = 294;
                if (edition == 4 && f->id == 33) resume(128, 260, 999);
                auto has_bandit_chain = [&]() {
                    int next = 351;
                    for (int step = 0; step < static_cast<int>(MAX_FRAMES); ++step) {
                        if (next < 0 || next >= static_cast<int>(MAX_FRAMES) || !frames[next].present)
                            return false;
                        if (next == 320) return frames[next].state == 8053;
                        next = frames[next].next;
                    }
                    return false;
                };
                if ((edition == 2 || edition == 3) && f->id == 30 &&
                    frames[0].present && frames[0].hit_ja == 350 && !frames[350].present &&
                    frames[351].next == 352 && has_bandit_chain()) {
                    // The same transformation in the first edition has a 20-tick
                    // windup. Reuse this edition's standing pose and own the hit boxes.
                    auto& ready = frames[350];
                    const auto& idle = frames[0];
                    ready.present = 1;
                    ready.pic = idle.pic;
                    ready.centerx = idle.centerx;
                    ready.centery = idle.centery;
                    ready.wpoint = idle.wpoint;
                    ready.state = 3;
                    ready.wait = 20;
                    ready.next = 999;
                    ready.hit_a = 351;
                    ready.mp = 25;
                    if (idle.bdys && idle.bdys_size) {
                        ready.bdys_size = idle.bdys_size;
                        ready.bdys = new bdy_t[5]();
                        std::copy_n(idle.bdys, idle.bdys_size, ready.bdys);
                    }
                }
            }
            m_loaded_files[count] = f;""",
)

patch_once(
    "src/gameplay/entity.cpp", "file->frames[212].present && obj->y",
    "file->frames[obj->frame_id1].state == STATE_STANDING && obj->y < 0) {",
    "file->frames[obj->frame_id1].state == STATE_STANDING && file->frames[212].present && obj->y < 0) {",
)
patch_once(
    "src/gameplay/entity.cpp", "airborne_from_999 = file->frames",
    """                    airborne_from_999 = true;
                    obj->frame_id1 = 212;""",
    """                    airborne_from_999 = file->frames[212].present != 0;
                    obj->frame_id1 = airborne_from_999 ? 212 : 0;""",
)

patch_once(
    "src/app/app.cpp", "mirror_zero_speed_spread",
    "                    if (no->x_velocity > 0.0 && spread > 0.0) no->x_velocity -= spread;",
    """                    // mirror_zero_speed_spread: without initial horizontal speed,
                    // the fan still needs to follow the spawned object's facing.
                    if (no->x_velocity == 0.0)
                        no->x_velocity = no->facing == FACING_RIGHT ? spread : -spread;
                    else if (no->x_velocity > 0.0 && spread > 0.0) no->x_velocity -= spread;""",
)

patch_once(
    "src/gameplay/attack.cpp", "preserve_bat_grab_facing",
    "    attacker->facing = (injured->x < attacker->x) ? FACING_LEFT : FACING_RIGHT;",
    """    // preserve_bat_grab_facing: a bat already on the target has no
    // horizontal delta. Keep its incoming heading instead of always turning right.
    if (attacker->file->id != BAT_CHASE_DAT || injured->x != attacker->x)
        attacker->facing = (injured->x < attacker->x) ? FACING_LEFT : FACING_RIGHT;""",
)
patch_once(
    "src/gameplay/attack.cpp", "symmetric_bat_grab_shift",
    "    injured->x_position += half_shift;",
    """    // symmetric_bat_grab_shift: round the relative shift once. Truncating
    // two absolute half-pixel coordinates biases every chained catch to the left.
    if (attacker->file->id == BAT_CHASE_DAT) half_shift = static_cast<int32_t>(half_shift);
    injured->x_position += half_shift;""",
)

patch_once(
    "src/gameplay/entity.cpp", "mirror_vanilla_bat_launch",
    "                bat->x_velocity = static_cast<double>(lf2_random(4, 21) - 11);",
    """                // mirror_vanilla_bat_launch: keep the same random draw relative
                // to the caster, including the backward part of the spread.
                bat->x_velocity = static_cast<double>(lf2_random(4, 21) - 11);
                if (get_active_edition_index() == 0 && obj->facing == FACING_LEFT)
                    bat->x_velocity = -bat->x_velocity;""",
)
patch_once(
    "src/gameplay/entity.cpp", "round_vanilla_bat_motion",
    """    obj->x = static_cast<int32_t>(obj->x_position);
    obj->y = static_cast<int32_t>(obj->y_position);
    obj->z = static_cast<int32_t>(obj->z_position);
    if (obj->frame_id1 < MAX_FRAMES &&""",
    """    // round_vanilla_bat_motion: quantize displacement from the last
    // collision coordinate. Keep the precise position for the next tick.
    if (file->id == BAT_CHASE_DAT && get_active_edition_index() == 0)
        obj->x += static_cast<int32_t>(std::round(obj->x_position - obj->x));
    else
        obj->x = static_cast<int32_t>(obj->x_position);
    obj->y = static_cast<int32_t>(obj->y_position);
    obj->z = static_cast<int32_t>(obj->z_position);
    if (obj->frame_id1 < MAX_FRAMES &&""",
)

patch_once(
    "src/app/app.cpp", "ntsd_shadow_clone_master",
    "                    no->blink_time = obj->blink_time;",
    """                    // ntsd_shadow_clone_master: wind relays only survive a few ticks.
                    // Owner is a player seat, not necessarily the packed world index.
                    if (get_edition_index() == 4 && of->id == 33 &&
                        obj->file->type == TYPE_ATTACK && obj->file->id == 204) {
                        for (uint32_t k = 0; k < MAX_OBJECTS; ++k) {
                            auto* caster = m_world.objects[k];
                            if (m_world.is_object_exists[k] && caster && caster->file &&
                                caster->file->type == TYPE_CHARACTER && caster->clone < 0 &&
                                caster->owner == obj->owner && caster->team == obj->team) {
                                no->clone = static_cast<int32_t>(k);
                                break;
                            }
                        }
                    }
                    no->blink_time = obj->blink_time;""",
)

patch_once(
    "src/data/dat_loader.cpp", "single_picture_sheet_start",
    "                    size_t p2 = token.find('-');",
    """                    // single_picture_sheet_start: file(36) and file(36-40) both start at 36.
                    size_t p2 = token.find_first_of("-)", p1 + 1);""",
)

# Follow the eye during the blackout without moving fighters or the simulation camera.
app_file = "src/app/app.cpp"
app = read_text(app_file)
start = app.index("    // 1. Arena background pass", app.index("void app_t::render_battle()"))
end = app.index("    // 4. Authentic 8-panel top HUD", start)
arena = app[start:end]
patch_once(
    "src/app/app.h", "battle_view_x() const", "    void render_battle();",
    """    int32_t battle_view_x() const;
    void render_battle();""",
)
patch_once(
    "src/app/app.h", "opponent_hp(m_world, team, battle_view_x()",
    "opponent_hp(m_world, team, m_camera.x,", "opponent_hp(m_world, team, battle_view_x(),",
)
patch_once(
    app_file, "ntsd_genjutsu_view", "void app_t::render_battle() {",
    """int32_t app_t::battle_view_x() const {
    // ntsd_genjutsu_view: a long-range hit can darken an entirely empty screen.
    // Keep the normal view for startup, misses, enemy casts and manual replay panning.
    const int32_t view_x = m_camera.x;
    if (get_edition_index() == 4 && !m_replay_panning && m_background.width > WINDOW_WIDTH) {
        for (uint32_t i = 0; i < MAX_OBJECTS; ++i) {
            if (!m_world.is_object_exists[i]) continue;
            const object_t* fx = m_world.objects[i];
            if (!fx || !fx->file || fx->file->id != 435 || fx->frame_id1 >= MAX_FRAMES ||
                fx->owner >= 8 || !m_slots[fx->owner].joined || !m_slots[fx->owner].is_human) continue;
            const auto pic = fx->file->frames[fx->frame_id1].pic;
            if (pic != 36 && pic != 37 && (pic < 62 || pic > 65)) continue;
            // During the full-screen flash/blackout the eye can be beyond the arena
            // edge. Leave enough room to see the target even against the wall.
            constexpr int margin = 200;
            const int offset = std::clamp(fx->x - view_x, margin, WINDOW_WIDTH - margin);
            return fx->x - offset;
        }
    }
    return view_x;
}

void app_t::render_battle() {""",
)
patch_once(
    app_file, "const int32_t view_x = battle_view_x();", arena,
    "    const int32_t view_x = battle_view_x();\n" + arena.replace("m_camera.x", "view_x"),
)

# Browser key events often share one update. Keep a valid directional prefix
# when Guard + direction or direction + finisher land on the same tick.
patch_once(
    "src/gameplay/entity.cpp", "ntsd_paired_combo_inputs",
    """    int32_t advanced = 0;
    if (combo_stage == 0 && obj->defend_press == 5) {""",
    """    // ntsd_paired_combo_inputs: only ignore presses consumed by this combo.
    int32_t advanced = 0;
    const int initial_stage = combo_stage;
    auto interrupted = [&](char expected) {
        if (combo_stage < initial_stage + 2 || get_active_edition_index() != 4 ||
            (combo_stage == 3 && obj->frame_id1 != 110 && obj->frame_id1 != 111))
            return object_combo_interrupted(obj, expected, advanced) != 0;
        return (obj->defend_press == 5 && initial_stage != 0) ||
               (obj->up_press == 5 && mid_key != 'U') ||
               (obj->down_press == 5 && mid_key != 'D') ||
               (obj->left_press == 5 && mid_key != 'L') ||
               (obj->right_press == 5 && mid_key != 'R') ||
               (obj->jump_press == 5 && (combo_stage != 3 || final_key != 'j')) ||
               (obj->attack_press == 5 && (combo_stage != 3 || final_key != 'a'));
    };
    if (combo_stage == 0 && obj->defend_press == 5) {""",
)
for key in ("mid_key", "final_key"):
    patch_once(
        "src/gameplay/entity.cpp", f"if (interrupted({key}))",
        f"if (object_combo_interrupted(obj, {key}, advanced) != 0)",
        f"if (interrupted({key}))",
    )

patch_once(
    app_file, "ntsd_genjutsu_backdrop",
    "        return m_world.objects[a]->z < m_world.objects[b]->z;",
    """        // ntsd_genjutsu_backdrop: the blackout spawns one Z unit in front
        // of the eye. Draw it behind the actors regardless of slot reuse or Z clamping.
        const auto* left = m_world.objects[a];
        const auto* right = m_world.objects[b];
        if (get_edition_index() == 4) {
            auto backdrop = [](const object_t* o) {
                return o->file->id == 214 && o->frame_id1 == 56;
            };
            if (backdrop(left) != backdrop(right)) return backdrop(left);
        }
        return left->z < right->z;""",
)
