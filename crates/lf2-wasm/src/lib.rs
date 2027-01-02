//! LF2 Pure-Rust WebAssembly Host Bridge & Headless QA Harness.
//!
//! All simulation, rendering, audio mixing, menu routing, online room sync, VFS, and QA logic
//! lives in `#![forbid(unsafe_code)]` crates (`lf2-core`, `lf2-data`, `lf2-gameplay`,
//! `lf2-render`, `lf2-audio`, `lf2-app`, and `qa_harness`). `unsafe` is strictly isolated
//! to the thin `extern "C"` C-ABI pointer boundary matching `web/lf2_loader.js` and
//! `tools/build_engine.py` (`#42`).

#[cfg(any(test, feature = "qa"))]
#[forbid(unsafe_code)]
pub mod qa_audit;
#[forbid(unsafe_code)]
pub mod qa_harness;

pub use lf2_app::battle_render::{
    self, compute_world_visible_opponents, object_to_render_view, render_battle_world,
    BattleRenderConfig,
};
pub use lf2_app::{HostCallbackEvent, Lf2App};
use lf2_app::{RoomOutcome, RoomSetup, TouchPhase, TouchSettings};
use lf2_audio::{AudioCommand, RealtimeMixer, SampleFormat, STREAM_ABI_VERSION};
pub use lf2_core::Edition;
use lf2_net::DATAGRAM_BYTES;
use lf2_render::compose::{COMPOSE_ABI, COMPOSE_GLSL, QUADS_PER_ROW, WORDS_PER_ROW};
use lf2_stream::StreamError;
pub use qa_harness::{json_escape, QaHost, QaSkillArgs, QaStageRun};

use std::alloc::{alloc, dealloc, Layout};
use std::cell::{Cell, RefCell};
use std::ffi::c_char;
#[cfg(feature = "qa")]
use std::ffi::CStr;
use std::ptr;

// =============================================================================
// Wasm `env` JS Imports (provided by web/lf2_loader.js & target/qa/qa.cjs)
// =============================================================================

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "env")]
extern "C" {
    fn js_bgm_play(ptr: *const u8, len: usize, vol: i32, loop_: i32);
    fn js_bgm_stop();
    fn js_bgm_pause(paused: i32);
    fn js_bgm_volume(vol: i32);
    fn js_show_kate_modal();
    fn js_open_online();
    fn js_toggle_fullscreen();
    /// Returns 0 if the page cannot keep the text.
    fn js_controls_saved(edition_idx: i32, ptr: *const u8, len: usize) -> i32;
}

fn dispatch_host_events(host: &mut QaHost) {
    let events = host.app.drain_host_events();
    #[cfg(target_arch = "wasm32")]
    for ev in events {
        match ev {
            HostCallbackEvent::BgmPlay {
                wma_path,
                volume,
                looping,
                ..
            } => unsafe {
                js_bgm_play(
                    wma_path.as_ptr(),
                    wma_path.len(),
                    volume,
                    i32::from(looping),
                );
            },
            HostCallbackEvent::BgmStop => unsafe { js_bgm_stop() },
            HostCallbackEvent::BgmPause(p) => unsafe { js_bgm_pause(i32::from(p)) },
            HostCallbackEvent::BgmVolume(v) => unsafe { js_bgm_volume(v) },
            HostCallbackEvent::ShowKateModal => unsafe { js_show_kate_modal() },
            HostCallbackEvent::OpenOnline => unsafe { js_open_online() },
            HostCallbackEvent::ToggleFullscreen => unsafe { js_toggle_fullscreen() },
            HostCallbackEvent::ControlsSaved { edition, text } => {
                let kept =
                    unsafe { js_controls_saved(edition.as_index(), text.as_ptr(), text.len()) };
                if kept == 0 {
                    host.app.controls_not_kept();
                }
            }
            // The menu only offers these outside the browser.
            HostCallbackEvent::NetHost { .. }
            | HostCallbackEvent::NetConnect { .. }
            | HostCallbackEvent::NetCancel
            | HostCallbackEvent::Room(_) => {}
            HostCallbackEvent::QuitRequested => {}
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = events;
}

thread_local! {
    static QA_HOST: RefCell<QaHost> = RefCell::new(QaHost::new());
}

fn with_host<R>(f: impl FnOnce(&mut QaHost) -> R) -> R {
    QA_HOST.with(|cell| {
        let mut guard = cell.borrow_mut();
        let ret = f(&mut guard);
        dispatch_host_events(&mut guard);
        ret
    })
}

unsafe fn bytes_from_raw<'a>(ptr: *const u8, len: usize) -> Option<&'a [u8]> {
    if len == 0 {
        return Some(&[]);
    }
    if ptr.is_null() {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(ptr, len) })
}

unsafe fn str_from_raw<'a>(ptr: *const u8, len: usize) -> Option<&'a str> {
    let bytes = unsafe { bytes_from_raw(ptr, len)? };
    std::str::from_utf8(bytes).ok()
}

#[cfg(feature = "qa")]
unsafe fn str_from_cstr<'a>(ptr: *const c_char) -> &'a str {
    if ptr.is_null() {
        return "";
    }
    unsafe { CStr::from_ptr(ptr) }.to_str().unwrap_or("")
}

// =============================================================================
// 7 VFS ABI Exports (Contract #42: web/lf2_loader.js & tools/build_engine.py)
// =============================================================================

#[no_mangle]
pub extern "C" fn lf2_vfs_alloc(size: usize) -> *mut u8 {
    if size == 0 {
        return ptr::null_mut();
    }
    let Ok(layout) = Layout::from_size_align(size, 1) else {
        return ptr::null_mut();
    };
    // SAFETY: `size > 0` and alignment is 1.
    unsafe { alloc(layout) }
}

/// # Safety
/// `ptr` must have been allocated by `lf2_vfs_alloc(size)` with the exact same `size`.
#[no_mangle]
pub unsafe extern "C" fn lf2_vfs_free(ptr: *mut u8, size: usize) {
    if ptr.is_null() || size == 0 {
        return;
    }
    if let Ok(layout) = Layout::from_size_align(size, 1) {
        unsafe { dealloc(ptr, layout) };
    }
}

/// # Safety
/// `path_ptr` must point to `path_len` valid UTF-8 bytes.
#[no_mangle]
pub unsafe extern "C" fn lf2_vfs_mkdir(path_ptr: *const u8, path_len: usize) -> i32 {
    let Some(path) = (unsafe { str_from_raw(path_ptr, path_len) }) else {
        return -22; // EINVAL
    };
    with_host(|host| {
        if host.vfs.dir_exists(path) {
            return -17; // EEXIST
        }
        host.vfs.mkdir(path);
        0
    })
}

/// # Safety
/// `path_ptr` (`path_len`) and `data_ptr` (`data_len`) must point to valid memory slices.
#[no_mangle]
pub unsafe extern "C" fn lf2_vfs_write(
    path_ptr: *const u8,
    path_len: usize,
    data_ptr: *const u8,
    data_len: usize,
) -> i32 {
    let Some(path) = (unsafe { str_from_raw(path_ptr, path_len) }) else {
        return -22;
    };
    let Some(data) = (unsafe { bytes_from_raw(data_ptr, data_len) }) else {
        return -22;
    };
    with_host(|host| {
        host.vfs.write_file(path, data.to_vec());
        0
    })
}

/// # Safety
/// `path_ptr` must point to `path_len` valid UTF-8 bytes.
#[no_mangle]
pub unsafe extern "C" fn lf2_vfs_read_len(path_ptr: *const u8, path_len: usize) -> i32 {
    let Some(path) = (unsafe { str_from_raw(path_ptr, path_len) }) else {
        return -2;
    };
    with_host(|host| {
        host.vfs
            .read_file(path)
            .map(|b| b.len() as i32)
            .unwrap_or(-2)
    })
}

/// # Safety
/// `path_ptr` must point to `path_len` valid UTF-8 bytes.
/// Returned pointer remains valid until the next `lf2_vfs_read_ptr` call.
#[no_mangle]
pub unsafe extern "C" fn lf2_vfs_read_ptr(path_ptr: *const u8, path_len: usize) -> *const u8 {
    let Some(path) = (unsafe { str_from_raw(path_ptr, path_len) }) else {
        return ptr::null();
    };
    with_host(|host| {
        let Some(bytes) = host.vfs.read_file(path) else {
            return ptr::null();
        };
        let copy = bytes.to_vec();
        host.vfs_read_scratch = copy;
        host.vfs_read_scratch.as_ptr()
    })
}

/// # Safety
/// `path_ptr` must point to `path_len` valid UTF-8 bytes.
#[no_mangle]
pub unsafe extern "C" fn lf2_vfs_unlink(path_ptr: *const u8, path_len: usize) -> i32 {
    let Some(path) = (unsafe { str_from_raw(path_ptr, path_len) }) else {
        return -2;
    };
    with_host(|host| if host.vfs.unlink(path) { 0 } else { -2 })
}

// =============================================================================
// Main Loop, Software Framebuffer & Audio Mixer Exports
// =============================================================================

#[cfg(target_arch = "wasm32")]
#[no_mangle]
pub extern "C" fn main(_argc: i32, _argv: i32) -> i32 {
    with_host(|host| host.app.startup())
}

#[no_mangle]
pub extern "C" fn lf2_web_main(_argc: i32, _argv: i32) -> i32 {
    with_host(|host| host.app.startup())
}

#[no_mangle]
pub extern "C" fn lf2_frame_tick(now_ms: f64) {
    with_host(|host| host.app.frame_tick(now_ms));
}

/// Changes whenever `lf2_frame_rgba_ptr` holds a newly drawn picture. Hosts skip presenting while
/// it stays the same; loaders built before this export simply present every frame.
#[no_mangle]
pub extern "C" fn lf2_frame_serial() -> u32 {
    with_host(|host| host.app.frame_serial())
}

#[no_mangle]
pub extern "C" fn lf2_frame_rgba_ptr() -> *const u8 {
    with_host(|host| host.app.software_picture().as_rgba_bytes().as_ptr())
}

// =============================================================================
// GPU Drawing Exports (`lf2_app::gpu`, driven by web/lf2_loader.js)
//
// The functions that return lists of words keep them valid until the next call.
// =============================================================================

/// Layout version of everything below. The loader leaves the GPU path alone if it does not match.
#[no_mangle]
pub extern "C" fn lf2_gpu_abi() -> u32 {
    COMPOSE_ABI
}

/// Fragment shader (GLSL ES 3.00, NUL-terminated) that draws a picture from the data below.
#[no_mangle]
pub extern "C" fn lf2_gpu_shader() -> *const c_char {
    COMPOSE_GLSL.as_ptr().cast()
}

/// Starts with an empty atlas, or returns to the software rasterizer.
#[no_mangle]
pub extern "C" fn lf2_gpu_set_enabled(enabled: i32) {
    with_host(|host| host.app.set_gpu_drawing(enabled != 0));
}

/// Makes the functions below hand out a test picture and returns the RGBA8 pixels it must have.
/// `lf2_gpu_set_enabled` ends the test.
#[no_mangle]
pub extern "C" fn lf2_gpu_self_test() -> *const u8 {
    with_host(|host| host.app.begin_gpu_self_test().as_ptr())
}

/// `[quads, rows of quads, words, rows of words]` of the current picture. Null if this one has to
/// be shown from `lf2_frame_rgba_ptr`.
#[no_mangle]
pub extern "C" fn lf2_gpu_picture() -> *const u32 {
    with_host(|host| {
        let Some(picture) = host.app.gpu_picture() else {
            return std::ptr::null();
        };
        let (quads, words) = (picture.quads(), picture.words());
        gpu_reply([
            quads.as_ptr() as usize as u32,
            (quads.len() / QUADS_PER_ROW) as u32,
            words.as_ptr() as usize as u32,
            (words.len() / WORDS_PER_ROW) as u32,
            0,
            0,
        ])
    })
}

/// `[layer, x, y, width, height, texels]` to copy into the atlas before drawing the picture. Null
/// when there is nothing left.
#[no_mangle]
pub extern "C" fn lf2_gpu_next_page() -> *const u32 {
    with_host(|host| match host.app.next_gpu_page() {
        Some(page) => {
            let texels = page.texels.as_ptr() as usize as u32;
            gpu_reply([page.layer, page.x, page.y, page.w, page.h, texels])
        }
        None => std::ptr::null(),
    })
}

/// Atlas usage of the last picture and, if it was not drawn by the GPU, the reason.
#[no_mangle]
pub extern "C" fn lf2_gpu_status_json() -> *const c_char {
    with_host(|host| {
        let stats = host.app.gpu_stats().unwrap_or_default();
        let json = format!(
            "{{\"problem\":\"{}\",\"quads\":{},\"pages\":{},\"capacity\":{},\"pagesInFrame\":{},\"evicted\":{}}}",
            host.app.gpu_problem().unwrap_or(""),
            stats.quads,
            stats.pages,
            stats.capacity,
            stats.pages_in_frame,
            stats.evicted,
        );
        host.app.store_cstr(&json).as_ptr().cast::<c_char>()
    })
}

fn gpu_reply(words: [u32; 6]) -> *const u32 {
    thread_local! {
        static REPLY: Cell<[u32; 6]> = const { Cell::new([0; 6]) };
    }
    REPLY.with(|reply| {
        reply.set(words);
        reply.as_ptr().cast_const().cast()
    })
}

#[no_mangle]
pub extern "C" fn lf2_audio_mix_f32(frames: i32) -> i32 {
    if frames <= 0 {
        return 0;
    }
    with_host(|host| (host.app.mix_audio_f32(frames as usize).len() / 2) as i32)
}

#[no_mangle]
pub extern "C" fn lf2_audio_buf_ptr() -> *const f32 {
    with_host(|host| host.app.audio_mix_buf.as_ptr())
}

// =============================================================================
// Audio-Thread Mixer Exports (`lf2_audio::stream`, driven by web/lf2_loader.js)
//
// The same binary is instantiated twice. The page instance records voice commands through
// `lf2_audio_stream_*`; the instance inside the AudioWorklet replays them through
// `lf2_audio_rt_*` and never creates `QA_HOST`.
// =============================================================================

/// Command layout version. The loader keeps mixing on the main thread when it does not match.
#[no_mangle]
pub extern "C" fn lf2_audio_stream_abi() -> i32 {
    STREAM_ABI_VERSION
}

#[no_mangle]
pub extern "C" fn lf2_audio_stream_begin() {
    with_host(|host| host.app.audio_stream_begin());
}

#[no_mangle]
pub extern "C" fn lf2_audio_stream_end() {
    with_host(|host| host.app.audio_stream_end());
}

/// Encodes the pending commands and returns the number of `i32` words at `lf2_audio_stream_ptr`.
#[no_mangle]
pub extern "C" fn lf2_audio_stream_drain() -> i32 {
    with_host(|host| {
        let words = host.app.audio_stream_words();
        STREAM_WORDS_PTR.set(words.as_ptr());
        words.len() as i32
    })
}

#[no_mangle]
pub extern "C" fn lf2_audio_stream_ptr() -> *const i32 {
    STREAM_WORDS_PTR.get()
}

/// Number of `i16` values still held here for `sound_id`, or 0 if its PCM was already handed over.
#[no_mangle]
pub extern "C" fn lf2_audio_stream_sample_len(sound_id: u32) -> i32 {
    with_host(|host| {
        host.app
            .audio
            .pending_sample(sound_id)
            .map_or(0, <[i16]>::len) as i32
    })
}

#[no_mangle]
pub extern "C" fn lf2_audio_stream_sample_ptr(sound_id: u32) -> *const i16 {
    with_host(|host| {
        host.app
            .audio
            .pending_sample(sound_id)
            .map_or(ptr::null(), <[i16]>::as_ptr)
    })
}

/// Frees the PCM of `sound_id` after the loader has copied it out.
#[no_mangle]
pub extern "C" fn lf2_audio_stream_sample_release(sound_id: u32) {
    with_host(|host| host.app.audio.take_sample(sound_id));
}

/// Tells the page instance how many frames the audio thread has played since the last call.
#[no_mangle]
pub extern "C" fn lf2_audio_stream_advance(frames: i32) {
    with_host(|host| host.app.audio.advance_stream(frames.max(0) as usize));
}

/// Moves voices forward while no audio device consumes them, so they do not pile up.
#[no_mangle]
pub extern "C" fn lf2_audio_skip(frames: i32) {
    with_host(|host| host.app.audio.advance_voices(frames.max(0) as usize));
}

/// PCM handed to `lf2_audio_rt_sample_append` in one call, in `i16` values.
const RT_SCRATCH_SAMPLES: usize = 64 * 1024;

struct RealtimeState {
    mixer: RealtimeMixer,
    pcm_in: Vec<i16>,
    out: Vec<f32>,
}

thread_local! {
    static STREAM_WORDS_PTR: Cell<*const i32> = const { Cell::new(ptr::null()) };
    static REALTIME: RefCell<RealtimeState> = RefCell::new(RealtimeState {
        mixer: RealtimeMixer::new(),
        pcm_in: vec![0; RT_SCRATCH_SAMPLES],
        out: vec![0.0; 256],
    });
}

fn with_realtime<R>(f: impl FnOnce(&mut RealtimeState) -> R) -> R {
    REALTIME.with(|cell| f(&mut cell.borrow_mut()))
}

/// Applies one encoded command recorded `late_ms` milliseconds ago. Returns 0 if it is unknown.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn lf2_audio_rt_command(
    op: i32,
    a: i32,
    b: i32,
    c: i32,
    d: i32,
    e: i32,
    f: i32,
    g: i32,
    late_ms: u32,
) -> i32 {
    let Some(command) = AudioCommand::decode([op, a, b, c, d, e, f, g]) else {
        return 0;
    };
    with_realtime(|rt| rt.mixer.apply(command, late_ms));
    1
}

