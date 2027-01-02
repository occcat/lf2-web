//! What the window shows if there is no game to run.

use std::path::{Path, PathBuf};

use lf2_app::{render_text_panel, TouchPhase};
use lf2_core::constants::{Edition, VirtualKey};
use lf2_render::{Lf2Renderer, Software794x550Renderer};
use lf2_stream::ShareSet;

use crate::host::{BgmCommand, DesktopEngineHost};
use crate::library::Library;

const STEP_MS: f64 = 100.0;

/// Characters that fit into a line of [`render_text_panel`].
const LINE_CHARS: usize = 94;

/// Shows a text until the player quits with Escape or a finger, or closes the window.
pub struct NoticeHost {
    title: String,
    picture: Software794x550Renderer,
    ticks: u32,
    elapsed_ms: f64,
    quit: bool,
}

impl NoticeHost {
    /// `lines` starts with the heading. The game's font only has ASCII, other characters become
    /// question marks. The window title shows them all.
    pub fn new(title: String, lines: &[String]) -> Self {
        let lines: Vec<String> = lines.iter().flat_map(|line| wrap_ascii(line)).collect();
        let mut renderer = Lf2Renderer::new();
        renderer.begin_frame();
        render_text_panel(&mut renderer, &lines, "Esc or tap to quit");
        let mut picture = Software794x550Renderer::new();
        renderer.render_to_software(&mut picture);
        Self {
            title,
            picture,
            ticks: 0,
            elapsed_ms: 0.0,
            quit: false,
        }
    }

    /// Says which files the edition that `library` starts with needs, and that they are not there.
    pub fn missing_assets(library: &Library) -> Self {
        let (own, edition) = (library.own(), library.start());
        let dir = std::path::absolute(own).unwrap_or_else(|_| own.to_path_buf());
        let mut listed = Edition::ALL.to_vec();
        listed.retain(|edition| library.has(&ShareSet::Edition(edition.as_str().into())));
        let lines = missing_assets_lines(&dir, edition, &listed);
        eprintln!("[lf2-desktop] {}", lines.join("\n"));
        let title = format!("LF2 · game files not found in {}", dir.display());
        Self::new(title, &lines)
    }
}

/// `listed` are the editions that are there, as far as their manifests say.
fn missing_assets_lines(dir: &Path, edition: Edition, listed: &[Edition]) -> Vec<String> {
    let name = edition.as_str();
    let mut lines = vec![
        "GAME FILES NOT FOUND".to_string(),
        String::new(),
        "Looked in this folder:".to_string(),
        format!("  {}", dir.display()),
        String::new(),
    ];
    if listed.contains(&edition) {
        lines.push(format!(
            "It has manifests/{name}.json, but the files listed there are missing from cas/."
        ));
        lines.push("Make both again:  python tools/build_assets.py".to_string());
    } else {
        lines.push(format!("Edition {name} needs one of these in it:"));
        lines.push(format!(
            "  manifests/{name}.json and cas/     made by  python tools/build_assets.py"
        ));
        lines.push("  data/data.txt, sprite/ and bg/   the files of the game itself".to_string());
    }
    lines.push(String::new());
    lines.push("Put them there, or name their folder:  lf2-desktop --assets <folder>".to_string());
    let others: Vec<_> = listed
        .iter()
        .filter(|&&other| other != edition)
        .map(|other| format!("--edition {}", other.as_str()))
        .collect();
    if !others.is_empty() {
        lines.push(format!("Other editions are there:  {}", others.join(", ")));
    }
    lines
}

/// Breaks `line` into pieces of [`LINE_CHARS`] ASCII characters.
fn wrap_ascii(line: &str) -> Vec<String> {
    let ascii = |c: char| if c.is_ascii_graphic() { c } else { '?' };
    let chars: Vec<char> = line
        .chars()
        .map(|c| if c == ' ' { c } else { ascii(c) })
        .collect();
    if chars.is_empty() {
        return vec![String::new()];
    }
    let pieces = chars.chunks(LINE_CHARS);
    pieces.map(|piece| piece.iter().collect()).collect()
}

