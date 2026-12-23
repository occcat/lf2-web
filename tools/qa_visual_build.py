"""Build a reusable SDL visual QA runner in an independent output directory."""

import argparse
from pathlib import Path
import shutil
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[1]


def inject(source, anchor, replacement):
    if source.count(anchor) != 1:
        raise ValueError(f"Could not locate QA hook {anchor!r}")
    return source.replace(anchor, replacement)


def copy_snapshot(source, destination):
    if sys.platform == "darwin":
        subprocess.run(["cp", "-cR", source, destination], check=True)
    else:
        shutil.copytree(source, destination, symlinks=True)


def build(out):
    if out == ROOT or ROOT in out.parents:
        raise ValueError("Please use a separate scratch directory.")
    out.mkdir(parents=True, exist_ok=True)
    for name in ("LF2-decomp", "build_wasm_obj", "dist"):
        if not (out / name).exists():
            copy_snapshot(ROOT / name, out / name)
    for name in ("tools", "tests"):
        (out / name).mkdir(exist_ok=True)
    for name in ("tools/build_qa.py", "tests/qa_skills.inc", "tests/qa_visual.inc"):
        shutil.copyfile(ROOT / name, out / name)

    app = out / "LF2-decomp/lifted/src/app/app.cpp"
    source = app.read_text()
    if "qa_visual_device()" not in source:
        source = inject(source, "void app_t::render() {\n    if (!m_renderer) return;",
                        """extern SDL_Renderer* qa_visual_device();
void app_t::render() {
    if (!m_renderer) {
        m_renderer = qa_visual_device();
        m_graphics.set_sdl_renderer(m_renderer);
    }
    if (!m_renderer) return;""")
    if "qa_visual_focus" not in source:
        source = inject(source, """        m_renderer = qa_visual_device();
        m_graphics.set_sdl_renderer(m_renderer);
    }
    if (!m_renderer) return;""", """        m_renderer = qa_visual_device();
        m_graphics.set_sdl_renderer(m_renderer);
    }
    if (!m_renderer) return;
    // qa_visual_focus: center the real battle camera on the fixture's attacker.
    if (m_scene == scene_t::BATTLE && m_world.is_object_exists[0] && m_world.objects[0]) {
        m_camera.update_target(m_world.objects[0]->x, m_camera.y);
    }""")
        app.write_text(source)

    qa = out / "tests/qa_skills.inc"
    source = '#include "qa_visual.inc"\n' + qa.read_text()
    source = inject(source, "    if (source < 0 || source >= MAX_FRAMES",
                    """    if (kind != 0) qa_visual_capture("form", -2, p);
    if (source < 0 || source >= MAX_FRAMES""")
    source = inject(source, "    entries.clear();\n    spawned.clear();",
                    """    qa_visual_capture("ready", -1, p);
    entries.clear();
    spawned.clear();""")
    source = inject(source, "        if (!friendly) {\n            if (d.hp < hp)",
                    """        qa_visual_step(ticks, held, p, d.hp < hp, hurt == 0);
        if (!friendly) {
            if (d.hp < hp)""")
    source = inject(source, "    subject = nullptr;\n    keys(sequence, false);",
                    """    qa_visual_capture("recovery", ticks, p);
    subject = nullptr;
    keys(sequence, false);""")
    qa.write_text(source)
    subprocess.run([sys.executable, out / "tools/build_qa.py", "--skills"], check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    build(parser.parse_args().output.resolve())