/// Starts receiving a sample of `values` `i16` values. Returns 1 if a voice is playing it right now.
#[no_mangle]
pub extern "C" fn lf2_audio_rt_sample_begin(
    sound_id: u32,
    rate: u32,
    channels: u32,
    values: u32,
) -> i32 {
    let format = SampleFormat {
        rate,
        channels: channels as u16,
        values: values as usize,
    };
    with_realtime(|rt| i32::from(rt.mixer.begin_sample(sound_id, format)))
}

#[no_mangle]
pub extern "C" fn lf2_audio_rt_scratch_ptr() -> *mut i16 {
    with_realtime(|rt| rt.pcm_in.as_mut_ptr())
}

#[no_mangle]
pub extern "C" fn lf2_audio_rt_scratch_len() -> i32 {
    RT_SCRATCH_SAMPLES as i32
}

/// Appends the first `count` values of the scratch buffer to `sound_id`.
#[no_mangle]
pub extern "C" fn lf2_audio_rt_sample_append(sound_id: u32, count: u32) -> i32 {
    with_realtime(|rt| {
        let count = (count as usize).min(rt.pcm_in.len());
        i32::from(rt.mixer.append_sample(sound_id, &rt.pcm_in[..count]))
    })
}

/// Renders `frames` interleaved stereo frames and returns a pointer to them.
#[no_mangle]
pub extern "C" fn lf2_audio_rt_render(frames: u32) -> *const f32 {
    with_realtime(|rt| {
        let len = (frames as usize).min(8192) * 2;
        if rt.out.len() < len {
            rt.out.resize(len, 0.0);
        }
        rt.mixer.render(&mut rt.out[..len]);
        rt.out.as_ptr()
    })
}

#[no_mangle]
pub extern "C" fn lf2_audio_rt_active() -> u32 {
    with_realtime(|rt| rt.mixer.active_channel_count())
}

#[no_mangle]
pub extern "C" fn lf2_audio_rt_late_dropped() -> u32 {
    with_realtime(|rt| rt.mixer.late_dropped())
}

// =============================================================================
// All 25 Web Bridge Exports (`WEB_EXPORTS` in web/lf2_loader.js)
// =============================================================================

#[no_mangle]
pub extern "C" fn lf2_web_unlock_lf2net() {
    with_host(|host| host.app.unlock_lf2net());
}

#[no_mangle]
pub extern "C" fn lf2_web_toggle_hitbox_debug() {
    with_host(|host| {
        host.app.toggle_hitbox_debug();
    });
}

#[no_mangle]
pub extern "C" fn lf2_web_set_sprite_smoothing(enabled: i32) {
    with_host(|host| host.app.set_sprite_smoothing(enabled != 0));
}

#[no_mangle]
pub extern "C" fn lf2_web_set_ground_blend(enabled: i32) {
    with_host(|host| host.app.set_ground_blend(enabled != 0));
}

#[no_mangle]
pub extern "C" fn lf2_web_set_clean_bgm(enabled: i32) {
    with_host(|host| host.app.set_clean_bgm(enabled != 0));
}

#[no_mangle]
pub extern "C" fn lf2_web_set_edition_index(idx: i32) {
    with_host(|host| host.app.set_edition_index(idx));
}

/// Names the editions whose fighters play along from the next loading of an edition on, in
/// `editions_ptr` with commas between them. Without any (`editions_len` 0) nobody does. Returns how
/// many there are. Their files have to be under `guest/<edition>/` when the edition is loaded.
///
/// # Safety
/// `editions_ptr` must point to `editions_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn lf2_web_set_guests(editions_ptr: *const u8, editions_len: usize) -> i32 {
    let editions = unsafe { str_from_raw(editions_ptr, editions_len) }.unwrap_or_default();
    with_host(|host| host.app.set_guests(editions) as i32)
}

/// Says whether the files of the edition came from other players: nonzero if so. Call it before every
/// loading of an edition, with 0 for the page's own ones. Stages can then only be played in an online
/// room, and the state says `"borrowed":true`. Ignored during a match of a room.
#[no_mangle]
pub extern "C" fn lf2_web_set_borrowed(borrowed: i32) {
    with_host(|host| host.app.set_borrowed(borrowed != 0));
}

/// Whether the engine can open a file that came from somebody else. `size` is how long the content
/// is according to the manifest. The page compares the SHA-256 first, and keeps nothing else.
///
/// - 0: it can.
/// - 1: the content cannot be unpacked, is too long, or has another length than `size`.
/// - 2: the content is packed once more.
/// - 3: the picture is too big, cut off, or in a format that packing does not write.
/// - 4: nothing may be handed over under this path.
///
/// # Safety
/// `path_ptr` must point to `path_len` readable bytes, and `ptr` to `len`.
#[no_mangle]
pub unsafe extern "C" fn lf2_web_check_file(
    path_ptr: *const u8,
    path_len: usize,
    ptr: *const u8,
    len: usize,
    size: usize,
) -> i32 {
    let path = unsafe { str_from_raw(path_ptr, path_len) }.unwrap_or_default();
    let bytes = unsafe { bytes_from_raw(ptr, len) }.unwrap_or_default();
    match lf2_stream::check_file(path, bytes, size) {
        Ok(()) => 0,
        Err(StreamError::NestedCompression(_)) => 2,
        Err(StreamError::UnusablePicture(_)) => 3,
        Err(StreamError::InvalidPath(_)) => 4,
        Err(_) => 1,
    }
}

