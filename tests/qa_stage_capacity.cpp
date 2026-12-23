#include "app/stage.h"

#include <cassert>
#include <iostream>
#include <memory>

namespace {

constexpr uint32_t first_dynamic_slot = 20;
constexpr uint32_t last_dynamic_slot = lf2::MAX_OBJECTS - 1;

struct full_stage_t {
    lf2::global_t world{};
    std::unique_ptr<lf2::object_t[]> objects = std::make_unique<lf2::object_t[]>(lf2::MAX_OBJECTS);
    std::unique_ptr<lf2::file_t> recruit = std::make_unique<lf2::file_t>();
    std::unique_ptr<lf2::file_t> boss = std::make_unique<lf2::file_t>();
    std::unique_ptr<lf2::file_t> prop = std::make_unique<lf2::file_t>();
    lf2::stage_manager_t stage;

    full_stage_t() {
        recruit->id = 30;
        recruit->type = lf2::TYPE_CHARACTER;
        boss->id = 52;
        boss->type = lf2::TYPE_CHARACTER;
        prop->id = 300;
        prop->type = lf2::TYPE_CRIMINAL;
        prop->frames[1].state = 9998;
        world.files[0] = recruit.get();
        world.files[1] = boss.get();

        for (uint32_t i = 0; i < lf2::MAX_OBJECTS; ++i) world.objects[i] = &objects[i];
        world.is_object_exists[0] = 1;
        objects[0].file = boss.get();
        objects[0].team = 1;

        lf2::stage_unit_spawn_state_t entry{};
        entry.id = 30;
        entry.hp = 100;
        for (uint32_t i = first_dynamic_slot; i < lf2::MAX_OBJECTS; ++i) {
            assert(lf2::spawn_unit(&world, entry, 0) == static_cast<int32_t>(i));
            objects[i].team = 1;
        }
        assert(stage.parse_stage_text(
            "<stage> id: 0 <phase> bound: 800 id: 52 hp: 500 <boss> <phase_end> <stage_end>"));
    }
};

void reuses_expiring_prop_first() {
    full_stage_t battle;
    battle.objects[last_dynamic_slot].file = battle.prop.get();
    battle.objects[last_dynamic_slot].frame_id1 = 1;
    battle.stage.start_stage(0, &battle.world);
    assert(battle.objects[last_dynamic_slot].file == battle.boss.get());
    assert(battle.objects[last_dynamic_slot].team == 5);
    assert(battle.objects[first_dynamic_slot].team == 1);
}

void protects_player_and_armed_recruit() {
    full_stage_t battle;
    battle.objects[first_dynamic_slot].weapon_type = 1;
    battle.stage.start_stage(0, &battle.world);
    assert(battle.objects[0].team == 1);
    assert(battle.objects[first_dynamic_slot].team == 1);
    assert(battle.objects[first_dynamic_slot + 1].file == battle.boss.get());
    assert(battle.objects[first_dynamic_slot + 1].team == 5);
}

void retries_required_first_spawn_when_no_slot_can_be_reclaimed() {
    full_stage_t battle;
    for (uint32_t i = first_dynamic_slot; i < lf2::MAX_OBJECTS; ++i) {
        battle.objects[i].weapon_type = 1;
    }
    battle.stage.start_stage(0, &battle.world);
    for (int frame = 0; frame < 30; ++frame) battle.stage.tick_active_spawns(&battle.world);
    assert(battle.stage.has_pending_required_enemies(&battle.world));
    assert(battle.objects[first_dynamic_slot].team == 1);

    battle.world.is_object_exists[last_dynamic_slot] = 0;
    for (int frame = 0; frame < 30; ++frame) battle.stage.tick_active_spawns(&battle.world);
    assert(battle.world.is_object_exists[last_dynamic_slot]);
    assert(battle.objects[last_dynamic_slot].file == battle.boss.get());
    assert(battle.objects[last_dynamic_slot].team == 5);
}

} // namespace

int main() {
    reuses_expiring_prop_first();
    protects_player_and_armed_recruit();
    retries_required_first_spawn_when_no_slot_can_be_reclaimed();
    std::cout << "Stage capacity checks passed\n";
}
