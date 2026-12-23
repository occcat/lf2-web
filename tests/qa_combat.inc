// Test-only battle controls. Keep the production input and summon paths intact.
extern "C" EMSCRIPTEN_KEEPALIVE void qa_duel(int player, int target, int seat, int depth) {
    const bool random = player < 0;
    lf2_web_quick_vs(player, target, random ? -1 : 2);
    if (random) g_app->set_slot_config(0, true, true, 0, 1);
    const int selected = random ? 0 : g_app->get_slot(1).roster_idx;
    if (seat != 1) g_app->set_slot_config(1, false, false, 0, 2);
    g_app->set_slot_config(seat, true, true, selected, 2);
    g_app->update();
    auto& w = g_app->get_world();
    auto& a = *w.objects[0];
    auto& b = *w.objects[1];
    b.z = a.z + depth;
    b.z_position = b.z;
    a.invincible_time = b.invincible_time = 0;
}

extern "C" EMSCRIPTEN_KEEPALIVE void qa_set_hp(int idx, int hp) {
    auto& w = g_app->get_world();
    if (idx >= 0 && idx < lf2::MAX_OBJECTS && w.is_object_exists[idx]) {
        w.objects[idx]->hp = w.objects[idx]->dark_hp = hp;
        w.objects[idx]->mp = 0;
    }
}

extern "C" EMSCRIPTEN_KEEPALIVE int qa_master(int idx) {
    auto& w = g_app->get_world();
    if (idx < 0 || idx >= lf2::MAX_OBJECTS || !w.is_object_exists[idx]) return -1;
    return w.objects[idx]->clone;
}

// Start a secondary player's move to exercise a non-contiguous seat mapping.
extern "C" EMSCRIPTEN_KEEPALIVE void qa_p2_multi_clone() {
    auto* fighter = g_app->get_world().objects[1];
    fighter->frame_id1 = 271;
    fighter->wait_counter = 0;
}

extern "C" EMSCRIPTEN_KEEPALIVE int qa_sheet_start(int id, int index) {
    auto* file = g_app->find_loaded_file(id);
    return file && index >= 0 && index < file->bmp_count ? file->sheet_start[index] : -1;
}
