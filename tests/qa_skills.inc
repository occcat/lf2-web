// Test-only adapter. Set up the source pose, then exercise the real input,
// collision and frame advance code. The expected target is never set here.
#include "gameplay/grapple.h"
#include "gameplay/entity.h"
#include "core/random.h"
#include <algorithm>
#include <cmath>
#include <set>
#include <vector>

namespace {
using namespace lf2;
object_t* subject = nullptr;
std::vector<int> entries;
std::set<int> spawned;

void pose(object_t& o, int frame) {
    o.frame_id1 = o.frame_id2 = o.frame_id3 = o.frame_id4 = frame;
    o.wait_counter = 0;
}

void place(object_t& o, int x, int y, int z, int facing) {
    o.x_position = o.x = x;
    o.y_position = o.y = y;
    o.z_position = o.z = z;
    o.facing = facing;
    o.x_velocity = o.y_velocity = o.z_velocity = 0;
    o.blink_time = 0;
}

void keys(const char* sequence, bool down) {
    for (const char* p = sequence; *p; ++p) {
        if (down) g_app->send_vk_down(*p);
        else g_app->send_vk_up(*p);
    }
}

int roster_id(int id) {
    const auto& roster = get_game_roster();
    for (int i = 1; i < static_cast<int>(roster.size()); ++i) {
        if (roster[i].id == static_cast<unsigned>(id)) return i;
    }
    return -1;
}

bool setup_form(int kind, int from, int id, int trigger, int partner) {
    auto& w = g_app->get_world();
    auto& p = *w.objects[0];
    auto& dummy = *w.objects[1];
    if (!p.file || !dummy.file) return false;
    if (kind == 0) return p.file->id == static_cast<unsigned>(id);
    // Unlisted base forms can only be exercised as fixtures, never by misreporting
    // the first fallback roster entry as the requested fighter.
    if (roster_id(from) < 0) p.file = g_app->find_loaded_file(from);
    if (!p.file || p.file->id != static_cast<unsigned>(from)) return false;
    p.blink_time = dummy.blink_time = 0;
    if (kind == 5) return p.file->id == static_cast<unsigned>(id);
    if (kind == 1) {
        if (trigger < 0 || trigger >= MAX_FRAMES || !p.file->frames[trigger].present) return false;
        pose(p, trigger);
        g_app->update();
    } else if (kind == 2) {
        auto& ally = *w.objects[2];
        object_init(&ally);
        ally.file = g_app->find_loaded_file(partner);
        if (!ally.file) return false;
        ally.team = p.team;
        w.is_object_exists[2] = 1;
        place(ally, p.x - 25, 0, p.z, 0);
        p.hp = ally.hp = 176;
        pose(ally, 9);
        pose(p, 9);
        world_process_firzen_fusion(&w, 0);
        if (p.fusion_partner != 2 || w.is_object_exists[2]) return false;
    } else if (kind == 3 || kind == 4) {
        // Copy via the actual throw, then for a second copy return to Rudolf
        // and consume the stored form via the engine's 501 state.
        if (roster_id(id) < 0) dummy.file = g_app->find_loaded_file(id);
        if (!dummy.file || dummy.file->id != static_cast<unsigned>(id)) return false;
        pose(p, 121);
        if (!initiate_grapple(&w, 0, 1)) return false;
        keys("LKJ", true);
        g_app->update();
        keys("LKJ", false);
        for (int t = 0; t < 65 && p.uid < 0; ++t) g_app->update();
        if (p.uid != from || p.transformed_to_id != id) return false;
        if (kind == 4) {
            g_app->update();
            for (char vk : std::string("LKJ")) {
                g_app->send_vk_down(vk);
                g_app->update();
                g_app->send_vk_up(vk);
            }
            for (int t = 0; t < 90 && p.uid != -1; ++t) g_app->update();
            if (p.uid != -1 || p.file->id != static_cast<unsigned>(from)) return false;
            pose(p, trigger);
            g_app->update();
        }
    } else {
        return false;
    }
    return w.is_object_exists[0] && p.file && p.file->id == static_cast<unsigned>(id);
}

template<class Values>
void write_ids(std::ostringstream& os, const Values& values) {
    os << "[";
    bool first = true;
    for (auto n : values) {
        if (!first) os << ",";
        os << n;
        first = false;
    }
    os << "]";
}
} // namespace

