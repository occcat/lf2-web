import pathlib

ROOT = pathlib.Path(__file__).resolve().parent.parent / "LF2-decomp" / "lifted"

def read_text(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")

def write_text(rel: str, content: str) -> None:
    (ROOT / rel).write_text(content, encoding="utf-8", newline="\n")

def patch_once(rel: str, tag: str, old: str, new: str) -> None:
    txt = read_text(rel)
    if tag in txt:
        print(f"[SKIP-P4] {rel} already has {tag}")
        return
    txt_norm = txt.replace("\r\n", "\n")
    old_norm = old.replace("\r\n", "\n")
    new_norm = new.replace("\r\n", "\n")
    if old_norm not in txt_norm:
        raise RuntimeError(f"[FAIL-P4] Could not find target block for {tag} in {rel}")
    txt_norm = txt_norm.replace(old_norm, new_norm, 1)
    write_text(rel, txt_norm)
    print(f"[OK-P4] Patched {rel} ({tag})")

# ==============================================================================
# P4-1. Signed itr_t::fall (int32_t) in src/core/itr.h (fixes 215 fall:-1 frames)
# ==============================================================================
patch_once(
    "src/core/itr.h",
    "signed_itr_fall_p4",
    "    uint32_t fall;           // 0x1C",
    "    int32_t  fall;           // 0x1C // signed_itr_fall_p4"
)

# ==============================================================================
# P4-2. Negative MP continuous drain fix in src/gameplay/entity.cpp (832 frames)
# ==============================================================================
patch_once(
    "src/gameplay/entity.cpp",
    "negative_mp_drain_fix_p4",
    r"""                int32_t fmp = file->frames[obj->frame_id1].mp;
                if (fmp < 0 && match_running) {
                    if (obj->mp < fmp) {
                        obj->frame_id1 = file->frames[obj->frame_id1].hit_d;
                    } else {
                        obj->mp += fmp;
                        obj->mp_used -= static_cast<uint32_t>(fmp);
                    }""",
    r"""                // negative_mp_drain_fix_p4
                int32_t fmp = file->frames[obj->frame_id1].mp;
                if (fmp < 0 && match_running) {
                    const int32_t drain = -fmp;
                    if (obj->mp < drain) {
                        obj->frame_id1 = file->frames[obj->frame_id1].hit_d;
                    } else {
                        obj->mp -= drain;
                        obj->mp_used += static_cast<uint32_t>(drain);
                    }"""
)

# ==============================================================================
# P4-3. Authentic wpoint_sync_single in src/gameplay/weapon.cpp
#   - Do not force weapon->frame_id1 = 0 when holder_frame->wpoint.kind == 0
#   - Handle weaponact >= MAX_FRAMES (1000/9998 in NTSD chakra charge) by despawning
#   - Guard dual-anchor alignment on w_frame->wpoint.kind == 2
# ==============================================================================
patch_once(
    "src/gameplay/weapon.cpp",
    "authentic_wpoint_sync_p4",
    r"""    // 2. Dual-anchor wpoint synchronization
    const wpoint_t& wp = holder_frame->wpoint;
    weapon->frame_id1 = (wp.weaponact < MAX_FRAMES) ? wp.weaponact : 0;
    weapon->facing = holder->facing;
    weapon->shaking = holder->shaking;

    int32_t world_wx = (holder->facing == FACING_RIGHT)
        ? (holder->x - holder_frame->centerx + wp.x)
        : (holder->x + holder_frame->centerx - wp.x);
    int32_t world_wy = holder->y - holder_frame->centery + wp.y;

    const frame_t* w_frame = &weapon->file->frames[weapon->frame_id1];
    if (weapon->facing == FACING_RIGHT) {
        weapon->x = (w_frame->centerx - w_frame->wpoint.x) + world_wx;
    } else {
        weapon->x = (w_frame->wpoint.x - w_frame->centerx) + world_wx;
    }
    weapon->y = (w_frame->centery - w_frame->wpoint.y) + world_wy;

    weapon->z = holder->z;
    if (wp.cover == 0) {
        weapon->z += 1;
        weapon->y -= 1;
    } else {
        weapon->z -= 1;
        weapon->y += 1;
    }

    weapon->z_position = static_cast<double>(weapon->z);
    weapon->x_position = static_cast<double>(weapon->x);
    weapon->y_position = static_cast<double>(weapon->y);

    // 3. Drop weapon when holder is falling (STATE_FALLING = 12) or caught (STATE_PICKED_CAUGHT = 10)""",
    r"""    // authentic_wpoint_sync_p4
    const wpoint_t& wp = holder_frame->wpoint;
    weapon->facing = holder->facing;
    weapon->shaking = holder->shaking;

    if (wp.kind == 1) {
        if (wp.weaponact >= MAX_FRAMES) {
            // NTSD sentinel weaponact (e.g. 1000 / 9998 on Chakra Charge end) -> despawn invisible token
            holder->weapon_type = 0;
            holder->weapon_id = 0;
            weapon->weapon_type = 0;
            weapon->holder_id = 0;
            world->is_object_exists[weapon_id] = 0;
            return;
        }
        weapon->frame_id1 = wp.weaponact;

        int32_t world_wx = (holder->facing == FACING_RIGHT)
            ? (holder->x - holder_frame->centerx + wp.x)
            : (holder->x + holder_frame->centerx - wp.x);
        int32_t world_wy = holder->y - holder_frame->centery + wp.y;

        const frame_t* w_frame = &weapon->file->frames[weapon->frame_id1];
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
        }

        weapon->z = holder->z;
        if (wp.cover == 0) {
            weapon->z += 1;
            weapon->y -= 1;
        } else {
            weapon->z -= 1;
            weapon->y += 1;
        }

        weapon->z_position = static_cast<double>(weapon->z);
        weapon->x_position = static_cast<double>(weapon->x);
        weapon->y_position = static_cast<double>(weapon->y);
    } else if (wp.kind == 0) {
        // Frame omits wpoint: keep weapon attached to holder without resetting frame_id1 to 0 (disappear)
        weapon->x = holder->x;
        weapon->y = holder->y - 1000;
        weapon->z = holder->z;
        weapon->x_position = static_cast<double>(weapon->x);
        weapon->y_position = static_cast<double>(weapon->y);
        weapon->z_position = static_cast<double>(weapon->z);
    }

    // 3. Drop weapon when holder is falling (STATE_FALLING = 12) or caught (STATE_PICKED_CAUGHT = 10)"""
)

# ==============================================================================
# P4-4. Attack fixes in src/gameplay/attack.cpp:
#   - Gate ITR_WEAPON_STRENGTH (kind: 5) strictly on held weapon + attacking in 1..4
#   - Signed negative fall (fall: -1) stun-less DoT without hurt-frame flinch
#   - Fire aura (state 18/19 + effect 2) destroys state 3000 projectile (-> frame 20)
# ==============================================================================
patch_once(
    "src/gameplay/attack.cpp",
    "weapon_strength_gate_and_neg_fall_p4",
    r"""            if (itr->kind == ITR_WEAPON_STRENGTH) {
                int32_t h_id = attacker->holder_id;
                if (h_id >= 0 && h_id < static_cast<int32_t>(MAX_OBJECTS) && is_object_exists[h_id]) {
                    object_t* holder = objects[h_id];
                    if (holder && holder->team == injured->team && holder->team != 0 &&
                        i_frame1->state != STATE_ICE &&
                        (injured_file->type != TYPE_LIGHT_WEAPON && injured_file->type != TYPE_HEAVY_WEAPON &&
                         injured_file->type != TYPE_THROW_WEAPON && injured_file->type != TYPE_DRINK) &&
                        (injured_file->id != FREEZE_COLUMN_DAT ||
                         (attacker_file->id == FREEZE_COLUMN_DAT && (i_frame_id1 % 10 != 5 || holder->frame_id1 % 10 != 0)))) {
                        break;
                    }
                }
            }""",
    r"""            // weapon_strength_gate_and_neg_fall_p4
            if (itr->kind == ITR_WEAPON_STRENGTH) {
                if (attacker->weapon_type >= 0) {
                    break;
                }
                int32_t h_id = attacker->holder_id;
                if (h_id < 0 || h_id >= static_cast<int32_t>(MAX_OBJECTS) || !is_object_exists[h_id] ||
                    static_cast<int32_t>(injured_id) == h_id) {
                    break;
                }
                object_t* holder = objects[h_id];
                if (!holder || !holder->file) {
                    break;
                }
                uint32_t hf = (holder->frame_id4 < MAX_FRAMES) ? holder->frame_id4 : holder->frame_id1;
                if (hf >= MAX_FRAMES || holder->file->frames[hf].wpoint.attacking == 0 ||
                    holder->file->frames[hf].wpoint.attacking > 4) {
                    break;
                }
                if (holder->team == injured->team && holder->team != 0 &&
                    i_frame1->state != STATE_ICE &&
                    (injured_file->type != TYPE_LIGHT_WEAPON && injured_file->type != TYPE_HEAVY_WEAPON &&
                     injured_file->type != TYPE_THROW_WEAPON && injured_file->type != TYPE_DRINK) &&
                    (injured_file->id != FREEZE_COLUMN_DAT ||
                     (attacker_file->id == FREEZE_COLUMN_DAT && (i_frame_id1 % 10 != 5 || holder->frame_id1 % 10 != 0)))) {
                    break;
                }
            }"""
)

patch_once(
    "src/gameplay/attack.cpp",
    "negative_fall_stunless_dot_p4",
    r"""    injured->fall += (eff.fall == 0) ? 20 : static_cast<int32_t>(eff.fall);

    if (inj_f3->state == STATE_ICE || inj_f4->state == STATE_FALLING ||
        injured_type == TYPE_LIGHT_WEAPON || injured_type == TYPE_THROW_WEAPON ||
        injured_type == TYPE_DRINK || injured_type == TYPE_HEAVY_WEAPON) {
        injured->fall = 80;
    }

    if (injured_type != TYPE_ATTACK) {
        if (injured->fall > 60) {
            injured->fall = 80;
        } else if (injured->fall > 40) {
            injured->frame_id1 = 226;
            injured->fall = 60;
            if (injured->y < 0) injured->fall = 80;
        } else if (injured->fall > 20) {
            injured->frame_id1 = (injured->facing == attacker->facing) ? 224 : 222;
            injured->fall = 40;
            if (injured->y < 0) injured->fall = 80;
        } else if (injured->fall > 0) {
            injured->frame_id1 = 220;
            injured->fall = 20;
            if (injured->y < 0) {
                injured->frame_id1 = (injured->facing == attacker->facing) ? 224 : 222;
            }
        }
    }""",
    r"""    // negative_fall_stunless_dot_p4
    const bool stunless_negative_fall = (eff.fall < 0 && injured->hp >= 1);
    if (eff.fall < 0) {
        injured->fall = std::max<int32_t>(0, injured->fall + eff.fall);
    } else {
        injured->fall += (eff.fall == 0) ? 20 : eff.fall;
    }

    if (!stunless_negative_fall &&
        (inj_f3->state == STATE_ICE || inj_f4->state == STATE_FALLING ||
         injured_type == TYPE_LIGHT_WEAPON || injured_type == TYPE_THROW_WEAPON ||
         injured_type == TYPE_DRINK || injured_type == TYPE_HEAVY_WEAPON)) {
        injured->fall = 80;
    }

    if (injured_type != TYPE_ATTACK && !stunless_negative_fall) {
        if (injured->fall > 60) {
            injured->fall = 80;
        } else if (injured->fall > 40) {
            injured->frame_id1 = 226;
            injured->fall = 60;
            if (injured->y < 0) injured->fall = 80;
        } else if (injured->fall > 20) {
            injured->frame_id1 = (injured->facing == attacker->facing) ? 224 : 222;
            injured->fall = 40;
            if (injured->y < 0) injured->fall = 80;
        } else if (injured->fall > 0) {
            injured->frame_id1 = 220;
            injured->fall = 20;
            if (injured->y < 0) {
                injured->frame_id1 = (injured->facing == attacker->facing) ? 224 : 222;
            }
        }
    }"""
)

patch_once(
    "src/gameplay/attack.cpp",
    "fire_run_destroys_ball_p4",
    r"""            if ((attacker->file->type == TYPE_CHARACTER || attacker->weapon_type < 0) &&
                att_f1->itrs_size > 0 && att_f1->itrs &&
                att_f1->itrs[0].effect != 2 && att_f1->itrs[0].effect != 20) {""",
    r"""            // fire_run_destroys_ball_p4
            if ((attacker->file->type == TYPE_CHARACTER || attacker->weapon_type < 0) &&
                att_f1->state != STATE_BURNING && att_f1->state != 19 &&
                att_f1->itrs_size > 0 && att_f1->itrs &&
                att_f1->itrs[0].effect != 2 && att_f1->itrs[0].effect != 20) {"""
)

# ==============================================================================
# P4-5. Renderer pic_offset fallback for transformed sprites in src/graphics/renderer.cpp
# ==============================================================================
patch_once(
    "src/graphics/renderer.cpp",
    "transformed_pic_offset_fallback_p4",
    r"""    const frame_t& f = file->frames[obj->frame_id1];
    if (f.present != 0) {
        int sheet_idx = -1;
        SDL_Rect src_rect{};
        const int32_t pic_idx = static_cast<int32_t>(f.pic) + layout.pic_offset;
        if (pic_idx >= 0 && get_sprite_rect(file, static_cast<uint32_t>(pic_idx), sheet_idx, src_rect)) {
            if (sheet_idx >= 0 && sheet_idx < file->bmp_count) {
                SDL_Texture* tex = load_texture(file->bmp_paths[sheet_idx], true);
                if (tex) {
                    draw_sprite(tex, &src_rect, layout.screen_x, layout.screen_y, obj->facing == FACING_LEFT);
                }
            }
        }
    }""",
    r"""    // transformed_pic_offset_fallback_p4
    const frame_t& f = file->frames[obj->frame_id1];
    if (f.present != 0 && f.pic != 999) {
        SDL_Rect src{};
        auto lookup = [&](uint32_t pic) -> SDL_Texture* {
            int sheet = -1;
            if (!get_sprite_rect(file, pic, sheet, src)) return nullptr;
            return load_texture(file->bmp_paths[sheet], true);
        };

        SDL_Texture* tex = nullptr;
        if (layout.pic_offset != 0) {
            // Mod metadata can declare more rows than the BMP actually contains.
            // A nominal match must fit the texture BEFORE on-screen clipping.
            int64_t shifted = static_cast<int64_t>(f.pic) + layout.pic_offset;
            // Kate repeats the first 140 poses, then repeats the 130-cell
            // ice/skill bank. A +140 lookup can be in bounds but one row off.
            if (layout.pic_offset == 140 && f.pic >= 280 && f.pic < 410) {
                int base = -1, copy = -1;
                SDL_Rect a{}, b{};
                if (get_sprite_rect(file, f.pic, base, a) &&
                    get_sprite_rect(file, f.pic + 130, copy, b) &&
                    file->sheet_start[copy] - file->sheet_start[base] == 130 &&
                    std::strcmp(file->bmp_paths[base], file->bmp_paths[copy]) == 0 &&
                    a.x == b.x && a.y == b.y && a.w == b.w && a.h == b.h) {
                    shifted = f.pic + 130;
                }
            }
            if (shifted >= 0 && shifted <= INT32_MAX) {
                tex = lookup(static_cast<uint32_t>(shifted));
                int w = 0, h = 0;
                if (tex && (SDL_QueryTexture(tex, nullptr, nullptr, &w, &h) != 0 ||
                            src.x < 0 || src.y < 0 || src.w <= 0 || src.h <= 0 ||
                            src.x > w - src.w || src.y > h - src.h)) {
                    tex = nullptr;
                }
            }
        }
        if (!tex) tex = lookup(f.pic);
        if (tex) {
            draw_sprite(tex, &src, layout.screen_x, layout.screen_y, obj->facing == FACING_LEFT);
        }
    }"""
)

# ==============================================================================
# P4-6. App battle loop upgrades in src/app/app.cpp:
#   - state: 4000..4999 in-battle character transform (no +140 pic offset)
#   - Held weapon wait_counter reset before opoint so held jutsu weapons emit swirl VFX
#   - opoint: kind: 2 releases previously held weapon cleanly instead of orphaning it
#   - Self-clone 10 HP rule scoped strictly to non-NTSD Rudolf/Julian self-clones
#   - Orphaned clones collapse when master dies + excluded from blocking victory/wave clear
# ==============================================================================
patch_once(
    "src/app/app.cpp",
    "stage_and_vs_exclude_clones_p4",
    r"""            for (uint32_t i = 10; i < MAX_OBJECTS && !enemies_alive; ++i) {
                // stage_enemies_only_type_character
                if (m_world.is_object_exists[i] && m_world.objects[i] &&
                    m_world.objects[i]->file && m_world.objects[i]->file->type == TYPE_CHARACTER &&
                    m_world.objects[i]->team == 5 && m_world.objects[i]->hp > 0) {
                    enemies_alive = true;
                    break;
                }
            }""",
    r"""            for (uint32_t i = 10; i < MAX_OBJECTS && !enemies_alive; ++i) {
                // stage_and_vs_exclude_clones_p4
                if (m_world.is_object_exists[i] && m_world.objects[i] &&
                    m_world.objects[i]->file && m_world.objects[i]->file->type == TYPE_CHARACTER &&
                    m_world.objects[i]->clone < 0 &&
                    m_world.objects[i]->team == 5 && m_world.objects[i]->hp > 0) {
                    enemies_alive = true;
                    break;
                }
            }"""
)

patch_once(
    "src/app/app.cpp",
    "vs_team_counts_exclude_clones_p4",
    r"""        int32_t team_counts[40]{};
        for (uint32_t i = 0; i < MAX_OBJECTS; ++i) {
            if (m_world.is_object_exists[i] && m_world.objects[i] && m_world.objects[i]->file &&
                m_world.objects[i]->hp > 0 && m_world.objects[i]->file->type == TYPE_CHARACTER) {""",
    r"""        int32_t team_counts[40]{};
        for (uint32_t i = 0; i < MAX_OBJECTS; ++i) {
            // vs_team_counts_exclude_clones_p4
            if (m_world.is_object_exists[i] && m_world.objects[i] && m_world.objects[i]->file &&
                m_world.objects[i]->clone < 0 &&
                m_world.objects[i]->hp > 0 && m_world.objects[i]->file->type == TYPE_CHARACTER) {"""
)

patch_once(
    "src/app/app.cpp",
    "state_4xxx_and_clone_master_ko_p4",
    r"""        if (obj->frame_id1 < MAX_FRAMES) {
            uint32_t pre_state = obj->file->frames[obj->frame_id1].state;
            if (obj->file->type == TYPE_CHARACTER && pre_state == 9995) {
                file_t* lex = find_loaded_file(LOUISE_EX_DAT);
                if (lex) obj->file = lex;
                obj->frame_id1 = 0;
            } else if (pre_state > 7999 && pre_state < 9000) {
                file_t* tf = find_loaded_file(pre_state - 8000);
                if (tf) obj->file = tf;
                obj->frame_id1 = 0;
                obj->pic_no_gain = 140;""",
    r"""        // state_4xxx_and_clone_master_ko_p4
        if (obj->file->type == TYPE_CHARACTER && obj->clone >= 0 &&
            obj->clone < static_cast<int32_t>(MAX_OBJECTS) && obj->hp > 0) {
            if (!m_world.is_object_exists[obj->clone] || !m_world.objects[obj->clone] ||
                m_world.objects[obj->clone]->hp <= 0) {
                obj->hp = 0;
                obj->dark_hp = 0;
            }
        }
        if (obj->frame_id1 < MAX_FRAMES) {
            uint32_t pre_state = obj->file->frames[obj->frame_id1].state;
            if (obj->file->type == TYPE_CHARACTER && pre_state == 9995) {
                file_t* lex = find_loaded_file(LOUISE_EX_DAT);
                if (lex) obj->file = lex;
                obj->frame_id1 = 0;
            } else if (pre_state >= 4000 && pre_state < 5000) {
                file_t* tf = find_loaded_file(pre_state - 4000);
                if (tf) {
                    obj->file = tf;
                    obj->frame_id1 = 0;
                    obj->pic_no_gain = 0;
                }
            } else if (pre_state > 7999 && pre_state < 9000) {
                file_t* tf = find_loaded_file(pre_state - 8000);
                if (tf) obj->file = tf;
                obj->frame_id1 = 0;
                obj->pic_no_gain = 140;"""
)

patch_once(
    "src/app/app.cpp",
    "held_weapon_opoint_and_kind2_release_p4",
    r"""        const frame_t& cf = obj->file->frames[obj->frame_id1];
        // opoint_allow_positive_attacker_shaking
        if (cf.opoint.kind > 0 && cf.opoint.oid > 0 && obj->wait_counter == 0 &&
            !(obj->shaking < 0 && obj->file->type == TYPE_CHARACTER)) {""",
    r"""        // held_weapon_opoint_and_kind2_release_p4
        if (obj->weapon_type < 0) {
            obj->wait_counter = 0;
        }
        const frame_t& cf = obj->file->frames[obj->frame_id1];
        // opoint_allow_positive_attacker_shaking
        if (cf.opoint.kind > 0 && cf.opoint.oid > 0 && obj->wait_counter == 0 &&
            !(obj->shaking < 0 && obj->file->type == TYPE_CHARACTER)) {"""
)

patch_once(
    "src/app/app.cpp",
    "clone_hp_and_opoint_kind2_old_weapon_p4",
    r"""                if (of->id == RUDOLF_DAT || of->id == JULIAN_DAT) {
                    no->hp = 10;
                    no->max_hp = 10;
                    no->dark_hp = 10;
                    no->mp = 5;
                }

                if (cf.opoint.kind == 2) {
                    obj->weapon_type = 1;
                    no->weapon_type = -1;
                    obj->weapon_id = ns;
                    no->holder_id = static_cast<int32_t>(i);
                    no->team = obj->team;
                }""",
    r"""                // clone_hp_and_opoint_kind2_old_weapon_p4
                if (of->type == TYPE_CHARACTER) {
                    const bool is_illusion_self_clone =
                        (get_edition_index() != 4) &&
                        (obj->file->id == of->id) &&
                        (of->id == RUDOLF_DAT || of->id == JULIAN_DAT);
                    if (is_illusion_self_clone) {
                        no->hp = 10;
                        no->max_hp = 10;
                        no->dark_hp = 10;
                        no->mp = 5;
                    } else {
                        no->mp = 150;
                    }
                }

                if (cf.opoint.kind == 2) {
                    if (obj->weapon_type != 0 && obj->weapon_id >= 0 &&
                        obj->weapon_id < static_cast<int32_t>(MAX_OBJECTS) &&
                        m_world.is_object_exists[obj->weapon_id] && m_world.objects[obj->weapon_id]) {
                        object_t* old_w = m_world.objects[obj->weapon_id];
                        old_w->weapon_type = 0;
                        old_w->holder_id = 0;
                        if (get_edition_index() == 4 && old_w->file && old_w->file->id == BEER_DAT) {
                            m_world.is_object_exists[obj->weapon_id] = 0;
                        }
                    }
                    obj->weapon_type = 1;
                    no->weapon_type = -1;
                    obj->weapon_id = ns;
                    no->holder_id = static_cast<int32_t>(i);
                    no->team = obj->team;
                }"""
)


# ==============================================================================
# P4-7. Authentic LF2 stage.dat ratio formula: total_times = floor(times * ratio * H)
#   - Entries with ratio < 1.0 (e.g. ratio: 0.3 / 0.4 / 0.7) yield 0 in 1P mode (skipped!)
#   - Entries remain 1 active slot per stage.dat line (sequential replenishment, zero flood)
# ==============================================================================
patch_once(
    "src/app/stage.cpp",
    "authentic_stage_ratio_times_p4",
    r"""            // Authentic ratio rule: base 1 copy for 1P, + floor(ratio * (H - 1)) extra copies for multiplayer
            int32_t copies = 1;
            if (enemy.ratio > 0.0 && m_human_players > 1) {
                copies += static_cast<int32_t>(std::floor(enemy.ratio * static_cast<double>(m_human_players - 1)));
            }
            copies = std::clamp(copies, 1, 12);
            const uint32_t total_times = std::max<uint32_t>(1u, enemy.times);

            for (int32_t c = 0; c < copies; ++c) {
                stage_active_queue_slot_t q{};
                q.unit_state.id = static_cast<int32_t>(enemy.id);
                q.unit_state.spawn_x = enemy.spawn_x;
                q.unit_state.hp = enemy.hp;
                q.unit_state.reserve = enemy.reserve;
                q.unit_state.join_hp = enemy.join;
                q.unit_state.join_reserve = enemy.join_reserve;
                q.unit_state.act = enemy.act;
                q.unit_state.spawn_y = enemy.spawn_y;
                q.is_boss = enemy.is_boss;
                q.is_soldier = enemy.is_soldier;
                q.is_ambient_loop = (!is_character_spawn_id(world, static_cast<int32_t>(enemy.id)) && total_times >= 50u);
                q.active_obj_slot = spawn_unit(world, q.unit_state, 0, env);
                q.remaining_times = (total_times > 1u) ? (total_times - 1u) : 0u;
                q.cooldown = 0;
                m_active_queue.push_back(q);
            }""",
    r"""            // authentic_stage_ratio_times_p4: total_times = floor(base_times * ratio * H) when ratio > 0
            const uint32_t base_times = std::max<uint32_t>(1u, enemy.times);
            uint32_t total_times = base_times;
            if (enemy.ratio > 0.0) {
                const int32_t h_players = std::max<int32_t>(1, m_human_players);
                const double scaled = static_cast<double>(base_times) * enemy.ratio * static_cast<double>(h_players);
                total_times = (scaled >= 1.0) ? static_cast<uint32_t>(std::floor(scaled)) : 0u;
            }
            if (total_times == 0u) {
                continue;
            }

            stage_active_queue_slot_t q{};
            q.unit_state.id = static_cast<int32_t>(enemy.id);
            q.unit_state.spawn_x = enemy.spawn_x;
            q.unit_state.hp = enemy.hp;
            q.unit_state.reserve = enemy.reserve;
            q.unit_state.join_hp = enemy.join;
            q.unit_state.join_reserve = enemy.join_reserve;
            q.unit_state.act = enemy.act;
            q.unit_state.spawn_y = enemy.spawn_y;
            q.is_boss = enemy.is_boss;
            q.is_soldier = enemy.is_soldier;
            q.is_ambient_loop = (!is_character_spawn_id(world, static_cast<int32_t>(enemy.id)) && total_times >= 50u);
            q.active_obj_slot = spawn_unit(world, q.unit_state, 0, env);
            q.remaining_times = (total_times > 1u) ? (total_times - 1u) : 0u;
            q.cooldown = 0;
            m_active_queue.push_back(q);"""
)

print("[ALL PHASE 4 C++ PATCHES DONE]")
