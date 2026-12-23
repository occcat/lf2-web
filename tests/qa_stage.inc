// Compiled into main_web.cpp by the headless test build.
#include "core/random.h"

#include <cstdlib>

namespace {

struct qa_stage_run_t {
    int32_t ticks = 0;
    int32_t round_ticks = 0;
    int32_t snapshot_round = 0;
    int32_t completed_sections = 0;
    int32_t last_x = 0;
    int32_t stuck_ticks = 0;
    int32_t dead_ticks = 0;
    int32_t dodge_step = 0;
    int32_t dodge_attempts = 0;
    int32_t last_enemy_hp = 0;
    int32_t last_enemy_count = 0;
    int32_t idle_combat_ticks = 0;
    bool assisted = false;
    bool cpu = true;
    uint32_t wave_goal = 0;
    int32_t last_hp = 0;
    uint32_t last_stage = 0;
    uint32_t last_phase = 0;
    uint32_t last_wave = 0;
    std::string status;
    std::string json;
};

qa_stage_run_t qa_stage;

void qa_stage_tap(uint8_t vk) {
    g_app->send_vk_down(vk);
    g_app->send_vk_up(vk);
}

const lf2::object_t* qa_stage_player() {
    const auto& world = g_app->get_world();
    if (!world.is_object_exists[0] || !world.objects[0] || !world.objects[0]->file) {
        return nullptr;
    }
    return world.objects[0];
}

void qa_stage_key(lf2::ctrl_action_t action, bool down) {
    const int index = static_cast<int>(action);
    const auto vk = static_cast<uint8_t>(g_app->get_control_config().players[0].keys[index]);
    g_app->set_key_state(vk, down ? 'd' : 'u');
}

const lf2::object_t* qa_stage_target(const lf2::object_t& player, bool rescue_only) {
    const auto& world = g_app->get_world();
    const lf2::object_t* nearest = nullptr;
    int32_t closest = 100000;
    for (uint32_t i = 8; i < lf2::MAX_OBJECTS; ++i) {
        if (!world.is_object_exists[i]) continue;
        const auto* obj = world.objects[i];
        if (!obj || !obj->file || obj->team != 5 || obj->y < -100 ||
            obj->frame_id1 >= lf2::MAX_FRAMES) {
            continue;
        }
        const auto& frame = obj->file->frames[obj->frame_id1];
        const bool hostage = obj->file->type == lf2::TYPE_CRIMINAL && frame.bdys_size > 0 &&
            frame.bdys[0].kind >= 1001;
        const bool fighter = obj->file->type == lf2::TYPE_CHARACTER && obj->clone < 0 &&
            obj->hp > 0 && frame.bdys_size > 0;
        if (!hostage && (rescue_only || !fighter)) continue;
        const int32_t distance = std::abs(player.x - obj->x) + std::abs(player.z - obj->z) * 2;
        if (distance < closest) {
            nearest = obj;
            closest = distance;
        }
    }
    return nearest;
}

enum class qa_stage_dodge_t { none, retreat, quick_attack, shelter };

qa_stage_dodge_t qa_stage_dodge(const lf2::object_t* player, const lf2::stage_manager_t& manager,
                               bool crossing) {
    if (!player || g_app->get_edition_index() != 3 || player->file->id != 52 ||
        manager.get_current_stage_id() != 20) {
        return qa_stage_dodge_t::none;
    }
    if (qa_stage.dodge_step > 0) return qa_stage_dodge_t::quick_attack;
    const uint32_t phase = manager.get_current_phase_index();
    if (phase == 51) return qa_stage_dodge_t::shelter;
    if (phase != 50) return qa_stage_dodge_t::none;

    // Cross the GO threshold during Katian's bodyless Quick Attack, before Bat's scripted strike.
    const int32_t threshold = manager.get_current_phase()->bound - 120;
    if (!crossing && player->x > threshold - 15) return qa_stage_dodge_t::retreat;
    if (crossing && player->x >= threshold - 24 && player->facing == lf2::FACING_RIGHT &&
        player->frame_id1 <= 11) {
        qa_stage.dodge_step = 1;
        ++qa_stage.dodge_attempts;
        return qa_stage_dodge_t::quick_attack;
    }
    return qa_stage_dodge_t::none;
}

void qa_stage_keyboard(const lf2::object_t* player, const lf2::object_t* target, bool crossing,
                       qa_stage_dodge_t dodge) {
    using lf2::ctrl_action_t;
    bool right = crossing;
    bool left = false;
    bool up = false;
    bool down = false;
    bool attack = false;
    bool jump = false;
    bool defend = false;
    if (dodge != qa_stage_dodge_t::none) {
        right = false;
        left = dodge == qa_stage_dodge_t::retreat;
        if (dodge == qa_stage_dodge_t::quick_attack) {
            defend = qa_stage.dodge_step == 1;
            down = qa_stage.dodge_step == 2;
            jump = qa_stage.dodge_step == 3;
            if (++qa_stage.dodge_step >= 25) qa_stage.dodge_step = 0;
        }
    } else if (crossing && qa_stage.stuck_ticks > 60) {
        const int attempt = (qa_stage.stuck_ticks - 60) % 360;
        up = attempt < 90;
        down = attempt >= 180 && attempt < 270;
        jump = attempt % 30 == 0;
        attack = attempt % 12 == 0;
    } else if (!crossing && player && target) {
        const int32_t dx = target->x - player->x;
        const int32_t dz = target->z - player->z;
        const bool faces_target = (dx >= 0) == (player->facing == lf2::FACING_RIGHT);
        const bool close_x = std::abs(dx) <= 30;
        const bool close_z = std::abs(dz) <= 5;
        if (!close_x || !faces_target) {
            left = dx < 0;
            right = dx >= 0;
        }
        up = dz < -5;
        down = dz > 5;
        attack = close_x && close_z && faces_target && qa_stage.ticks % 4 < 2;
        // An enemy can remain beyond a closed GO boundary. Alternate ranged
        // attacks and jumps instead of walking into that boundary indefinitely.
        if (g_app->get_edition_index() == 1 && qa_stage.idle_combat_ticks >= 1000 &&
            !close_x && close_z && faces_target) {
            const int step = qa_stage.ticks % 240;
            defend = step == 0 || step == 80;
            attack = step == 2 || step == 82 || step == 166;
            up = step == 81;
            jump = step == 160;
            if (step < 2 || (step >= 80 && step <= 82)) left = right = false;
            if (step == 1) {
                left = dx < 0;
                right = dx >= 0;
            }
        }
    }
    qa_stage_key(ctrl_action_t::RIGHT, right);
    qa_stage_key(ctrl_action_t::LEFT, left);
    qa_stage_key(ctrl_action_t::UP, up);
    qa_stage_key(ctrl_action_t::DOWN, down);
    qa_stage_key(ctrl_action_t::ATTACK, attack);
    qa_stage_key(ctrl_action_t::JUMP, jump);
    qa_stage_key(ctrl_action_t::DEFEND, defend);
}

struct qa_stage_enemies_t {
    int living = 0;
    int hp = 0;
};

qa_stage_enemies_t qa_stage_enemies(std::ostringstream* details = nullptr) {
    const auto& world = g_app->get_world();
    qa_stage_enemies_t result;
    int shown = 0;
    for (uint32_t i = 8; i < lf2::MAX_OBJECTS; ++i) {
        if (!world.is_object_exists[i]) continue;
        const auto* enemy = world.objects[i];
        if (!enemy || !enemy->file || enemy->file->type != lf2::TYPE_CHARACTER ||
            enemy->team != 5 || enemy->clone >= 0 || enemy->hp <= 0) {
            continue;
        }
        ++result.living;
        result.hp += enemy->hp;
        if (details && shown < 12) {
            if (shown++) *details << ',';
            *details << "{\"id\":" << enemy->file->id << ",\"hp\":" << enemy->hp
                     << ",\"x\":" << enemy->x << ",\"y\":" << enemy->y << ",\"z\":" << enemy->z
                     << ",\"frame\":" << enemy->frame_id1 << '}';
        }
    }
    return result;
}

} // namespace