/// The SHA-256 of `len` bytes, in lowercase hex. Pages that were opened over plain HTTP from another
/// computer need it: browsers keep their own functions for that from them.
///
/// # Safety
/// `ptr` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn lf2_web_sha256(ptr: *const u8, len: usize) -> *const c_char {
    let bytes = unsafe { bytes_from_raw(ptr, len) }.unwrap_or_default();
    let text = lf2_stream::sha256_hex(bytes);
    with_host(|host| host.app.store_cstr(&text).as_ptr().cast::<c_char>())
}

#[no_mangle]
pub extern "C" fn lf2_web_reload_edition() -> i32 {
    with_host(|host| i32::from(host.app.reload_edition_assets()))
}

#[no_mangle]
pub extern "C" fn lf2_web_set_p1_preset(preset_id: i32) {
    with_host(|host| host.app.apply_p1_preset(preset_id));
}

/// Goes back to the control settings that `js_controls_saved` handed to the page for the loaded
/// edition. Returns 0 if the text is damaged, which changes nothing.
///
/// # Safety
/// `text_ptr` must point to `text_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn lf2_web_restore_controls(text_ptr: *const u8, text_len: usize) -> i32 {
    let text = unsafe { str_from_raw(text_ptr, text_len) }.unwrap_or_default();
    with_host(|host| i32::from(host.app.restore_controls(text)))
}

#[no_mangle]
pub extern "C" fn lf2_web_set_master_volume(pct: i32) {
    with_host(|host| host.app.set_master_volume_pct(pct));
}

#[no_mangle]
pub extern "C" fn lf2_web_set_random_seed(seed: u32) {
    with_host(|host| host.app.set_random_seed(seed));
}

#[no_mangle]
pub extern "C" fn lf2_web_test_sound() -> i32 {
    with_host(|host| host.app.test_sound())
}

#[no_mangle]
pub extern "C" fn lf2_web_refill_mp() {
    with_host(|host| host.app.refill_mp());
}

#[no_mangle]
pub extern "C" fn lf2_web_trigger_p1_frame(frame_id: i32, facing: i32) -> i32 {
    with_host(|host| host.app.trigger_p1_frame(frame_id, facing))
}

#[no_mangle]
pub extern "C" fn lf2_web_send_vk(vk: i32, is_down: i32) {
    if !(0..=255).contains(&vk) {
        return;
    }
    with_host(|host| {
        if is_down != 0 {
            host.app.send_vk_down(vk as u8);
        } else {
            host.app.send_vk_up(vk as u8);
        }
    });
}

#[no_mangle]
pub extern "C" fn lf2_web_set_mouse(x: i32, y: i32, buttons: u32) {
    with_host(|host| host.app.set_mouse(x, y, buttons));
}

// =============================================================================
// Gamepads And The Touch Screen (`lf2_app::devices` and `lf2_app::touch`)
// =============================================================================

/// A gamepad is there. `id` is any number that the page knows it by.
#[no_mangle]
pub extern "C" fn lf2_web_pad_connect(id: i32) {
    with_host(|host| host.app.connect_pad(id));
}

#[no_mangle]
pub extern "C" fn lf2_web_pad_disconnect(id: i32) {
    with_host(|host| host.app.disconnect_pad(id));
}

/// `button` counts like the `buttons` of a gamepad with the standard mapping. Returns the key that
/// the button is for the game at this moment, such as `F1` for Start during a match, or 0. The game
/// has pressed it already. This is for pages that do something of their own with that key.
///
/// It does no harm to tell the same again, here and for the stick. The game forgets what is down
/// when it lets go of everything, and then it has to be told again.
#[no_mangle]
pub extern "C" fn lf2_web_pad_button(id: i32, button: i32, is_down: i32) -> i32 {
    let Ok(button) = u8::try_from(button) else {
        return 0;
    };
    with_host(|host| {
        let key = host.app.pad_button(id, button, is_down != 0);
        key.map_or(0, |key| key as i32)
    })
}

/// The left stick, like the first two `axes` of a gamepad: from -1 to 1, and down is positive.
#[no_mangle]
pub extern "C" fn lf2_web_pad_stick(id: i32, x: f32, y: f32) {
    with_host(|host| host.app.pad_stick(id, x, y));
}

/// What the player has chosen: the size from 60 to 160 percent, which is 100 at first, and the
/// opacity from 15 to 100, which is 55.
#[no_mangle]
pub extern "C" fn lf2_web_touch_settings(size_percent: i32, opacity_percent: i32, is_swapped: i32) {
    with_host(|host| {
        host.app.set_touch_settings(TouchSettings {
            size_percent,
            opacity_percent,
            is_swapped: is_swapped != 0,
        });
    });
}

/// A finger comes down (0), moves (1), leaves the screen (2), or is taken away by the system (3).
/// The place is in the unit of the last [`lf2_web_touch_json`]. When that got another size, all
/// fingers that were down do nothing more until they touch the screen again. Returns 1 if the player asks for the
/// menu of the page.
#[no_mangle]
pub extern "C" fn lf2_web_touch(id: i32, phase: i32, x: f32, y: f32) -> i32 {
    let phase = match phase {
        0 => TouchPhase::Down,
        1 => TouchPhase::Move,
        2 => TouchPhase::Up,
        3 => TouchPhase::Cancel,
        _ => return 0,
    };
    with_host(|host| i32::from(host.app.touch(i64::from(id), phase, x, y)))
}

/// Lets go of everything, as when the page opens something over the game.
#[no_mangle]
pub extern "C" fn lf2_web_touch_release() {
    with_host(|host| host.app.release_fingers());
}

/// Where the picture and the keys are on a screen of this size, and how they look right now. The
/// size is that of the part that nothing covers, in CSS pixels. `pause` or `back` is `null` while
/// there is none. On a part that is higher than the picture, the keys are below that.
#[no_mangle]
pub extern "C" fn lf2_web_touch_json(width: f32, height: f32) -> *const c_char {
    with_host(|host| {
        let json = host.app.touch_json(width, height);
        host.app.store_cstr(&json).as_ptr().cast::<c_char>()
    })
}

/// A player (0 to 3) does something, whatever their keys are: 1 to 4 are up, down, left and right,
/// 5 is attack, 6 is jump and 7 is defend.
#[no_mangle]
pub extern "C" fn lf2_web_player_action(player: i32, action: i32, is_down: i32) {
    let (Ok(player), Ok(action)) = (usize::try_from(player), usize::try_from(action)) else {
        return;
    };
    with_host(|host| host.app.player_action(player, action, is_down != 0));
}

#[no_mangle]
pub extern "C" fn lf2_web_quick_vs(p1_char_id: i32, p2_char_id: i32, bg_id: i32) {
    with_host(|host| host.app.quick_vs(p1_char_id, p2_char_id, bg_id));
}

/// Returns 0 if no stage can be started now, as with a borrowed edition.
#[no_mangle]
pub extern "C" fn lf2_web_quick_stage(p1_char_id: i32, stage_choice: i32) -> i32 {
    with_host(|host| i32::from(host.app.quick_stage(p1_char_id, stage_choice)))
}

#[no_mangle]
pub extern "C" fn lf2_web_get_state_json() -> *const c_char {
    with_host(|host| {
        let json = host.app.build_state_json();
        host.app.store_cstr(&json).as_ptr().cast::<c_char>()
    })
}

// =============================================================================
// Loading On Demand (`lf2_app::asset_query`, described in docs/loading.md)
//
// Returned JSON stays valid until the next call that returns a string.
// =============================================================================

/// `{"late":[..],"early":[..]}`: files that the title screen does not need, and those of them that
/// have to be there anyway.
#[no_mangle]
pub extern "C" fn lf2_web_asset_layers() -> *const c_char {
    with_host(|host| {
        let json = host.app.asset_layers_json();
        host.app.store_cstr(&json).as_ptr().cast::<c_char>()
    })
}

/// `{"groups":[{"kind":..,"paths":[..]},..]}`: files of a match in the order it needs them.
/// `ids_ptr` holds the ids of the fighters with commas between them. A negative `arena` or `stage`
/// stands for none. `first_wave` counts from 0.
///
/// # Safety
/// `ids_ptr` must point to `ids_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn lf2_web_battle_assets(
    ids_ptr: *const u8,
    ids_len: usize,
    arena: i32,
    stage: i32,
    first_wave: i32,
) -> *const c_char {
    let ids = unsafe { str_from_raw(ids_ptr, ids_len) }.unwrap_or_default();
    with_host(|host| {
        let json = host.app.battle_assets_json(ids, arena, stage, first_wave);
        host.app.store_cstr(&json).as_ptr().cast::<c_char>()
    })
}

/// Switches loading on demand on: `paths_ptr` holds all files that this page can deliver, one per
/// line. Call it after loading an edition, which switches it off, and again without a file that
/// cannot be fetched. Returns how many files matches will wait for; 0 means off.
///
/// # Safety
/// `paths_ptr` must point to `paths_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn lf2_web_expect_files(paths_ptr: *const u8, paths_len: usize) -> i32 {
    let paths = unsafe { str_from_raw(paths_ptr, paths_len) }.unwrap_or_default();
    with_host(|host| host.app.expect_files(paths) as i32)
}

/// `{"waiting":..,"missing":[..],"next":[{"kind":..,"paths":[..]},..]}`: files the running match
/// waits for, and those it will use later. Files that have arrived are left out.
#[no_mangle]
pub extern "C" fn lf2_web_wanted_files() -> *const c_char {
    with_host(|host| {
        let json = host.app.wanted_files_json();
        host.app.store_cstr(&json).as_ptr().cast::<c_char>()
    })
}

#[no_mangle]
pub extern "C" fn lf2_web_online_options() -> *const c_char {
    with_host(|host| {
        let json = host.app.online_options_json();
        host.app.store_cstr(&json).as_ptr().cast::<c_char>()
    })
}

/// What the relay compares between the players of a room, as 64 hex digits.
#[no_mangle]
pub extern "C" fn lf2_web_online_build() -> *const c_char {
    with_host(|host| {
        let build = host.app.online_build();
        host.app.store_cstr(&build).as_ptr().cast::<c_char>()
    })
}

/// Names the health that the fighters start with in the next versus match of the room. The page
/// calls it before every `lf2_web_online_begin`. `0` if the engine does not know that much.
#[no_mangle]
pub extern "C" fn lf2_web_online_start_hp(hp: i32) -> i32 {
    with_host(|host| i32::from(host.app.set_online_start_hp(hp)))
}

#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn lf2_web_online_begin(
    mode: i32,
    map: i32,
    difficulty: i32,
    seed: u32,
    local: i32,
    s0: u32,
    s1: u32,
    s2: u32,
    s3: u32,
    s4: u32,
    s5: u32,
    s6: u32,
    s7: u32,
) -> i32 {
    with_host(|host| {
        i32::from(host.app.online_begin(
            mode,
            map,
            difficulty,
            seed,
            local,
            [s0, s1, s2, s3, s4, s5, s6, s7],
        ))
    })
}

#[no_mangle]
pub extern "C" fn lf2_web_online_step(frame: u32, p0: u32, p1: u32, p2: u32, p3: u32) -> i32 {
    with_host(|host| host.app.online_step(frame, [p0, p1, p2, p3]))
}

/// Takes a frame that arrived at `now_ms`, the clock of the page. `0` if one is missing before it.
#[no_mangle]
pub extern "C" fn lf2_web_online_receive(
    now_ms: f64,
    frame: u32,
    p0: u32,
    p1: u32,
    p2: u32,
    p3: u32,
) -> i32 {
    with_host(|host| i32::from(host.app.online_receive(frame, [p0, p1, p2, p3], now_ms)))
}

