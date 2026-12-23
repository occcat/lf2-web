"""Link a local headless runner from the Web build's gameplay objects."""
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "LF2-decomp/lifted/src"
OUT = ROOT / "build_wasm_obj"


def main():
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
    for inc in ("qa_stage.inc", "qa_skills.inc"):
        if (ROOT / "tests" / inc).exists():
            code += f'#include "{inc}"\n'
    harness = OUT / "qa.cpp"
    harness.write_text(code, encoding="utf-8")
    subprocess.run([
        "em++", "-std=c++20", "-O2", "-sUSE_SDL=2", "-sUSE_ZLIB=1", "--no-entry",
        "-sENVIRONMENT=node", "-sMODULARIZE=1", "-sALLOW_MEMORY_GROWTH=1",
        "-sINITIAL_MEMORY=268435456", "-sMAXIMUM_MEMORY=1073741824", "-sSTACK_SIZE=1048576",
        "-sEXPORTED_RUNTIME_METHODS=FS,ccall,UTF8ToString",
        *(f"-I{SRC / sub}" for sub in ("", "core", "app", "gameplay", "data", "graphics")),
        f"-I{ROOT / 'tests'}", harness, *objects, "-o", OUT / "qa.cjs"
    ], check=True)


if __name__ == "__main__":
    main()
