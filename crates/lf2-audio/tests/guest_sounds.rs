//! With guests there are more item sounds than one edition can have. Each keeps its own number and
//! path, and none is taken for a sound of the battle or of the menus.

use lf2_audio::{
    build_pcm_wav, get_fixed_sound_path, is_kate_music_track_path, ui_sound_id, AudioMixer,
    PcmSample, UiSoundId, FIXED_SOUND_BASE, TARGET_SAMPLE_RATE,
};
use lf2_core::{Edition, MemoryVfs, MAX_SOUND_SLOTS};
use lf2_data::guest_path;

const SLOTS: u32 = MAX_SOUND_SLOTS as u32;
/// The host fills its slots, and so do two guests.
const LAST: u32 = 3 * SLOTS - 1;
/// In the middle of the screen both ears hear everything.
const MIDDLE: i32 = 400;

fn path(id: u32) -> String {
    let own = format!("data/{:03}.wav", id % SLOTS);
    match id / SLOTS {
        0 => own,
        1 => guest_path(Edition::Ntsd, &own),
        _ => guest_path(Edition::Kate3, &own),
    }
}

/// A sound that is heard as `level`.
fn wav(level: i16) -> Vec<u8> {
    let pcm = level.to_le_bytes().repeat(4096);
    build_pcm_wav(1, TARGET_SAMPLE_RATE, 16, 16, &pcm, &[])
}

fn mixer() -> AudioMixer {
    let mut mixer = AudioMixer::new();
    mixer.set_sound_paths((0..=LAST).map(path).collect());
    mixer
}

fn level(mixer: &mut AudioMixer) -> f32 {
    let mut out = [0.0; 64];
    mixer.mix_f32(&mut out);
    (out[0] * 32768.0).round()
}

#[test]
fn every_sound_of_a_guest_is_heard() {
    // The numbers that the sounds of the battle and of the menus had before are among them.
    for id in [1, SLOTS - 1, SLOTS, 600, 617, 700, 704, 2 * SLOTS, LAST] {
        let mut vfs = MemoryVfs::new();
        vfs.write_file(&path(id), wav(1000));
        let mut mixer = mixer();
        mixer.queue_item_sound_at(MIDDLE, 0, id as i32);
        mixer.flush_queued_sounds(Some(&vfs));
        assert_eq!(mixer.item_play_count(id as i32), 1);
        assert_eq!(mixer.played_items().collect::<Vec<_>>(), [id]);
        assert_eq!(level(&mut mixer), 1000.0, "{}", path(id));
    }
}

#[test]
fn a_guest_a_battle_and_a_menu_sound_are_three() {
    let mut vfs = MemoryVfs::new();
    vfs.write_file(&path(600), wav(1000));
    vfs.write_file(get_fixed_sound_path(0).unwrap(), wav(200));
    let mut mixer = mixer();
    let menu = PcmSample::new(TARGET_SAMPLE_RATE, 1, vec![30; 4096]);
    mixer.insert_sample(ui_sound_id(UiSoundId::Join), menu);

    mixer.queue_item_sound_at(MIDDLE, 0, 600);
    mixer.queue_fixed_sound_at(MIDDLE, 0, 0);
    mixer.play_ui_sound(UiSoundId::Join);
    mixer.flush_queued_sounds(Some(&vfs));
    assert_eq!(mixer.active_channel_count(), 3);
    assert_eq!(level(&mut mixer), 1230.0);

    // The next edition brings its own sounds, only those of the files go.
    mixer.clear_item_sounds();
    assert_eq!(level(&mut mixer), 230.0);
    assert_eq!(mixer.played_items().count(), 0);
    assert!(!mixer.has_sample(600) && mixer.has_sample(FIXED_SOUND_BASE));
}

#[test]
fn a_sound_without_a_slot_stays_silent() {
    let mut vfs = MemoryVfs::new();
    for id in [SLOTS - 1, SLOTS] {
        vfs.write_file(&format!("data/{id}.wav"), wav(1000));
    }
    let heard = |id: u32| {
        // Nobody has said what the paths are.
        let mut mixer = AudioMixer::new();
        mixer.queue_item_sound_at(MIDDLE, 0, id as i32);
        mixer.flush_queued_sounds(Some(&vfs));
        level(&mut mixer)
    };
    assert_eq!(heard(SLOTS - 1), 1000.0);
    assert_eq!(heard(SLOTS), 0.0);
    for nothing in [-1, FIXED_SOUND_BASE as i32, i32::MAX] {
        let mut mixer = mixer();
        mixer.queue_item_sound_at(MIDDLE, 0, nothing);
        mixer.flush_queued_sounds(Some(&vfs));
        assert_eq!(mixer.item_play_count(nothing), 0);
        assert_eq!(mixer.active_channel_count(), 0);
    }
}

#[test]
fn the_music_of_a_guest_is_music() {
    let track = guest_path(Edition::Kate3, "data/m_stage.wav");
    assert!(is_kate_music_track_path(&track));
    assert!(is_kate_music_track_path(&track.to_uppercase()));
    for sound in ["data/m_join.wav", "data/m_none.wav", "data/001.wav"] {
        let sound = guest_path(Edition::Kate3, sound);
        assert!(!is_kate_music_track_path(&sound), "{sound}");
    }

    let mut mixer = mixer();
    mixer.register_sound_path(LAST, &track);
    assert!(mixer.is_kate_music_track_id(LAST));
    mixer.set_sound_paths(vec![String::new(), track]);
    assert!(mixer.is_kate_music_track_id(1) && !mixer.is_kate_music_track_id(LAST));
}

#[test]
fn a_stream_that_ends_asks_for_the_sound_of_the_guest() {
    let mut mixer = mixer();
    mixer.begin_stream();
    for id in [600, FIXED_SOUND_BASE, ui_sound_id(UiSoundId::Join)] {
        let sample = PcmSample::new(TARGET_SAMPLE_RATE, 1, vec![1000; 4096]);
        mixer.insert_sample(id, sample);
        mixer.take_sample(id);
    }
    mixer.play_sound(600, false, 128, 100, 100).unwrap();
    let again = [
        (600, path(600)),
        (FIXED_SOUND_BASE, "data/001.wav".into()),
        (ui_sound_id(UiSoundId::Join), "data/m_join.wav".into()),
    ];
    assert_eq!(mixer.end_stream(), again);
}
