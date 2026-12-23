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


if __name__ == "__main__":
    apply(Path(__file__).resolve().parents[1] / "LF2-decomp" / "lifted")