/// Plays one frame if one is due: `0` for none, `2` if it ended the match, `-1` for an error. The
/// page calls it until nothing is due, with each frame that arrives and before each picture.
#[no_mangle]
pub extern "C" fn lf2_web_online_play(now_ms: f64) -> i32 {
    with_host(|host| host.app.online_play(now_ms))
}

/// Whether frames wait for their time (`1`), or are due as they arrive.
#[no_mangle]
pub extern "C" fn lf2_web_online_pace(paced: i32) {
    with_host(|host| host.app.online_pace(paced != 0));
}

#[no_mangle]
pub extern "C" fn lf2_web_online_input() -> i32 {
    with_host(|host| host.app.online_input())
}

/// Lets go of everything that the player has pressed on the keyboard, on gamepads and on the screen.
/// What is still down counts again when the page tells about it again. A finger has to touch the
/// screen again.
#[no_mangle]
pub extern "C" fn lf2_web_online_clear_input() {
    with_host(|host| host.app.online_clear_input());
}

#[no_mangle]
pub extern "C" fn lf2_web_online_catchup(enabled: i32) {
    with_host(|host| host.app.online_catchup(enabled != 0));
}

#[no_mangle]
pub extern "C" fn lf2_web_online_hash() -> u32 {
    with_host(|host| host.app.online_hash())
}

#[no_mangle]
pub extern "C" fn lf2_web_online_end() {
    with_host(|host| host.app.online_end());
}

// =============================================================================
// Stage-2 Lua Mod & Live Hot-Reload Exports (`Module.evalLuaMod` / `hotReloadVfs`)
// =============================================================================

/// Evaluates and hot-reloads a Lua mod script into the live sandbox & `AssetDb`.
///
/// Returns the number of registered/reloaded entity or stage IDs (`>= 0`), or
/// negative on error (`-22` invalid UTF-8/args, `-1` sandbox/syntax/runtime error).
///
/// # Safety
/// `name_ptr` (`name_len`) and `src_ptr` (`src_len`) must point to valid UTF-8 slices.
#[no_mangle]
pub unsafe extern "C" fn lf2_web_eval_lua_mod(
    name_ptr: *const u8,
    name_len: usize,
    src_ptr: *const u8,
    src_len: usize,
) -> i32 {
    let Some(name) = (unsafe { str_from_raw(name_ptr, name_len) }) else {
        return -22;
    };
    let Some(src) = (unsafe { str_from_raw(src_ptr, src_len) }) else {
        return -22;
    };
    with_host(|host| match host.app.eval_lua_mod(name, src) {
        Ok(ids) => ids.len() as i32,
        Err(_) => -1,
    })
}

/// Hot-reloads a file already written to the in-memory VFS (`.lua`, `.bmp`, `.wav`, `.dat`).
///
/// Returns reloaded item count (`>= 0`), or negative on error.
///
/// # Safety
/// `path_ptr` must point to `path_len` valid UTF-8 bytes.
#[no_mangle]
pub unsafe extern "C" fn lf2_web_hot_reload_vfs(path_ptr: *const u8, path_len: usize) -> i32 {
    let Some(path) = (unsafe { str_from_raw(path_ptr, path_len) }) else {
        return -22;
    };
    with_host(|host| match host.app.hot_reload_vfs(path) {
        Ok(n) => n as i32,
        Err(_) => -1,
    })
}

// =============================================================================
// Stage-2 Content-Addressed Streaming Pack Exports (`Module.mountRemotePack`)
// =============================================================================

/// Begins a verified streaming pack session by validating `pack.json` schema,
/// canonical `manifest_root_sha256`, and all VFS paths.
///
/// Returns expected manifest entry count (`>= 0`), or negative on error.
///
/// # Safety
/// `manifest_ptr` must point to `manifest_len` valid readable bytes.
#[no_mangle]
pub unsafe extern "C" fn lf2_web_pack_begin(manifest_ptr: *const u8, manifest_len: usize) -> i32 {
    let Some(manifest) = (unsafe { bytes_from_raw(manifest_ptr, manifest_len) }) else {
        return -22;
    };
    with_host(|host| match host.app.pack_begin(manifest) {
        Ok(n) => n as i32,
        Err(_) => -1,
    })
}

/// Pushes one content-addressed wire blob for 4-layer security verification
/// (path sanitization, pre-decompression SHA-256, anti-zip-bomb `Read::take`,
/// Delta-PCM WAV reconstruction, and untrusted `lf2-lua` sandbox dry-run).
///
/// Returns satisfied entry count (`>= 0`), or negative on security rejection.
///
/// # Safety
/// `sha_ptr` (`sha_len`) must be valid UTF-8 and `data_ptr` (`data_len`) readable bytes.
#[no_mangle]
pub unsafe extern "C" fn lf2_web_pack_push_blob(
    sha_ptr: *const u8,
    sha_len: usize,
    data_ptr: *const u8,
    data_len: usize,
) -> i32 {
    let Some(sha) = (unsafe { str_from_raw(sha_ptr, sha_len) }) else {
        return -22;
    };
    let Some(data) = (unsafe { bytes_from_raw(data_ptr, data_len) }) else {
        return -22;
    };
    with_host(|host| match host.app.pack_push_blob(sha, data) {
        Ok(n) => n as i32,
        Err(_) => -1,
    })
}

/// Commits the verified pack staging session and atomically mounts all assets
/// (VFS, BMP textures, WAV sounds, Lua scripts, and roster entries) into `Lf2App`.
///
/// Returns `1` on success or negative on missing blobs / error.
#[no_mangle]
pub extern "C" fn lf2_web_pack_commit() -> i32 {
    with_host(|host| match host.app.pack_commit() {
        Ok(_) => 1,
        Err(_) => -1,
    })
}

// =============================================================================
// Stage-2 Sub-5ms GGPO Deterministic Rollback Exports (`Module.rollback`)
// =============================================================================

#[no_mangle]
pub extern "C" fn lf2_web_set_subtick_interpolation(enabled: i32) {
    with_host(|host| host.app.set_subtick_interpolation(enabled != 0));
}

#[no_mangle]
pub extern "C" fn lf2_web_rollback_begin(
    mode: i32,
    map: i32,
    diff: i32,
    seed: u32,
    local_slot: i32,
    player_mask: u32,
) -> i32 {
    with_host(|host| {
        i32::from(
            host.app
                .rollback_begin(mode, map, diff, seed, local_slot, player_mask),
        )
    })
}

/// Pushes one arriving unreliable `48 B` GGPO datagram from WebRTC `RTCDataChannel`
/// or WebTransport into the active rollback session.
///
/// # Safety
/// `ptr` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn lf2_web_rollback_push_datagram(ptr: *const u8, len: usize) -> i32 {
    let Some(bytes) = (unsafe { bytes_from_raw(ptr, len) }) else {
        return -22;
    };
    with_host(|host| host.app.rollback_push_datagram(bytes))
}

/// Pops the next outbound `48 B` GGPO datagram into `out_ptr[..cap]`, returning
/// the written byte length (`0` if queue empty, negative on error).
///
/// # Safety
/// `out_ptr` must point to at least `cap` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn lf2_web_rollback_pop_datagram(out_ptr: *mut u8, cap: usize) -> i32 {
    if out_ptr.is_null() || cap == 0 {
        return -22;
    }
    let out = unsafe { std::slice::from_raw_parts_mut(out_ptr, cap) };
    with_host(|host| host.app.rollback_pop_datagram(out))
}

/// The version of the rules for rollback matches of a room, `0` if this page cannot play one. It
/// can change with the edition and with mods.
#[no_mangle]
pub extern "C" fn lf2_web_rollback_rules() -> u32 {
    with_host(|host| host.app.rollback_rules())
}

/// Sets a match of a room up that stays in step by rollback. It takes what
/// `lf2_web_online_begin` takes, and the health of `lf2_web_online_start_hp`. The match waits for
/// `lf2_web_rollback_start`.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn lf2_web_rollback_begin_room(
    mode: i32,
    map: i32,
    difficulty: i32,
    start_hp: i32,
    seed: u32,
    local: i32,
    s0: u32,
    s1: u32,
    s2: u32,
    s3: u32,
    s4: u32,
    s5: u32,
    s6: u32,
    s7: u32,
) -> i32 {
    let setup = RoomSetup {
        mode,
        map,
        difficulty,
        seed,
        local,
        slots: [s0, s1, s2, s3, s4, s5, s6, s7],
        start_hp,
    };
    with_host(|host| i32::from(host.app.rollback_begin_room(&setup)))
}

/// Stands for the state before the first tick. The players compare it before they start.
#[no_mangle]
pub extern "C" fn lf2_web_rollback_start_hash() -> u32 {
    with_host(|host| host.app.rollback_start_hash())
}

/// Lets the match begin that `lf2_web_rollback_begin_room` has set up.
#[no_mangle]
pub extern "C" fn lf2_web_rollback_start() -> i32 {
    with_host(|host| i32::from(host.app.rollback_start()))
}

/// Runs the ticks that are due, without drawing. `now_ms` is on the same clock as that of
/// `lf2_frame_tick`, and both can be called in any order. `0` if there is no rollback match.
#[no_mangle]
pub extern "C" fn lf2_web_rollback_advance(now_ms: f64) -> i32 {
    with_host(|host| i32::from(host.app.rollback_advance(now_ms)))
}

/// Takes in a datagram that the relay got from the player in seat `from`. `0` if it is not from
/// there, or not for this match.
///
/// # Safety
/// `ptr` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn lf2_web_rollback_receive(from: u32, ptr: *const u8, len: usize) -> i32 {
    let Some(bytes) = (unsafe { bytes_from_raw(ptr, len) }) else {
        return -22;
    };
    with_host(|host| i32::from(host.app.rollback_receive(from, bytes)))
}

/// Writes what has to be sent to `out_ptr[..cap]`, and returns how many bytes that are. Each
/// datagram is one byte with the seat of the player whom it is for, and 48 bytes to send there.
/// What does not fit stays for the next call.
///
/// # Safety
/// `out_ptr` must point to at least `cap` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn lf2_web_rollback_take_datagrams(out_ptr: *mut u8, cap: usize) -> i32 {
    if out_ptr.is_null() {
        return -22;
    }
    let out = unsafe { std::slice::from_raw_parts_mut(out_ptr, cap) };
    with_host(|host| {
        let mut written = 0;
        for record in out.chunks_exact_mut(1 + DATAGRAM_BYTES) {
            let Some((to, data)) = host.app.rollback_take_datagram() else {
                break;
            };
            record[0] = to;
            record[1..].copy_from_slice(&data);
            written += record.len();
        }
        written as i32
    })
}

/// Lets go of everything, as `lf2_web_online_clear_input` does.
#[no_mangle]
pub extern "C" fn lf2_web_rollback_clear_input() {
    with_host(|host| host.app.rollback_clear_input());
}

/// Where the match of the room is: `0` there is none, `1` it waits for its start, `2` it runs,
/// `3` its outcome is certain, `4` the players do not see the same match any more.
#[no_mangle]
pub extern "C" fn lf2_web_rollback_phase() -> i32 {
    with_host(|host| host.app.rollback_phase() as i32)
}

/// How the last rollback match of a room ended: `{"frame":..,"hash":..,"result":..}`, or `null`
/// until that is certain. It stays after `lf2_web_rollback_end`.
#[no_mangle]
pub extern "C" fn lf2_web_rollback_outcome_json() -> *const c_char {
    with_host(|host| {
        let outcome = host.app.rollback_outcome();
        let json = outcome.map_or("null".to_owned(), |outcome| {
            let RoomOutcome {
                frame,
                hash,
                result,
            } = outcome;
            format!("{{\"frame\":{frame},\"hash\":{hash},\"result\":{result}}}")
        });
        host.app.store_cstr(&json).as_ptr().cast::<c_char>()
    })
}

