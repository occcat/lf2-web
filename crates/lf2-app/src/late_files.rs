//! Files that arrive in the VFS while the game is running.
//!
//! A host may start an edition with its `.dat` and `.txt` files alone and add the pictures and
//! sounds later, by writing them into [`Lf2App::vfs`] and nothing else. Until then a picture is
//! left out and a sound stays silent. Neither is remembered as a failure:
//!
//! * Pictures are looked up again whenever the VFS changed, see
//!   [`TextureCache`](lf2_render::TextureCache).
//! * Sounds of objects are looked up every time they are played.
//! * The sounds of the menus and the fixed ones of battles are decoded ahead of use, and so they
//!   are as soon as their files are there.
//! * A music track that should be playing already begins when its file arrives.

use crate::engine::Lf2App;
use lf2_audio::AudioMixer;

/// What the running edition still lacks.
pub(crate) struct LateFiles {
    /// Sounds of the menus and fixed battle sounds without a usable file so far.
    sounds: Vec<(u32, &'static str)>,
    /// The state of the VFS they were last looked for in.
    searched: Option<u64>,
    /// The state of the VFS in the last frame.
    noticed: Option<u64>,
}

impl Default for LateFiles {
    fn default() -> Self {
        Self {
            sounds: AudioMixer::standing_sounds().collect(),
            searched: None,
            noticed: None,
        }
    }
}

impl Lf2App {
    /// Decodes the sounds of the menus and the fixed ones of battles, as far as their files are
    /// there. Costs nothing if no file was written since the last call.
    pub fn ensure_ui_sounds_loaded(&mut self) {
        let revision = Some(self.vfs.revision());
        if std::mem::replace(&mut self.late_files.searched, revision) == revision {
            return;
        }
        let (audio, vfs) = (&mut self.audio, &self.vfs);
        let missing = &mut self.late_files.sounds;
        missing.retain(|&(id, path)| !audio.load_sound_from_vfs(vfs, id, path));
    }

    /// Decodes them all again, for example into a new mixer.
    pub fn reload_ui_sounds(&mut self) {
        self.late_files = LateFiles::default();
        self.ensure_ui_sounds_loaded();
    }

    /// Takes up what was written into the VFS since the last frame.
    pub(crate) fn notice_late_files(&mut self) {
        let revision = Some(self.vfs.revision());
        if self.db.is_none()
            || std::mem::replace(&mut self.late_files.noticed, revision) == revision
        {
            return;
        }
        self.ensure_ui_sounds_loaded();
        self.audio.start_waiting_track(&self.vfs);
        self.take_up_late_assets();
        self.request_redraw();
    }
}
