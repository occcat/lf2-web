//! Host-facing controls for running the sound-effect mixer on the audio thread
//! (`lf2_audio::stream`). The engine keeps emitting sounds through `self.audio` either way.

use crate::engine::Lf2App;
use lf2_audio::AudioCommand;

impl Lf2App {
    /// Starts streaming voice commands to an audio-thread mixer, taking over from local mixing at
    /// the exact frame where [`Lf2App::mix_audio_f32`] stopped.
    pub fn audio_stream_begin(&mut self) {
        self.audio_stream_end();
        self.audio.begin_stream();
    }

    /// Returns to local mixing. Voices keep their position; samples whose PCM had been handed to
    /// the audio thread are decoded again from the VFS.
    pub fn audio_stream_end(&mut self) {
        for (sound_id, path) in self.audio.end_stream() {
            self.audio.load_sound_from_vfs(&self.vfs, sound_id, &path);
        }
    }

    pub fn audio_stream_commands(&mut self) -> Vec<AudioCommand> {
        self.audio.take_stream_commands(self.online.catching_up)
    }

    /// Encoded commands recorded since the last call (`lf2_audio::COMMAND_WORDS` words each).
    pub fn audio_stream_words(&mut self) -> &[i32] {
        self.audio.drain_stream_words(self.online.catching_up)
    }
}