// Built into the QA binary only. No changes to the production input dispatcher.
void qa_spawn(int owner, int id) {
    if (subject && owner == 0) spawned.insert(id);
}

void qa_enter(const void* object) {
    if (subject && object == subject) entries.push_back(subject->frame_id1);
}

extern "C" EMSCRIPTEN_KEEPALIVE const char* qa_skill(
    int id, int kind, int from, int trigger, int partner, int source, int facing,
    int y, int grip, int target_y, int target_z, int can_hit, int moving, int friendly,
    const char* sequence, int held, int distance, int seed, int limit, int edge_x, int target_id, int target_frame) {
    using namespace lf2;
    subject = nullptr;
    lf2_random_reset();
    for (int i = 0; i < seed % 127; ++i) lf2_random(0, 32);
    g_app->reset_input();
    const int other = (kind == 3 || kind == 4) ? id : 1;
    const int second = roster_id(other) < 0 ? roster_id(1) : roster_id(other);
    if (second < 0) return R"({"error":"dummy-roster"})";
    lf2_web_quick_vs(from, other, 2);
    g_app->set_slot_config(1, true, true, second, 2);
    g_app->update();
    auto& w = g_app->get_world();
    if (!w.is_object_exists[0] || !w.is_object_exists[1] ||
        !setup_form(kind, from, id, trigger, partner)) return R"({"error":"form"})";
    auto& p = *w.objects[0];
    auto& d = *w.objects[1];
    if (source < 0 || source >= MAX_FRAMES || !p.file->frames[source].present)
        return R"({"error":"source"})";

    // Restore the two participants after the transformation while retaining
    // identity, palette offset, copy and fusion metadata.
    const auto saved = p;
    object_init(&p);
    p.file = saved.file;
    p.pic_no_gain = saved.pic_no_gain;
    p.uid = saved.uid;
    p.transformed_to_id = saved.transformed_to_id;
    p.fusion_partner = saved.fusion_partner;
    p.fusion_state = saved.fusion_state;
    p.fusion_self_id = saved.fusion_self_id;
    p.fusion_partner_id = saved.fusion_partner_id;
    p.firen_counter = saved.firen_counter;
    p.owner = 0;
    p.team = 1;
    object_init(&d);
    d.file = g_app->find_loaded_file(target_id);
    if (!d.file) return R"({"error":"dummy-file"})";
    d.owner = 1;
    d.team = friendly ? 1 : 2;
    w.is_object_exists[1] = 1;
    for (int i = 2; i < MAX_OBJECTS; ++i) w.is_object_exists[i] = 0;
    const auto& bg = g_app->get_active_background();
    const int x = edge_x > 0 ? (facing ? bg.width - edge_x : edge_x)
                             : bg.width >= 1600 ? (facing ? bg.width - 360 : 360) : bg.width / 2;
    const int z = (bg.zboundary_min + bg.zboundary_max) / 2;
    place(p, x, y, z, facing);
    place(d, x + (facing ? -distance : distance), target_y, z + target_z, 1 - facing);
    p.can_hit_flag = can_hit;
    if (moving) p.x_velocity = facing ? -8 : 8;
    pose(p, source);
    // Spawned helpers enter their initial pose with no previous animation frame.
    if (!*sequence) p.frame_id2 = 0xffff;
    if (target_frame < 0 || target_frame >= MAX_FRAMES || !d.file->frames[target_frame].present)
        return R"({"error":"dummy-frame"})";
    // A projectile or puppet is an auxiliary target, never a replacement for P2.
    object_t* extra = nullptr;
    if (d.file->type != TYPE_CHARACTER) {
        extra = w.objects[2];
        object_init(extra);
        extra->file = d.file;
        extra->owner = 1;
        extra->team = 2;
        w.is_object_exists[2] = 1;
        place(*extra, d.x, d.y, d.z, facing);
        pose(*extra, target_frame);
        extra->hp = 1000;
        d.file = g_app->find_loaded_file(1);
    }
    pose(d, 0);
    if (grip == 1 && !initiate_grapple(&w, 0, 1)) return R"({"error":"grapple"})";
    if (!extra && target_frame) pose(d, target_frame);
    g_app->reset_input();
    const int hp = 1000000;
    d.max_hp = d.dark_hp = d.hp = hp;
    if (friendly) {
        d.max_hp = d.dark_hp = 500;
        d.hp = 250;
        p.hp = 250;
    }
    entries.clear();
    spawned.clear();
    std::vector<int> frames;
    int hurt = 0, dx = 0, dy = 0, dz = 0, ticks = 0, invalid = -1;
    int auxiliary_damage = 0;
    bool caught = false, healing = false, invisible = false;
    if ((kind == 3 || kind == 4) && std::string(sequence) == "LKJ") {
        for (char vk : std::string("LK")) {
            g_app->send_vk_down(vk);
            g_app->update();
            g_app->send_vk_up(vk);
        }
        sequence = "J";
    }
    keys(sequence, true);
    subject = &p;
    for (; ticks < limit; ++ticks) {
        if (ticks == held) keys(sequence, false);
        g_app->update();
        if (!w.is_object_exists[0] || !p.file || !w.is_object_exists[1] || !d.file) break;
        if (!friendly) {
            if (d.hp < hp) hurt += hp - d.hp;
            d.hp = d.dark_hp = hp;
        }
        if (extra && w.is_object_exists[2] && extra->file &&
            static_cast<int>(extra->file->id) == target_id) {
            auxiliary_damage = std::max(auxiliary_damage, 1000 - static_cast<int>(extra->hp));
        }
        healing |= d.heal_timer > 0 || p.heal_timer > 0;
        invisible |= p.blink_time < -25;
        if (d.cpoint_caught == 0 && p.cpoint_catcher == 1) caught = true;
        if (p.frame_id1 >= MAX_FRAMES || !p.file->frames[p.frame_id1].present) {
            invalid = p.frame_id1;
            break;
        }
        dx = std::max(dx, std::abs(p.x - x));
        dy = std::max(dy, std::abs(p.y - y));
        dz = std::max(dz, std::abs(p.z - z));
        if (frames.empty() || frames.back() != static_cast<int>(p.frame_id1)) frames.push_back(p.frame_id1);
        for (int i = 2; i < MAX_OBJECTS; ++i) {
            if (!w.is_object_exists[i]) continue;
            auto* o = w.objects[i];
            if (o && o->file && o->owner == 0) spawned.insert(o->file->id);
        }
        if (!friendly && ticks > std::max(36, held) && p.frame_id1 < 4 && (hurt || spawned.empty())) break;
    }
    subject = nullptr;
    keys(sequence, false);
    std::ostringstream out;
    out << R"({"entries":)";
    write_ids(out, entries);
    out << R"(,"frames":)";
    write_ids(out, frames);
    out << R"(,"spawned":)";
    write_ids(out, spawned);
    if (extra) out << R"(,"auxiliaryDamage":)" << auxiliary_damage;
    if (friendly) out << R"(,"allyHp":)" << d.hp << R"(,"healing":)" << healing;
    if (invisible) out << R"(,"invisible":1)";
    out << R"(,"dx":)" << dx << R"(,"dy":)" << dy << R"(,"dz":)" << dz
        << R"(,"damage":)" << hurt << R"(,"caught":)" << caught
        << R"(,"mp":)" << p.mp_used << R"(,"hp":)" << p.hp
        << R"(,"final":)" << (p.file ? static_cast<int>(p.file->id) : -1)
        << R"(,"invalid":)" << invalid << R"(,"ticks":)" << ticks
        << R"(,"lost":)" << (!w.is_object_exists[0] || !w.is_object_exists[1]) << "}";
    g_state_json_buf = out.str();
    return g_state_json_buf.c_str();
}