impl DesktopEngineHost for NoticeHost {
    fn on_key(&mut self, vk: u8, down: bool) {
        self.quit |= down && vk == VirtualKey::Escape.as_u8();
    }

    fn on_mouse(&mut self, _x: i32, _y: i32, _buttons: u32) {}

    fn on_finger(&mut self, _finger: u64, phase: TouchPhase, _x: f32, _y: f32) {
        self.quit |= phase == TouchPhase::Up;
    }

    fn tick(&mut self, dt_ms: f64) -> bool {
        self.elapsed_ms += dt_ms;
        if self.elapsed_ms >= STEP_MS {
            self.elapsed_ms = 0.0;
            self.ticks += 1;
        }
        !self.quit
    }

    fn ms_until_next_step(&self) -> f64 {
        STEP_MS - self.elapsed_ms
    }

    fn frame_serial(&self) -> u32 {
        // `--frames N` counts pictures, so there have to be some.
        self.ticks
    }

    fn rgba_framebuffer(&mut self) -> &[u8] {
        self.picture.as_rgba_bytes()
    }

    fn mix_audio(&mut self, out_stereo_f32: &mut [f32]) {
        out_stereo_f32.fill(0.0);
    }

    fn take_bgm_command(&mut self) -> Option<BgmCommand> {
        None
    }

    fn on_files_changed(&mut self, _paths: &[PathBuf]) {}

    fn window_title(&self) -> &str {
        &self.title
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::FB_BYTE_LEN;

    #[test]
    fn missing_files_are_named_with_their_place() {
        let dir = Path::new("some-folder");
        let text = missing_assets_lines(dir, Edition::Kate2, &[]).join("\n");
        assert!(text.contains("some-folder"));
        assert!(text.contains("manifests/ver2.json and cas/"));
        assert!(text.contains("data/data.txt"));
        assert!(!text.contains("Other editions"));

        let listed = [Edition::Kate2, Edition::Ntsd];
        let text = missing_assets_lines(dir, Edition::Kate2, &listed).join("\n");
        assert!(text.contains("missing from cas/"));
        assert!(text.contains("Other editions are there:  --edition ntsd"));
        assert!(!text.contains("--edition ver2"));
    }

    #[test]
    fn long_lines_are_broken_and_other_scripts_do_not_garble_them() {
        assert_eq!(wrap_ascii(""), [""]);
        assert_eq!(wrap_ascii("D:\\游戏\\lf2"), ["D:\\??\\lf2"]);
        let pieces = wrap_ascii(&"x".repeat(LINE_CHARS + 1));
        assert_eq!(pieces, ["x".repeat(LINE_CHARS), "x".to_string()]);
    }

    #[test]
    fn the_text_is_drawn_and_escape_quits() {
        let mut host = NoticeHost::new("title".into(), &["HEADING".into()]);
        let picture = host.rgba_framebuffer();
        assert_eq!(picture.len(), FB_BYTE_LEN);
        let heading = [255, 220, 120, 255];
        assert!(picture.chunks_exact(4).any(|px| px == heading));

        assert!(host.tick(STEP_MS));
        assert_eq!(host.frame_serial(), 1);
        host.on_key(VirtualKey::Escape.as_u8(), true);
        assert!(!host.tick(1.0));
    }

    #[test]
    fn a_finger_quits_when_it_leaves_the_text() {
        let mut host = NoticeHost::new("title".into(), &["HEADING".into()]);
        for phase in [TouchPhase::Down, TouchPhase::Move, TouchPhase::Cancel] {
            host.on_finger(1, phase, 5.0, 5.0);
            assert!(host.tick(1.0), "{phase:?}");
        }
        host.on_finger(1, TouchPhase::Up, 5.0, 5.0);
        assert!(!host.tick(1.0));
    }
}