#[no_mangle]
pub extern "C" fn lf2_web_rollback_stats_json() -> *const c_char {
    with_host(|host| {
        let json = host.app.rollback_stats_json();
        host.app.store_cstr(&json).as_ptr().cast::<c_char>()
    })
}

#[no_mangle]
pub extern "C" fn lf2_web_rollback_end() {
    with_host(|host| host.app.rollback_end());
}

// =============================================================================
// QA C-ABI Exports (--features qa)
// =============================================================================

#[cfg(feature = "qa")]
#[no_mangle]
pub extern "C" fn qa_init(edition: i32) -> i32 {
    with_host(|host| host.qa_init(edition))
}

#[cfg(feature = "qa")]
#[no_mangle]
pub extern "C" fn qa_ticks(count: i32) {
    with_host(|host| host.qa_ticks(count));
}

/// Draws the current state whether or not the page would need a new picture.
#[cfg(feature = "qa")]
#[no_mangle]
pub extern "C" fn qa_render() {
    with_host(|host| host.app.render());
}

/// # Safety
/// `sequence` must be a valid NUL-terminated UTF-8 C string (or null).
#[cfg(feature = "qa")]
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn qa_skill(
    id: i32,
    kind: i32,
    from: i32,
    trigger: i32,
    partner: i32,
    source: i32,
    facing: i32,
    y: i32,
    grip: i32,
    target_y: i32,
    target_z: i32,
    can_hit: i32,
    moving: i32,
    friendly: i32,
    sequence: *const c_char,
    held: i32,
    distance: i32,
    seed: i32,
    limit: i32,
    edge_x: i32,
    target_id: i32,
    target_frame: i32,
) -> *const c_char {
    let seq = unsafe { str_from_cstr(sequence) };
    with_host(|host| {
        let args = QaSkillArgs {
            id,
            kind,
            from,
            trigger,
            partner,
            source,
            facing,
            y,
            grip,
            target_y,
            target_z,
            can_hit,
            moving,
            friendly,
            sequence: seq,
            held,
            distance,
            seed,
            limit,
            edge_x,
            target_id,
            target_frame,
        };
        let json = host.qa_skill(&args);
        host.app.store_cstr(&json).as_ptr().cast::<c_char>()
    })
}

#[cfg(feature = "qa")]
#[no_mangle]
pub extern "C" fn lf2_qa_stage_phase_count(stage: i32) -> i32 {
    with_host(|host| host.qa_stage_phase_count(stage))
}

/// Computers who start the next stage match on the side of the player. Negative ids are left out.
#[cfg(feature = "qa")]
#[no_mangle]
pub extern "C" fn lf2_qa_stage_allies(first: i32, second: i32, third: i32) {
    let allies: Vec<i32> = [first, second, third]
        .into_iter()
        .filter(|&id| id >= 0)
        .collect();
    with_host(|host| host.qa_stage_allies(&allies));
}

#[cfg(feature = "qa")]
#[no_mangle]
pub extern "C" fn lf2_qa_stage_start(
    character: i32,
    stage: i32,
    difficulty: i32,
    seed: u32,
    assisted: i32,
    cpu: i32,
    wave_goal: u32,
) -> i32 {
    with_host(|host| {
        host.qa_stage_start(character, stage, difficulty, seed, assisted, cpu, wave_goal)
    })
}

#[cfg(feature = "qa")]
#[no_mangle]
pub extern "C" fn lf2_qa_stage_advance(budget: i32, stop_after: i32) -> *const c_char {
    with_host(|host| {
        let json = host.qa_stage_advance(budget, stop_after);
        host.app.store_cstr(&json).as_ptr().cast::<c_char>()
    })
}

/// # Safety
/// `frames` must be a valid NUL-terminated UTF-8 C string (or null).
#[cfg(feature = "qa")]
#[no_mangle]
pub unsafe extern "C" fn qa_visual_select(frames: *const c_char) {
    let csv = unsafe { str_from_cstr(frames) };
    with_host(|host| host.qa_visual_select(csv));
}

#[cfg(feature = "qa")]
#[no_mangle]
pub extern "C" fn qa_visual_result() -> *const c_char {
    with_host(|host| {
        let json = host.qa_visual_result();
        host.app.store_cstr(&json).as_ptr().cast::<c_char>()
    })
}

#[cfg(feature = "qa")]
#[no_mangle]
pub extern "C" fn qa_duel(player: i32, target: i32, seat: i32, depth: i32) {
    with_host(|host| host.qa_duel(player, target, seat, depth));
}

#[cfg(feature = "qa")]
#[no_mangle]
pub extern "C" fn qa_set_hp(idx: i32, hp: i32) {
    with_host(|host| host.qa_set_hp(idx, hp));
}

#[cfg(feature = "qa")]
#[no_mangle]
pub extern "C" fn qa_master(idx: i32) -> i32 {
    with_host(|host| host.qa_master(idx))
}

#[cfg(feature = "qa")]
#[no_mangle]
pub extern "C" fn qa_p2_multi_clone() {
    with_host(|host| host.qa_p2_multi_clone());
}

#[cfg(feature = "qa")]
#[no_mangle]
pub extern "C" fn qa_sheet_start(id: i32, index: i32) -> i32 {
    with_host(|host| host.qa_sheet_start(id, index))
}

#[cfg(feature = "qa")]
#[no_mangle]
pub extern "C" fn qa_audit_begin() {
    with_host(QaHost::qa_audit_begin);
}

#[cfg(feature = "qa")]
#[no_mangle]
pub extern "C" fn qa_audit_report() -> *const c_char {
    with_host(|host| {
        let json = host.qa_audit_report();
        host.app.store_cstr(&json).as_ptr().cast::<c_char>()
    })
}