extern "C" {

EMSCRIPTEN_KEEPALIVE int lf2_qa_stage_phase_count(int stage) {
    const auto* def = g_app->get_stage_manager().get_stage(static_cast<uint32_t>(stage));
    return def ? static_cast<int>(def->phases.size()) : 0;
}

EMSCRIPTEN_KEEPALIVE int lf2_qa_stage_start(int character, int stage, int difficulty,
                                          uint32_t seed, int assisted, int cpu,
                                          uint32_t wave_goal) {
    if (!g_app) return 0;
    qa_stage = {};
    qa_stage.assisted = assisted != 0;
    qa_stage.cpu = cpu != 0;
    qa_stage.wave_goal = wave_goal;
    g_app->reset_input();
    std::srand(seed);
    lf2::lf2_random_reset();
    lf2::reset_spawn_hero_bag();
    const auto* table = lf2::lf2_random_active_table();
    uint8_t seed_table[3000];
    std::copy(table, table + sizeof(seed_table), seed_table);
    lf2::lf2_random_load_table(seed_table, seed * 83, seed * 211);
    g_app->set_difficulty(difficulty);
    lf2_web_quick_stage(character, stage + 100);
    for (int tick = 0; tick < 300 && !g_app->is_in_battle(); ++tick) {
        g_app->update();
    }
    const auto* player = qa_stage_player();
    const auto& manager = g_app->get_stage_manager();
    if (!g_app->is_in_battle() || !player || player->file->id != static_cast<uint32_t>(character) ||
        manager.get_current_stage_id() != static_cast<uint32_t>(stage) ||
        (!manager.get_current_phase() && !g_app->is_survival_stage())) {
        return 0;
    }

    qa_stage.last_hp = player->hp;
    qa_stage.last_x = player->x;
    qa_stage.last_stage = manager.get_current_stage_id();
    qa_stage.last_phase = manager.get_current_phase_index();
    qa_stage.last_wave = g_app->get_survival_manager().get_current_wave();
    return 1;
}

EMSCRIPTEN_KEEPALIVE const char* lf2_qa_stage_advance(int budget, int stop_after) {
    std::ostringstream events;
    bool has_event = false;
    const auto& manager = g_app->get_stage_manager();
    for (int i = 0; i < budget && qa_stage.status.empty(); ++i) {
        const auto* player = qa_stage_player();
        const auto initial_slot = g_app->get_slot(0);
        const bool crossing = g_app->is_stage_go_indicator_active();
        if (player && player->x == qa_stage.last_x && crossing) {
            ++qa_stage.stuck_ticks;
        } else {
            qa_stage.stuck_ticks = 0;
        }
        if (player) qa_stage.last_x = player->x;
        if (qa_stage.ticks % 30 == 0) {
            const auto enemies = qa_stage_enemies();
            if (enemies.hp == qa_stage.last_enemy_hp && enemies.living == qa_stage.last_enemy_count) {
                qa_stage.idle_combat_ticks += 30;
            } else {
                qa_stage.idle_combat_ticks = 0;
            }
            qa_stage.last_enemy_hp = enemies.hp;
            qa_stage.last_enemy_count = enemies.living;
        }
        const bool rescue = manager.get_phase_ticks() > 800;
        const bool stalled = qa_stage.idle_combat_ticks >= 1000;
        const auto* target = player && (rescue || !qa_stage.cpu)
            ? qa_stage_target(*player, qa_stage.cpu && !stalled)
            : nullptr;
        const auto dodge = qa_stage_dodge(player, manager, crossing);
        const bool human = crossing || target || !qa_stage.cpu || g_app->is_curtain_active() ||
            dodge != qa_stage_dodge_t::none;
        if (initial_slot.is_human != human) {
            g_app->set_slot_config(0, true, human, initial_slot.roster_idx, initial_slot.team);
        }
        qa_stage_keyboard(player, target, crossing, dodge);
        if (qa_stage.ticks == 0) qa_stage_tap(lf2::VK_LF2_F5);
        if (qa_stage.assisted) {
            if (qa_stage.ticks == 0) qa_stage_tap(lf2::VK_LF2_F6);
            if (player && player->hp < 500 && g_app->get_round_counter() == 0) {
                qa_stage_tap(lf2::VK_LF2_F7);
            }
        }

        g_app->update();
        ++qa_stage.ticks;
        const uint32_t stage = manager.get_current_stage_id();
        const uint32_t phase = manager.get_current_phase_index();
        const uint32_t wave = g_app->get_survival_manager().get_current_wave();
        const int32_t round = g_app->get_round_counter();
        player = qa_stage_player();
        qa_stage.last_hp = player ? player->hp : 0;
        qa_stage.dead_ticks = qa_stage.last_hp <= 0 ? qa_stage.dead_ticks + 1 : 0;
        if (stage != qa_stage.last_stage || phase != qa_stage.last_phase || wave != qa_stage.last_wave) {
            if (has_event) events << ',';
            has_event = true;
            events << "{\"tick\":" << qa_stage.ticks
                   << ",\"fromStage\":" << qa_stage.last_stage
                   << ",\"fromPhase\":" << qa_stage.last_phase
                   << ",\"stage\":" << stage << ",\"phase\":" << phase
                   << ",\"wave\":" << wave << ",\"hp\":" << qa_stage.last_hp << '}';
            if (stage != qa_stage.last_stage) ++qa_stage.completed_sections;
            qa_stage.idle_combat_ticks = 0;
            qa_stage.last_stage = stage;
            qa_stage.last_phase = phase;
            qa_stage.last_wave = wave;
        }
        if (round == qa_stage.snapshot_round && round > 0) {
            ++qa_stage.round_ticks;
        } else {
            qa_stage.snapshot_round = round;
            qa_stage.round_ticks = 0;
        }
        if (g_app->is_curtain_active() && manager.is_stage_cleared()) {
            qa_stage.status = "cleared";
        } else if (g_app->is_survival_stage() && qa_stage.wave_goal && wave > qa_stage.wave_goal) {
            qa_stage.status = "wave-goal";
        } else if (stop_after > 0 && qa_stage.completed_sections >= stop_after) {
            qa_stage.status = "section-goal";
        } else if (round >= 80 && qa_stage.last_hp <= 0 && !manager.is_stage_cleared()) {
            qa_stage.status = "defeat";
        } else if (qa_stage.dead_ticks >= 1800 && crossing) {
            qa_stage.status = "defeat-at-go";
        } else if (qa_stage.round_ticks >= 180) {
            qa_stage.status = "ending-stalled";
        } else if (!g_app->is_in_battle()) {
            qa_stage.status = "left-battle";
        }
    }

    std::ostringstream details;
    const auto enemies = qa_stage_enemies(&details);
    std::ostringstream out;
    out << "{\"status\":\"" << (qa_stage.status.empty() ? "running" : qa_stage.status)
        << "\",\"ticks\":" << qa_stage.ticks << ",\"stage\":" << qa_stage.last_stage
        << ",\"phase\":" << qa_stage.last_phase << ",\"wave\":" << qa_stage.last_wave
        << ",\"phaseTicks\":" << manager.get_phase_ticks()
        << ",\"goStuckTicks\":" << qa_stage.stuck_ticks
        << ",\"fastForward\":" << (g_app->is_fast_forward() ? "true" : "false")
        << ",\"arenaWidth\":" << g_app->get_active_background().width
        << ",\"playerBound\":" << g_app->get_stage_player_x_bound()
        << ",\"hp\":" << qa_stage.last_hp << ",\"round\":" << g_app->get_round_counter()
        << ",\"go\":" << (g_app->is_stage_go_indicator_active() ? "true" : "false")
        << ",\"dodgeAttempts\":" << qa_stage.dodge_attempts
        << ",\"f6\":" << g_app->get_f6_uses() << ",\"f7\":" << g_app->get_f7_uses()
        << ",\"enemies\":" << enemies.living << ",\"enemyHp\":" << enemies.hp;
    if (const auto* player = qa_stage_player()) {
        out << ",\"player\":{\"id\":" << player->file->id << ",\"mp\":" << player->mp
            << ",\"x\":" << player->x << ",\"y\":" << player->y << ",\"z\":" << player->z
            << ",\"blockedRight\":" << static_cast<int>(player->blocked_right)
            << ",\"frame\":" << player->frame_id1 << '}';
    }
    out << ",\"enemySample\":[" << details.str() << "],\"events\":[" << events.str() << "]}";
    qa_stage.json = out.str();
    return qa_stage.json.c_str();
}

} // extern "C"
