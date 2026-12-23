"""Stage fixes verified with real editions in the headless Web battle loop."""
from pathlib import Path


def replace_block(root, relative, old, new):
    path = root / relative
    source = path.read_text(encoding="utf-8")
    if new in source:
        return
    if source.count(old) != 1:
        raise RuntimeError(f"Expected one matching stage patch block in {relative}")
    path.write_text(source.replace(old, new), encoding="utf-8", newline="\n")


def apply(root):
    replace_block(
        root,
        "src/app/stage.h",
        """    bool is_stage_cleared() const { return m_cleared; }""",
        """    void mark_stage_cleared() {
        m_cleared = true;
        m_active_queue.clear();
    }
    bool is_stage_cleared() const { return m_cleared; }""",
    )
    replace_block(
        root,
        "src/app/app.cpp",
        """                    } else {
                        // Final stage cleared
                        m_stage_clear_timer = 100;
                        m_round_counter++;
                    }
                }
                if (false) {
                    // Final stage cleared
                    m_stage_clear_timer = 100;
                    m_round_counter++;
                }""",
        """                    } else {
                        m_stage_mgr.mark_stage_cleared();
                        m_stage_clear_timer = 100;
                        m_round_counter++;
                    }
                }""",
    )
    replace_block(
        root,
        "src/app/app.cpp",
        """        for (uint32_t i = 0; i < MAX_OBJECTS; ++i) {
            if (m_world.is_object_exists[i] && m_world.objects[i] && m_world.objects[i]->file &&
                m_world.objects[i]->hp > 0 && m_world.objects[i]->file->type == TYPE_CHARACTER &&
                m_world.objects[i]->team > 0 && m_world.objects[i]->team < 40 &&
                m_world.objects[i]->team != 5) {
                any_player_alive = true;""",
        """        for (uint32_t i = 0; i < MAX_OBJECTS; ++i) {
            const auto* fighter = m_world.objects[i];
            if (!m_world.is_object_exists[i] || !fighter || !fighter->file ||
                fighter->file->type != TYPE_CHARACTER || fighter->team == 0 ||
                fighter->team >= 40 || fighter->team == 5) {
                continue;
            }
            // F7 is dispatched above and restores the team-one player slots later this tick.
            if (fighter->hp > 0 || (m_recover_cmd == 1 && i < 8 && fighter->team == 1)) {
                any_player_alive = true;""",
    )
    replace_block(
        root,
        "src/app/app.cpp",
        """                            object_t* obj = m_world.objects[i];
                            if (obj->file->type < 1 || obj->weapon_type < 0) {
                                int32_t co = obj->clone;""",
        """                            object_t* obj = m_world.objects[i];
                            // Retire the defeated stage actors before moving players into the next section.
                            if (obj->file->type == TYPE_CHARACTER && obj->team == 5 && obj->hp <= 0 &&
                                obj->reserve < 2 && obj->join_hp <= 0) {
                                m_world.is_object_exists[i] = 0;
                                continue;
                            }
                            if (obj->file->type < 1 || obj->weapon_type < 0) {
                                int32_t co = obj->clone;""",
    )
    replace_block(
        root,
        "src/app/stage.cpp",
        """                            if (tok == "x:") {
                                if (stream >> cur.spawn_x) {
                                    explicit_x.back() = true;
                                }
                            } else if (tok == "y:") {""",
        """                            if (tok == "x:") {
                                std::string coordinate;
                                stream >> coordinate;
                                // NTSD Stage 4-4 spells a negative coordinate as "- 250".
                                if (coordinate == "-") {
                                    std::string magnitude;
                                    stream >> magnitude;
                                    coordinate += magnitude;
                                }
                                std::istringstream value(coordinate);
                                int32_t x = 0;
                                if (value >> x) {
                                    cur.spawn_x = x;
                                    explicit_x.back() = true;
                                }
                            } else if (tok == "y:") {""",
    )

    replace_block(
        root,
        "src/app/stage.h",
        """    void spawn_phase_enemies(global_t* world, const stage_phase_t& phase);""",
        """    void spawn_phase_enemies(global_t* world, const stage_phase_t& phase);
    int32_t spawn_queued_unit(global_t* world, stage_active_queue_slot_t& queue,
                              int32_t index, const stage_spawn_env_t& env);""",
    )
    replace_block(
        root,
        "src/app/stage.cpp",
        """// Authentic sequential single-slot spawner (0x0041B5D0 + 0x00437400):""",
        """int32_t stage_manager_t::spawn_queued_unit(global_t* world, stage_active_queue_slot_t& queue,
                                           int32_t index, const stage_spawn_env_t& env)
{
    int32_t spawned = spawn_unit(world, queue.unit_state, index, env);
    if (!world || spawned >= 0 || queue.is_soldier || queue.is_ambient_loop ||
        !is_character_spawn_id(world, queue.unit_state.id)) {
        return spawned;
    }

    // Preserve a completed section's rescued fighters until a full pool blocks a required spawn.
    constexpr uint32_t first_dynamic_slot = 20;
    for (uint32_t slot = first_dynamic_slot; slot < MAX_OBJECTS; ++slot) {
        if (!world->is_object_exists[slot]) return -1;
    }
    std::array<bool, MAX_OBJECTS> queued_slots{};
    for (const auto& item : m_active_queue) {
        if (item.active_obj_slot >= 0 && item.active_obj_slot < static_cast<int32_t>(MAX_OBJECTS)) {
            queued_slots[static_cast<size_t>(item.active_obj_slot)] = true;
        }
    }

    constexpr int32_t max_recruit_hp = 200;
    int32_t replace = -1;
    int32_t weakest_hp = max_recruit_hp + 1;
    for (uint32_t slot = first_dynamic_slot; slot < MAX_OBJECTS; ++slot) {
        if (queued_slots[slot] || (env.slot_reserved && env.slot_reserved[slot])) continue;
        const auto* obj = world->objects[slot];
        if (!obj || !obj->file || obj->reserve >= 2 || obj->join_hp > 0 || obj->weapon_type != 0) continue;
        const bool expiring = obj->frame_id1 >= MAX_FRAMES ||
            obj->file->frames[obj->frame_id1].state == 9998 ||
            (obj->file->type == TYPE_CHARACTER && obj->hp <= 0 && obj->blink_time > 0 &&
             obj->file->frames[obj->frame_id1].state == STATE_LYING);
        if (expiring) {
            replace = static_cast<int32_t>(slot);
            break;
        }

        // Only ordinary low-health recruits can be retired when no expiring object is available.
        if (obj->file->type == TYPE_CHARACTER && obj->team == 1 && obj->owner == slot &&
            obj->clone < 0 && obj->file->id >= 30 && obj->file->id <= 37 &&
            obj->file->frames[obj->frame_id1].cpoint.kind == 0 && obj->max_hp < weakest_hp) {
            weakest_hp = obj->max_hp;
            replace = static_cast<int32_t>(slot);
        }
    }
    if (replace < 0) return -1;
    world->is_object_exists[replace] = 0;
    spawned = spawn_unit(world, queue.unit_state, index, env);
    if (spawned < 0) world->is_object_exists[replace] = 1;
    return spawned;
}

// Authentic sequential single-slot spawner (0x0041B5D0 + 0x00437400):""",
    )
    replace_block(
        root,
        "src/app/stage.cpp",
        """            q.active_obj_slot = spawn_unit(world, q.unit_state, 0, env);""",
        """            q.active_obj_slot = spawn_queued_unit(world, q, 0, env);""",
    )
    replace_block(
        root,
        "src/app/stage.cpp",
        """            q.remaining_times = (total_times > 1u) ? (total_times - 1u) : 0u;""",
        """            q.remaining_times = total_times - 1u;
            if (q.active_obj_slot < 0 && !q.is_soldier && !q.is_ambient_loop &&
                is_character_spawn_id(world, q.unit_state.id)) {
                ++q.remaining_times;
            }""",
    )
    replace_block(
        root,
        "src/app/stage.cpp",
        """                q.active_obj_slot = spawn_unit(world, q.unit_state, idx, env);""",
        """                q.active_obj_slot = spawn_queued_unit(world, q, idx, env);""",
    )


if __name__ == "__main__":
    apply(Path(__file__).resolve().parents[1] / "LF2-decomp" / "lifted")