/// Runs one suite of `lf2-golden` and returns the body of its golden file. Empty for unknown names.
///
/// # Safety
/// `suite` must be a valid NUL-terminated UTF-8 C string (or null).
#[cfg(feature = "qa")]
#[no_mangle]
pub unsafe extern "C" fn qa_golden(suite: *const c_char) -> *const c_char {
    let suite = unsafe { str_from_cstr(suite) };
    let text = lf2_golden::run_suite(suite).unwrap_or_default();
    with_host(|host| host.app.store_cstr(&text).as_ptr().cast::<c_char>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf2_core::ObjSlot;
    use lf2_data::{encrypt_dat, guest_path};
    use lf2_gameplay::WorldState;
    use lf2_render::{encode_bmp_24bpp_dims, WINDOW_HEIGHT, WINDOW_WIDTH};
    use lf2_testkit::synthetic::zstd_frame;
    use std::ffi::CStr;

    fn make_solid_bmp(w: u32, h: u32, r: u8, g: u8, b: u8) -> Vec<u8> {
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for px in rgba.chunks_exact_mut(4) {
            px[0] = r;
            px[1] = g;
            px[2] = b;
            px[3] = 255;
        }
        encode_bmp_24bpp_dims(w, h, &rgba).unwrap()
    }

    fn populate_synthetic_vfs(host: &mut QaHost) {
        host.vfs.write_file(
            "data/data.txt",
            br#"
<object>
id: 1   type: 0 file: data\deep.dat
id: 11  type: 0 file: data\davis.dat
id: 30  type: 0 file: data\bandit.dat
id: 101 type: 1 file: data\hoe.dat
id: 200 type: 3 file: data\ball.dat
<object_end>
<background>
id: 2 file: bg\arena.dat
<background_end>
"#
            .to_vec(),
        );
        host.vfs.write_file(
            "bg/arena.dat",
            encrypt_dat(b"name: Arena\nwidth: 2400\nzboundary: 350 470\n"),
        );

        let fighter_dat = br#"
<bmp_begin>
name: Davis
file(0-9): sprite\f.bmp w: 40 h: 40 row: 5 col: 2
walking_frame_rate 3
walking_speed 4.0
walking_speedz 2.0
running_frame_rate 3
running_speed 8.0
running_speedz 2.0
jump_height -16.0
jump_distance 8.0
jump_distancez 3.0
<bmp_end>
<frame> 0 standing
  pic: 0 state: 0 wait: 5 next: 0 centerx: 20 centery: 39 hit_a: 60 hit_Fa: 240
  bdy: kind: 0 x: 5 y: 5 w: 30 h: 35 bdy_end:
  bpoint: x: 20 y: 20 bpoint_end:
<frame_end>
<frame> 9 running
  pic: 1 state: 2 wait: 3 next: 9 centerx: 20 centery: 39
  bdy: kind: 0 x: 5 y: 5 w: 30 h: 35 bdy_end:
<frame_end>
<frame> 60 punch
  pic: 2 state: 3 wait: 3 next: 0 centerx: 20 centery: 39
  itr: kind: 0 x: 10 y: 5 w: 50 h: 35 dvx: 6 fall: 20 injury: 35 itr_end:
  bdy: kind: 0 x: 5 y: 5 w: 30 h: 35 bdy_end:
<frame_end>
<frame> 110 defend
  pic: 3 state: 7 wait: 5 next: 0 centerx: 20 centery: 39 hit_Fa: 240
  bdy: kind: 0 x: 5 y: 5 w: 30 h: 35 bdy_end:
<frame_end>
<frame> 240 fireball
  pic: 4 state: 3 wait: 0 next: 241 mp: 25 centerx: 20 centery: 39
  bdy: kind: 0 x: 5 y: 5 w: 30 h: 35 bdy_end:
<frame_end>
<frame> 241 fireball
  pic: 4 state: 3 wait: 3 next: 0 centerx: 20 centery: 39
  opoint: kind: 1 x: 35 y: 20 action: 0 dvx: 10 dvy: 0 oid: 200 facing: 0 opoint_end:
  bdy: kind: 0 x: 5 y: 5 w: 30 h: 35 bdy_end:
<frame_end>
"#;
        host.vfs
            .write_file("data/deep.dat", encrypt_dat(fighter_dat));
        host.vfs
            .write_file("data/davis.dat", encrypt_dat(fighter_dat));
        host.vfs
            .write_file("data/bandit.dat", encrypt_dat(fighter_dat));
        host.vfs.write_file(
            "data/hoe.dat",
            encrypt_dat(b"<bmp_begin>\nname: Hoe\nweapon_hp: 100\n<bmp_end>\n<frame> 0 i pic: 0 state: 1004 wait: 5 next: 0 centerx: 10 centery: 10 <frame_end>\n"),
        );
        host.vfs.write_file(
            "data/ball.dat",
            encrypt_dat(b"<bmp_begin>\nname: Ball\n<bmp_end>\n<frame> 0 fly pic: 0 state: 3000 wait: 5 next: 0 centerx: 10 centery: 10 itr: kind: 0 x: 0 y: 0 w: 20 h: 20 injury: 40 itr_end: <frame_end>\n<frame> 10 hit pic: 0 state: 3000 wait: 3 next: 999 centerx: 10 centery: 10 <frame_end>\n"),
        );
        host.vfs.write_file(
            "data/stage.dat",
            encrypt_dat(b"<stage>\nid: 0\n<phase> bound: 1200\n  id: 30 hp: 50 times: 1 x: 500\n<phase_end>\n<stage_end>\n"),
        );
        host.vfs
            .write_file("sprite/f.bmp", make_solid_bmp(200, 80, 64, 180, 255));
    }

    #[test]
    fn qa_skill_visual_bmp_capture_and_battle_render_compositor() {
        let mut host = QaHost::new();
        populate_synthetic_vfs(&mut host);
        assert_eq!(host.qa_init(0), 5);

        host.qa_visual_select("60");
        let args = QaSkillArgs {
            id: 11,
            kind: 0,
            from: 11,
            trigger: -1,
            partner: -1,
            source: 0,
            facing: 0,
            y: 0,
            grip: 0,
            target_y: 0,
            target_z: 0,
            can_hit: 0,
            moving: 0,
            friendly: 0,
            sequence: "J",
            held: 1,
            distance: 35,
            seed: 0,
            limit: 40,
            edge_x: 0,
            target_id: 1,
            target_frame: 0,
        };
        let json = host.qa_skill(&args);
        assert!(
            json.contains("\"entries\":[60]"),
            "qa_skill must observe frame 60 entry: {json}"
        );
        assert!(
            json.contains("\"damage\":35"),
            "qa_skill must record 35 punch damage: {json}"
        );
        assert!(json.contains("\"invalid\":-1"), "no invalid frames: {json}");
        assert!(
            json.contains("\"lost\":0"),
            "lost must serialize as 0: {json}"
        );

        let vis = host.qa_visual_result();
        assert!(
            vis.contains("\"phase\":\"ready\""),
            "visual must capture ready: {vis}"
        );
        assert!(
            vis.contains("\"phase\":\"action\""),
            "visual must capture action frame 60: {vis}"
        );
        assert!(
            vis.contains("\"phase\":\"impact\""),
            "visual must capture impact: {vis}"
        );
        assert!(
            vis.contains("\"phase\":\"recovery\""),
            "visual must capture recovery: {vis}"
        );

        let bmp = host
            .vfs
            .read_file("/frame-0.bmp")
            .expect("/frame-0.bmp written to VFS");
        assert_eq!(&bmp[0..2], b"BM");
        let expected_row = (WINDOW_WIDTH as usize * 3).div_ceil(4) * 4;
        assert_eq!(bmp.len(), 54 + expected_row * (WINDOW_HEIGHT as usize));

        host.toggle_hitbox_debug();
        assert!(host.router.input.frame_debugger_active);
        host.render_battle();
        assert_eq!(
            host.sw.as_rgba_bytes().len(),
            (WINDOW_WIDTH * WINDOW_HEIGHT * 4) as usize
        );
    }

    /// Casts the fixture fireball, whose `opoint` asks for frame 0 of object 200.
    fn audited_fireball(object_type: u32, ball_dat: &[u8]) -> String {
        let mut host = QaHost::new();
        populate_synthetic_vfs(&mut host);
        let objects = String::from_utf8(host.vfs.read_file("data/data.txt").unwrap().to_vec());
        let retyped = objects
            .unwrap()
            .replace("id: 200 type: 3", &format!("id: 200 type: {object_type}"));
        host.vfs.write_file("data/data.txt", retyped.into_bytes());
        host.vfs.write_file("data/ball.dat", encrypt_dat(ball_dat));
        assert_eq!(host.qa_init(0), 5);
        host.qa_duel(11, 1, 1, 80);
        host.world.pool.slots[0].frame_id1 = 240;
        host.world.pool.slots[0].wait_counter = 0;
        host.qa_audit_begin();
        host.qa_ticks(400);
        host.qa_audit_report()
    }

    #[test]
    fn the_page_can_ask_which_files_a_match_needs() {
        with_host(|host| {
            populate_synthetic_vfs(host);
            assert_eq!(host.qa_init(0), 5);
        });
        let text = |json: *const c_char| {
            // SAFETY: the exports return NUL-terminated text that lives until the next call.
            let text = unsafe { std::ffi::CStr::from_ptr(json) };
            text.to_str().unwrap().to_string()
        };
        let layers = text(lf2_web_asset_layers());
        assert!(layers.starts_with(r#"{"late":["#) && layers.contains("sprite/f.bmp"));
        // The arena does not say what shadows look like, so they are the usual ones.
        let ask = |ids: &str| {
            // SAFETY: the pointer and the length belong to the same text.
            text(unsafe { lf2_web_battle_assets(ids.as_ptr(), ids.len(), 2, -1, 0) })
        };
        assert_eq!(
            ask("11,30"),
            concat!(
                r#"{"groups":[{"kind":"object","id":11,"paths":["sprite/f.bmp"]},"#,
                r#"{"kind":"object","id":30,"paths":[]},{"kind":"arena","id":2,"paths":["bg/sys/hkc/s.bmp"]}]}"#
            )
        );
        assert_eq!(
            ask(""),
            r#"{"groups":[{"kind":"arena","id":2,"paths":["bg/sys/hkc/s.bmp"]}]}"#
        );
    }

    #[test]
    fn the_page_can_bring_guests_and_send_them_home() {
        with_host(|host| {
            populate_synthetic_vfs(host);
            let own: Vec<(String, Vec<u8>)> = (host.vfs.iter())
                .map(|(path, bytes)| (path.to_owned(), bytes.to_vec()))
                .collect();
            for (path, bytes) in own {
                host.vfs
                    .write_file(&guest_path(Edition::Ntsd, &path), bytes);
            }
            assert_eq!(host.qa_init(0), 5);
        });
        let fighters = || {
            // SAFETY: the export returns NUL-terminated text that lives until the next call.
            let text = unsafe { std::ffi::CStr::from_ptr(lf2_web_online_options()) };
            let numbers = text.to_str().unwrap().split(|c: char| !c.is_ascii_digit());
            let numbers: Vec<&str> = numbers.collect();
            ["11", "100011"].map(|id| numbers.contains(&id))
        };
        let invite = |editions: &str| {
            // SAFETY: the pointer and the length belong to the same text.
            unsafe { lf2_web_set_guests(editions.as_ptr(), editions.len()) }
        };
        assert_eq!(fighters(), [true, false]);
        assert_eq!(invite("ntsd"), 1);
        assert_eq!(
            fighters(),
            [true, false],
            "not before the edition is loaded"
        );
        assert_eq!(lf2_web_reload_edition(), 1);
        assert_eq!(fighters(), [true, true]);
        with_host(|host| {
            let options = host.app.online_options_json();
            assert!(options.ends_with(r#","guests":["ntsd"]}"#), "{options}");
        });

        // In a room, the seat says which edition its fighter comes from.
        let davis = |team: u32, edition: u32| 11 | team << 16 | edition << 25;
        let begin = |theirs: u32| {
            lf2_web_online_begin(0, 2, 1, 7, 0, davis(1, 0), theirs, 0, 0, 0, 0, 0, 0)
        };
        assert_eq!(begin(davis(2, 2)), 0, "there is only one guest");
        assert_eq!(begin(davis(2, 1)), 1);
        with_host(|host| {
            let (world, db) = (&host.app.world, host.app.db.as_ref().unwrap());
            let ids = [0, 1].map(|slot| db.file(world.pool.slots[slot].file_idx).unwrap().id);
            assert_eq!(ids, [11, 100_011]);
        });
        lf2_web_online_end();
        assert_eq!(lf2_web_rollback_rules(), 1);
        let begin = |theirs: u32| {
            lf2_web_rollback_begin_room(0, 2, 1, 500, 7, 0, davis(1, 0), theirs, 0, 0, 0, 0, 0, 0)
        };
        assert_eq!(begin(davis(2, 2)), 0, "there is only one guest");
        assert_eq!(begin(davis(2, 1)), 1);
        with_host(|host| {
            let (world, db) = (&host.app.world, host.app.db.as_ref().unwrap());
            let guest = db.file(world.pool.slots[1].file_idx).unwrap();
            assert_eq!(guest.id, 100_011);
        });
        lf2_web_rollback_end();

        // One whose files are missing keeps the edition from loading.
        assert_eq!(invite("ntsd,ver1"), 2);
        assert_eq!(lf2_web_reload_edition(), 0);
        // SAFETY: a null pointer stands for no text.
        assert_eq!(unsafe { lf2_web_set_guests(std::ptr::null(), 0) }, 0);
        assert_eq!(lf2_web_reload_edition(), 1);
        assert_eq!(fighters(), [true, false]);
    }

    #[test]
    fn the_page_can_have_a_match_wait_for_its_files() {
        with_host(|host| {
            populate_synthetic_vfs(host);
            assert_eq!(host.qa_init(0), 5);
        });
        let wanted = || {
            // SAFETY: the export returns NUL-terminated text that lives until the next call.
            let text = unsafe { std::ffi::CStr::from_ptr(lf2_web_wanted_files()) };
            text.to_str().unwrap().to_string()
        };
        let expect = |paths: &str| {
            // SAFETY: the pointer and the length belong to the same text.
            unsafe { lf2_web_expect_files(paths.as_ptr(), paths.len()) }
        };
        let nothing = r#"{"waiting":false,"missing":[],"next":[]}"#;
        assert_eq!(expect("data/data.txt\nsprite/f.bmp\n"), 1);
        assert_eq!(wanted(), nothing);
        with_host(|host| {
            host.app.set_prewarm_enabled(true);
            host.vfs.unlink("sprite/f.bmp");
        });
        lf2_web_quick_vs(11, 11, 2);
        assert_eq!(
            wanted(),
            r#"{"waiting":true,"missing":["sprite/f.bmp"],"next":[]}"#
        );
        // Without a single name the match goes on.
        assert_eq!(expect(""), 0);
        assert_eq!(wanted(), nothing);
        // SAFETY: a null pointer stands for no text.
        assert_eq!(unsafe { lf2_web_expect_files(std::ptr::null(), 0) }, 0);
    }

    #[test]
    fn audit_reports_objects_spawned_into_undefined_frames() {
        // A weapon keeps falling on a frame it does not define; a projectile would be gone at once.
        // Released above the ground, it moves from frame 0 to 212 straight away, undefined as well.
        let report = audited_fireball(
            1,
            b"<bmp_begin>\nname: Ball\n<bmp_end>\n<frame> 10 hit pic: 0 state: 3000 wait: 3 next: 1000 centerx: 10 centery: 10 <frame_end>\n",
        );
        assert!(
            report.contains("\"missing\":[{\"id\":200,\"frame\":212,\"type\":1,\"objects\":"),
            "the ball must be followed while it has no frame data: {report}"
        );
        assert!(
            report.contains("\"origins\":{\"spawn:11:241\":"),
            "the caster's frame must be named as the source: {report}"
        );
        // Weapons count as `items`; `residue` lists projectiles only. The caster throws 100 balls,
        // and the last one is still in the air when the run ends.
        assert!(
            report.contains(",\"items\":1,"),
            "nothing may stay behind on an undefined frame: {report}"
        );
    }

    #[test]
    fn audit_reports_sprites_without_a_sheet_cell_and_motionless_effects() {
        let report = audited_fireball(
            3,
            b"<bmp_begin>\nname: Ball\n<bmp_end>\n<frame> 0 stay pic: 7 state: 3005 wait: 5 next: 0 centerx: 10 centery: 10 <frame_end>\n",
        );
        assert!(
            report.contains("\"missing\":[]"),
            "frame 0 exists: {report}"
        );
        assert!(
            report.contains("\"unmapped\":[{\"id\":200,\"frame\":0,\"type\":3,\"pic\":7,"),
            "a file without sheets cannot show pic 7: {report}"
        );
        assert!(
            report.contains("\"residue\":[{\"id\":200,\"frame\":0,\"type\":3,\"count\":"),
            "balls that loop on one frame are still alive at the end: {report}"
        );
    }

    /// Leaves a fighter who turns between two frames alone for `ticks`. In every one of them,
    /// `disturb` may change something. Returns the report.
    fn audited_spin(state: u32, ticks: i32, disturb: impl Fn(i32, &mut WorldState)) -> String {
        let mut host = QaHost::new();
        populate_synthetic_vfs(&mut host);
        let spin = format!(
            "<bmp_begin>\nname: Dog\n<bmp_end>\n\
             <frame> 0 standing state: 0 wait: 5 next: 0 <frame_end>\n\
             <frame> 319 turn state: {state} wait: 0 next: -320 <frame_end>\n\
             <frame> 320 dash state: {state} wait: 1 next: 319 <frame_end>\n"
        );
        host.vfs
            .write_file("data/davis.dat", encrypt_dat(spin.as_bytes()));
        assert_eq!(host.qa_init(0), 5);
        host.qa_duel(11, 1, 1, 80);
        host.world.pool.slots[0].frame_id1 = 320;
        host.qa_audit_begin();
        for tick in 0..ticks {
            disturb(tick, &mut host.world);
            host.qa_ticks(1);
        }
        host.qa_audit_report()
    }

    #[test]
    fn audit_reports_a_fighter_who_goes_round_a_few_frames() {
        let report = audited_spin(15, 2300, |_, _| ());
        assert!(
            report.contains(
                "\"looping\":[{\"id\":11,\"frame\":319,\"type\":0,\"state\":15,\"objects\":1,"
            ),
            "the loop is listed under its lowest frame: {report}"
        );
        let frozen = |report: &str| {
            let (from, to) = (report.find("\"frozen\""), report.find("\"looping\""));
            report[from.unwrap()..to.unwrap()].contains("\"id\":11,")
        };
        assert!(!frozen(&report), "no frame lasts long: {report}");

        let quiet = |report: &str| report.contains("\"looping\":[]");
        let short = audited_spin(15, 1900, |_, _| ());
        assert!(quiet(&short), "it may still end by itself: {short}");
        let walking = audited_spin(1, 2300, |_, _| ());
        assert!(quiet(&walking), "whoever walks can do something: {walking}");
        let hit = audited_spin(15, 2300, |tick, world| {
            if tick == 1200 {
                world.pool.slots[0].hp -= 1;
            }
        });
        assert!(quiet(&hit), "somebody got at the fighter: {hit}");
        let resting = audited_spin(15, 2300, |tick, world| {
            if tick == 300 {
                world.pool.slots[0].wait_counter = -1900;
            }
        });
        assert!(quiet(&resting), "one frame alone is frozen: {resting}");
        assert!(frozen(&resting), "{resting}");
        let fallen = audited_spin(15, 2300, |_, world| world.pool.slots[0].hp = 0);
        assert!(quiet(&fallen), "nobody waits for the fallen: {fallen}");
    }

    #[test]
    fn audit_names_the_former_occupant_of_a_slot() {
        let mut host = QaHost::new();
        populate_synthetic_vfs(&mut host);
        assert_eq!(host.qa_init(0), 5);
        host.qa_duel(11, 1, 1, 300);
        host.qa_audit_begin();
        host.qa_ticks(1);
        host.world.pool.slots[0].file_idx = host.world.pool.slots[1].file_idx;
        host.world.pool.slots[0].frame_id1 = 398;
        host.qa_ticks(1);
        let report = host.qa_audit_report();
        assert!(
            report.contains("\"origins\":{\"replaced:11:"),
            "a slot that changes its object must not look like a frame jump: {report}"
        );
    }

    #[test]
    fn audit_forgets_what_the_previous_match_left_behind() {
        let mut host = QaHost::new();
        populate_synthetic_vfs(&mut host);
        assert_eq!(host.qa_init(0), 5);
        let mut replay = || {
            host.qa_audit_begin();
            host.qa_duel(11, 1, 1, 300);
            host.world.pool.slots[0].frame_id1 = 398;
            host.qa_ticks(50);
            // The duel fixture keeps the world's counters running, so only the findings can match.
            let report = host.qa_audit_report();
            report[report.find("\"missing\"").unwrap()..].to_string()
        };
        let first = replay();
        assert!(
            first.contains("\"objects\":1,\"ticks\":50,"),
            "the fighter must be seen on its undefined frame: {first}"
        );
        assert_eq!(first, replay(), "the same match must give the same report");
    }

    #[test]
    fn audit_lists_stage_enemies_before_allies() {
        let mut host = QaHost::new();
        populate_synthetic_vfs(&mut host);
        assert_eq!(host.qa_init(0), 5);
        host.qa_duel(11, 1, 1, 300);
        host.qa_audit_begin();
        let file = host.world.pool.slots[0].file_idx;
        for slot in 2..60 {
            host.world.pool.exists[slot] = true;
            host.world.pool.slots[slot].file_idx = file;
            host.world.pool.slots[slot].team = 1;
        }
        host.world.pool.slots[59].team = 5;
        let report = host.qa_audit_report();
        let cast = &report[report.find("\"cast\"").unwrap()..];
        let slots: Vec<&str> = cast
            .split("\"slot\":")
            .skip(1)
            .map(|entry| entry.split(',').next().unwrap())
            .collect();
        assert_eq!(slots.len(), 48, "the list stays bounded: {cast}");
        assert_eq!(&slots[..2], ["0", "59"], "{cast}");
    }

    #[test]
    fn audit_stays_quiet_until_it_is_started() {
        let mut host = QaHost::new();
        populate_synthetic_vfs(&mut host);
        assert_eq!(host.qa_init(0), 5);
        host.qa_duel(11, 1, 1, 0);
        host.qa_ticks(20);
        assert!(host
            .qa_audit_report()
            .starts_with("{\"ticks\":0,\"peak\":0,"));
        host.qa_audit_begin();
        host.qa_ticks(20);
        let report = host.qa_audit_report();
        assert!(report.starts_with("{\"ticks\":20,\"peak\":"));
        assert!(
            report.contains("\"cast\":[{\"slot\":0,\"id\":11,\"team\":")
                && report.contains("},{\"slot\":1,\"id\":1,\"team\":"),
            "the final scene must list both fighters: {report}"
        );
    }

    #[test]
    fn a_match_that_goes_on_does_not_end_as_stalled() {
        let mut host = QaHost::new();
        populate_synthetic_vfs(&mut host);
        assert_eq!(host.qa_init(0), 5);
        assert_eq!(host.qa_stage_start(11, 0, 1, 1, 1, 1, 0), 1);
        host.qa_stage_advance(30, 0);
        // The player fell for a tick, and F7 came in the next one.
        host.world.round_counter = 1;
        let report = host.qa_stage_advance(300, 0);
        assert!(report.contains("\"round\":1,"), "the count stays: {report}");
        assert!(report.starts_with("{\"status\":\"running\""), "{report}");
        host.world.round_counter = 144;
        let report = host.qa_stage_advance(300, 0);
        assert!(
            report.starts_with("{\"status\":\"ending-stalled\""),
            "nothing goes on behind the score board: {report}"
        );
    }

    /// Plays the same stage match and returns its audit report. `earlier` plays another one first,
    /// and `change` edits the final state.
    fn audited_stage(earlier: bool, change: impl FnOnce(&mut WorldState)) -> String {
        let mut host = QaHost::new();
        populate_synthetic_vfs(&mut host);
        assert_eq!(host.qa_init(0), 5);
        if earlier {
            assert_eq!(host.qa_stage_start(11, 0, 1, 7, 1, 1, 0), 1);
            host.world.pool.slots[0].frame_id1 = 240;
            host.qa_stage_advance(60, 0);
        }
        assert_eq!(host.qa_stage_start(11, 0, 1, 1, 1, 1, 0), 1);
        host.qa_audit_begin();
        host.qa_stage_advance(90, 0);
        change(&mut host.world);
        host.qa_audit_report()
    }

    #[test]
    fn audit_tells_leftovers_of_an_earlier_match_from_a_different_match() {
        let hash = |report: &str, name: &str| {
            let (_, rest) = report
                .split_once(&format!("\"{name}\":\""))
                .unwrap_or_else(|| panic!("no {name}: {report}"));
            rest[..16].to_string()
        };
        let alone = audited_stage(false, |_| ());
        let live = hash(&alone, "liveHash");
        // A new match frees the slots and keeps what is in them, so only `hash` depends on the past.
        let second = audited_stage(true, |_| ());
        assert_ne!(hash(&second, "hash"), hash(&alone, "hash"));
        assert_eq!(hash(&second, "liveHash"), live);

        // Anything that reached the match itself still counts.
        let hurt = audited_stage(true, |w| w.pool.slots[0].hp -= 1);
        assert_ne!(hash(&hurt, "liveHash"), live);
        let drawn = audited_stage(true, |w| {
            w.rng.next(0, 2);
        });
        assert_ne!(hash(&drawn, "liveHash"), live);
        // So does a fighter who waits in an empty slot for a fusion to end.
        let fused_with_owner = |owner| {
            let report = audited_stage(false, |w| {
                w.pool.slots[0].fusion_state = 1;
                w.pool.slots[0].fusion_partner = Some(ObjSlot(9));
                w.pool.slots[9].owner = owner;
            });
            hash(&report, "liveHash")
        };
        assert_ne!(fused_with_owner(1), fused_with_owner(2));
    }

    fn stage_with_allies(allies: &[i32]) -> QaHost {
        let mut host = QaHost::new();
        populate_synthetic_vfs(&mut host);
        assert_eq!(host.qa_init(0), 5);
        host.qa_stage_allies(allies);
        assert_eq!(host.qa_stage_start(11, 0, 1, 1, 0, 1, 0), 1);
        host
    }

    #[test]
    fn computers_join_the_player_for_one_stage_match() {
        let mut host = stage_with_allies(&[1, 11]);
        let seated = |host: &QaHost, slot: usize| {
            let fighter = &host.world.pool.slots[slot];
            (host.world.pool.exists[slot], fighter.team, fighter.owner)
        };
        assert_eq!(seated(&host, 11), (true, 1, 11));
        assert_eq!(seated(&host, 12), (true, 1, 12));
        assert!(host.world.slots[0].is_human && !host.world.slots[1].is_human);
        let report = host.qa_stage_advance(10, 0);
        for part in [
            "\"team\":[{\"seat\":0,\"slot\":0,\"id\":11,",
            "{\"seat\":1,\"slot\":11,\"id\":1,",
            "{\"seat\":2,\"slot\":12,\"id\":11,",
            "\"boards\":[]",
        ] {
            assert!(report.contains(part), "{part} is missing: {report}");
        }

        // The next match is played alone again, and says nothing about a team.
        assert_eq!(host.qa_stage_start(11, 0, 1, 1, 0, 1, 0), 1);
        assert!(!host.world.pool.exists[11] && !host.world.slots[1].joined);
        assert!(!host.qa_stage_advance(10, 0).contains("\"team\""));

        // So is the one after a computer whom the menu does not offer.
        host.qa_stage_allies(&[99]);
        assert_eq!(host.qa_stage_start(11, 0, 1, 1, 0, 1, 0), -1);
        assert_eq!(host.qa_stage_start(11, 0, 1, 1, 0, 1, 0), 1);
        assert!(!host.world.pool.exists[11]);
    }

    #[test]
    fn a_match_goes_on_until_the_last_computer_falls_and_the_scores_are_up() {
        let mut host = stage_with_allies(&[1]);
        host.qa_stage_advance(5, 0);
        host.world.pool.slots[0].hp = 0;
        let report = host.qa_stage_advance(400, 0);
        assert!(report.contains("\"status\":\"running\""), "{report}");
        assert!(report.contains("\"down\":400,"), "{report}");
        assert_eq!(host.world.round_counter, 0);

        host.world.pool.slots[11].hp = 0;
        let report = host.qa_stage_advance(400, 0);
        assert!(report.contains("\"status\":\"defeat\""), "{report}");
        assert!(report.contains("\"round\":144,"), "{report}");
        let (_, board) = report.split_once("\"boards\":[").expect("a score board");
        assert!(board.contains("\"cleared\":false"), "{board}");
        assert_eq!(board.matches("\"seat\"").count(), 2, "{board}");
        let kills = host.world.pool.slots[11].kills;
        assert!(kills > 0, "the computer went on fighting: {board}");
        assert!(board.contains(&format!("\"kills\":{kills},")), "{board}");
    }

    #[test]
    fn a_score_board_that_stays_up_is_read_again_when_the_chapter_ends() {
        let mut host = stage_with_allies(&[1]);
        host.qa_stage_advance(5, 0);
        host.world.pool.slots[0].hp = 0;
        host.world.pool.slots[11].hp = 0;
        host.qa_stage_advance(110, 0);
        assert!((101..144).contains(&host.world.round_counter));

        // Somebody stands up again: the count stops, and the board stays.
        host.world.pool.slots[11].hp = 500;
        let report = host.qa_stage_advance(30, 0);
        assert!(report.contains("\"status\":\"running\""), "{report}");
        assert!(report.contains("\"boards\":[]"), "{report}");
        assert!(host.stage_run.held_board >= 29, "{report}");

        // The enemies are gone, and the computer walks out, which ends the only chapter.
        host.world.pool.exists[20..].fill(false);
        let report = host.qa_stage_advance(600, 0);
        let (_, boards) = report.split_once("\"boards\":[").expect("score boards");
        assert_eq!(boards.matches("\"cleared\":true").count(), 1, "{report}");
        assert_eq!(boards.matches("\"tick\"").count(), 1, "{report}");
    }

    #[test]
    fn qa_stage_start_advance_and_online_determinism_work() {
        let mut host = QaHost::new();
        populate_synthetic_vfs(&mut host);
        assert_eq!(host.qa_init(0), 5);
        assert_eq!(host.qa_stage_phase_count(0), 1);
        // Not in the character menu, so no player could start with it.
        assert_eq!(host.qa_stage_start(99, 0, 1, 1, 1, 1, 0), -1);
        assert_eq!(host.qa_stage_start(11, 0, 1, 1, 1, 1, 0), 1);

        let snap = host.qa_stage_advance(25, 0);
        assert!(snap.contains("\"ticks\":25"), "stage advance ticks: {snap}");
        assert!(snap.contains("\"stage\":0"), "stage id 0: {snap}");
        assert!(
            snap.contains("\"fastForward\":true"),
            "a match taps F5: {snap}"
        );
        assert!(
            snap.contains("\"f6\":0"),
            "even an assisted one leaves MP limited: {snap}"
        );

        let st = host.build_state_json();
        assert!(st.contains("\"stageMode\":true"));
        assert!(st.contains("\"fighters\":["));

        // Online room deterministic lockstep check between two independent Lf2App hosts
        let mut a = QaHost::new();
        let mut b = QaHost::new();
        populate_synthetic_vfs(&mut a);
        populate_synthetic_vfs(&mut b);
        assert_eq!(a.qa_init(0), 5);
        assert_eq!(b.qa_init(0), 5);
        b.apply_p1_preset(1);
        b.set_master_volume_pct(0);

        let p0 = 1u32 | (1u32 << 16);
        let p1 = 11u32 | (2u32 << 16);
        let slots = [p0, p1, 0, 0, 0, 0, 0, 0];
        assert!(a.online_begin(0, 2, 1, 7, 0, slots));
        assert!(b.online_begin(0, 2, 1, 7, 1, slots));
        assert_eq!(a.online_hash(), b.online_hash());
        assert_ne!(a.online_hash(), 0);
        assert!(!a.reload_edition_assets());
        assert_eq!(a.trigger_p1_frame(60, 1), 0);

        for f in 1..=10u32 {
            assert_eq!(a.online_step(f, [16, 32, 0, 0]), 1);
            assert_eq!(b.online_step(f, [16, 32, 0, 0]), 1);
            assert_eq!(a.online_hash(), b.online_hash());
        }
        a.online_end();
        assert_eq!(a.online_hash(), 0);
    }

    /// What the page calls for files that came from another player.
    #[test]
    fn borrowed_files_go_through_the_c_abi() {
        let check = |path: &str, bytes: &[u8], size: usize| {
            // SAFETY: each pointer and its length belong to the same bytes.
            unsafe {
                lf2_web_check_file(path.as_ptr(), path.len(), bytes.as_ptr(), bytes.len(), size)
            }
        };
        let packed = zstd_frame(b"<object>");
        assert_eq!(check("data/data.txt", b"<object>", 8), 0);
        assert_eq!(check("data/data.txt", &packed, 8), 0);
        assert_eq!(check("data/data.txt", &packed, 7), 1);
        assert_eq!(check("data/data.txt", &packed[..9], 8), 1);
        assert_eq!(check("data/a.dat", &zstd_frame(&packed), packed.len()), 2);
        assert_eq!(check("data/a.bmp", b"<object>", 8), 3);
        for path in ["data/a.lua", "../a.dat", "guest/ntsd/data/a.dat", ""] {
            assert_eq!(check(path, b"<object>", 8), 4, "{path}");
        }
        let sha256 = |bytes: &[u8]| {
            // SAFETY: as above, and the text is copied before anything else is called.
            let text = unsafe { CStr::from_ptr(lf2_web_sha256(bytes.as_ptr(), bytes.len())) };
            text.to_str().unwrap().to_string()
        };
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(sha256(b"abc"), abc);
        assert_eq!(sha256(&packed), lf2_stream::sha256_hex(&packed));

        // SAFETY: a null pointer stands for no bytes.
        let nothing = unsafe { lf2_web_check_file(ptr::null(), 5, ptr::null(), 5, 0) };
        assert_eq!(nothing, 4);

        with_host(|host| {
            populate_synthetic_vfs(host);
            assert_eq!(host.qa_init(0), 5);
        });
        let says =
            |expected: &str| with_host(|host| host.app.build_state_json().contains(expected));
        assert!(says("\"borrowed\":false"));
        lf2_web_set_borrowed(1);
        assert!(says("\"borrowed\":true"));
        assert_eq!(lf2_web_reload_edition(), 1);
        assert!(
            says("\"borrowed\":true"),
            "until the page says something else"
        );
        assert_eq!(lf2_web_quick_stage(1, 100), 0);
        assert!(says("\"inBattle\":false"));
        lf2_web_quick_vs(1, 11, 2);
        with_host(|host| host.app.set_prewarm_enabled(false));
        assert!(says("\"inBattle\":true"), "a versus match is fine");
        assert_eq!(lf2_web_reload_edition(), 1);

        // In a room everything can be played, and nothing changes during a match.
        let slots = [1u32 | 1 << 16, 11 | 1 << 16];
        let begin = || lf2_web_online_begin(1, 0, 1, 7, 0, slots[0], slots[1], 0, 0, 0, 0, 0, 0);
        assert_eq!(begin(), 1);
        assert!(says("\"stageMode\":true"));
        lf2_web_set_borrowed(0);
        assert!(says("\"borrowed\":true"));
        lf2_web_online_end();
        lf2_web_set_borrowed(0);
        assert!(says("\"borrowed\":false"));
        assert_eq!(lf2_web_quick_stage(1, 100), 1);
        assert!(says("\"stageMode\":true"));
    }

    /// Goes through the exports like the page does: three players, of whom this is the second one.
    #[test]
    fn a_rollback_match_of_a_room_goes_through_the_c_abi() {
        const RECORD: usize = 1 + DATAGRAM_BYTES;
        let outcome =
            || unsafe { std::ffi::CStr::from_ptr(lf2_web_rollback_outcome_json()) }.to_str();
        let fighter = |id: u32, team: u32| id | team << 16;
        let [a, b, c] = [fighter(1, 1), fighter(11, 2), fighter(30, 1)];
        with_host(|host| {
            populate_synthetic_vfs(host);
            assert_eq!(host.qa_init(0), 5);
        });
        assert_eq!(lf2_web_rollback_rules(), 1);
        assert_eq!(lf2_web_rollback_phase(), 0);
        assert_eq!(lf2_web_rollback_advance(0.0), 0);
        assert_eq!(lf2_web_rollback_start(), 0);
        let begin =
            |start_hp| lf2_web_rollback_begin_room(0, 2, 1, start_hp, 7, 1, a, b, c, 0, 0, 0, 0, 0);
        assert_eq!(begin(600), 0, "nobody can choose that health");
        assert_eq!(begin(1000), 1);
        assert_eq!(lf2_web_rollback_phase(), 1);
        let start_hash = lf2_web_rollback_start_hash();
        with_host(|host| {
            let world = &host.app.world;
            assert_eq!(start_hash, world.state_hash32());
            assert_eq!(world.pool.slots[1].hp, 1000);
            assert_eq!(world.pool.slots[1].team, 2);
        });
        assert_eq!(lf2_web_rollback_start(), 1);
        assert_eq!(lf2_web_rollback_phase(), 2);
        assert_eq!(lf2_web_rollback_start_hash(), 0, "it has begun");
        assert_eq!(lf2_web_rollback_advance(100.0), 1);

        // One datagram for each of the others. What does not fit waits.
        let mut out = [0xEE; 2 * RECORD];
        unsafe {
            assert_eq!(lf2_web_rollback_take_datagrams(ptr::null_mut(), 99), -22);
            assert_eq!(lf2_web_rollback_take_datagrams(out.as_mut_ptr(), 48), 0);
            let size = RECORD as i32;
            let rest = out[RECORD..].as_mut_ptr();
            assert_eq!(lf2_web_rollback_take_datagrams(rest, RECORD + 9), size);
            assert_eq!(
                lf2_web_rollback_take_datagrams(out.as_mut_ptr(), RECORD),
                size
            );
            assert_eq!(lf2_web_rollback_take_datagrams(out.as_mut_ptr(), RECORD), 0);
        }
        assert_eq!((out[RECORD], out[0]), (0, 2));
        let sent = lf2_net::InputDatagram::decode(&out[1..RECORD]).unwrap();
        assert_eq!((sent.sender_id(), sent.current_tick), (1, 1));

        // The same one could have come from seat 0, but not from another seat than it says.
        let mut data = out[1..RECORD].to_vec();
        data[1] &= 0xF0;
        let receive = |from| unsafe { lf2_web_rollback_receive(from, data.as_ptr(), data.len()) };
        assert_eq!([receive(0), receive(1), receive(2)], [1, 0, 0]);

        assert_eq!(outcome(), Ok("null"));
        lf2_web_rollback_clear_input();
        lf2_web_rollback_end();
        assert_eq!(lf2_web_rollback_phase(), 0);
    }

    #[test]
    fn vfs_c_abi_roundtrip_and_errno_codes() {
        let p = b"/qa/test.bin";
        let d = b"hello-lf2";
        unsafe {
            assert_eq!(lf2_vfs_mkdir(b"/qa".as_ptr(), 3), 0);
            assert_eq!(lf2_vfs_mkdir(b"/qa".as_ptr(), 3), -17);
            assert_eq!(lf2_vfs_write(p.as_ptr(), p.len(), d.as_ptr(), d.len()), 0);
            let len = lf2_vfs_read_len(p.as_ptr(), p.len());
            assert_eq!(len, d.len() as i32);
            let ptr = lf2_vfs_read_ptr(p.as_ptr(), p.len());
            assert!(!ptr.is_null());
            assert_eq!(std::slice::from_raw_parts(ptr, len as usize), d);
            assert_eq!(lf2_vfs_unlink(p.as_ptr(), p.len()), 0);
            assert_eq!(lf2_vfs_read_len(p.as_ptr(), p.len()), -2);
            assert_eq!(lf2_vfs_unlink(p.as_ptr(), p.len()), -2);

            let mem = lf2_vfs_alloc(64);
            assert!(!mem.is_null());
            lf2_vfs_free(mem, 64);
        }
        assert_eq!(lf2_audio_mix_f32(128), 128);
        assert!(!lf2_audio_buf_ptr().is_null());
    }
}
