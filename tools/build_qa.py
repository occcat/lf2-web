"""Link a local headless runner from the Web build's gameplay objects."""
import argparse
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "LF2-decomp/lifted/src"
OUT = ROOT / "build_wasm_obj"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--skills", action="store_true", help="Trace the input transition before same-tick effects")
    skills = parser.parse_args().skills
    objects = sorted(p for p in OUT.glob("src_*.o") if p.name != "src_app_main_web.o")
    if not (OUT / "src_app_app.o").is_file():
        raise SystemExit("请先从干净上游应用补丁并运行 tools/build_wasm.py")
    bridge = (SRC / "app/main_web.cpp").read_text(encoding="utf-8")
    # Use the real quick-start, key and telemetry exports without creating a browser
    # window, running requestAnimationFrame or opening system audio devices.
    prefix = bridge[:bridge.index("void ensure_ui_sounds_loaded()")]
    exports = bridge[bridge.index("std::string json_escape("):bridge.index("int main(")]
    code = prefix + "void ensure_ui_sounds_loaded() {}\n" + exports + r"""
extern "C" EMSCRIPTEN_KEEPALIVE int qa_init(int edition) {
    g_app = std::make_unique<lf2::app_t>();
    g_app->set_edition_index(edition);
    if (!g_app->load_game_manifest()) return 0;
    g_app->apply_p1_key_preset(0);
    return g_app->get_loaded_file_count();
}

extern "C" EMSCRIPTEN_KEEPALIVE void qa_ticks(int count) {
    for (int i = 0; i < count; ++i) g_app->update();
}
"""
    if skills:
        # A transition can be superseded within a single simulation tick (e.g. a
        # transformation). Observe successful transitions without redirecting them.
        for name, anchor in (
            ("entity", "obj->mp_used += static_cast<uint32_t>(raw_mp % 1000);"),
            ("grapple", "const int32_t next_vact = obj->file->frames[obj->frame_id1].cpoint.vaction;"),
        ):
            source = (SRC / "gameplay" / (name + ".cpp")).read_text(encoding="utf-8")
            if source.count(anchor) != 1:
                raise RuntimeError(f"Cannot place input observer in {name}")
            trace = OUT / ("observe_" + name + ".cpp")
            if name == "entity":
                # A grab on contact can replace the running attack before the end of a tick.
                if source.count("obj->frame_id1 = 85;") != 2:
                    raise RuntimeError("Cannot place run attack observer")
                source = source.replace("obj->frame_id1 = 85;", "obj->frame_id1 = 85; qa_enter(obj);")
            trace.write_text("extern void qa_enter(const void*);\n" +
                             source.replace(anchor, "qa_enter(obj); " + anchor), encoding="utf-8")
            objects.remove(OUT / ("src_gameplay_" + name + ".o"))
            objects.append(trace)
        # Some far-away summons despawn before the next state snapshot.
        source = (SRC / "app/app.cpp").read_text(encoding="utf-8")
        anchor = "spawned_this_tick[ns] = 1;"
        if source.count(anchor) != 1:
            raise RuntimeError("Cannot place spawn observer")
        trace = OUT / "observe_app.cpp"
        trace.write_text("extern void qa_spawn(int, int);\n" +
                         source.replace(anchor, anchor + " qa_spawn(no->owner, of->id);"), encoding="utf-8")
        objects.remove(OUT / "src_app_app.o")
        objects.append(trace)
        code += '#include "qa_skills.inc"\n'
    else:
        code += '#include "qa_stage.inc"\n'
        code += '#include "qa_combat.inc"\n'
    harness = OUT / ("qa_skills.cpp" if skills else "qa.cpp")
    harness.write_text(code, encoding="utf-8")
    subprocess.run([
        "em++", "-std=c++20", "-O2", "-sUSE_SDL=2", "-sUSE_ZLIB=1", "--no-entry",
        "-sENVIRONMENT=node", "-sMODULARIZE=1", "-sALLOW_MEMORY_GROWTH=1",
        "-sINITIAL_MEMORY=268435456", "-sMAXIMUM_MEMORY=1073741824", "-sSTACK_SIZE=1048576",
        "-sEXPORTED_RUNTIME_METHODS=FS,ccall,UTF8ToString",
        *(f"-I{SRC / sub}" for sub in ("", "core", "app", "gameplay", "data", "graphics")),
        f"-I{ROOT / 'tests'}", harness, *objects, "-o", OUT / ("qa_skills.cjs" if skills else "qa.cjs")
    ], check=True)


if __name__ == "__main__":
    main()
