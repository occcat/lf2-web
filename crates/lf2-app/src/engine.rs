//! Unified 10-Scene LF2 Application Core (`Lf2App`) connecting `MenuRouter`,
//! `render_non_battle_scene`, `WorldState`, `render_battle_world`, `AudioMixer`,
//! `BgmController`, fixed-timestep simulation (`33ms` / `3ms` fast-forward),
//! 7-step hot-reload (`reload_edition_assets`), and the deterministic Online Room Driver.

use crate::asset_query::{
    battle_assets, groups_to_json, room_assets, AssetLayers, BattleQuery, RoomAssets,
};
use crate::battle_render::{
    compute_world_visible_opponents, render_battle_world, BattleRenderConfig,
};
use crate::devices::adopt_controls;
use crate::gpu::GpuState;
use crate::late_files::LateFiles;
use crate::match_sim::{MatchSim, RoomOutcome};
use crate::menu_render::{
    render_non_battle_scene, render_volume_and_notify_osd, LoadingRenderState, MenuRenderContext,
    RecordingNotifyState,
};
use crate::on_demand::OnDemand;
use crate::online::{
    build_online_options_json, compute_online_hash, room_build, room_result, OnlineRoomState,
    RoomSetup, SavedSetup, ROLLBACK_RULES,
};
use crate::present::{active_background, PresentState};
use crate::prewarm::{first_stage_background, BattlePrewarm};
use crate::rollback::{RollbackMatchSession, RollbackTransport, RoomPhase, VisualInterpState};
use crate::scenes::{
    battle_setup::format_battle_formation,
    char_select::START_HP_CHOICES,
    default_fallback_roster,
    demo::{DemoMatch, DEMO_MP},
    net_lobby::SeatWay,
    random_arena, standard_heroes, CharSlotUi, HostAction, SceneId,
};
use crate::state_json::{
    build_human_players_json, serialize_state_json, ArmyJson, ArmyUnitJson, FighterJson,
    OpponentJson, SpawnedSampleJson, StateJsonSnapshot,
};
use crate::stream_mount::PackStagingSession;
use crate::touch::TouchScreen;
use crate::MenuRouter;
use lf2_audio::{bgm_track_filepath, AudioMixer, BgmCommand, TrackedSound};
use lf2_core::{
    ControlConfig, CtrlAction, Edition, GameMode, MemoryVfs, ReplayFrame10, UiSoundId, VirtualKey,
    VisualRng, FACING_LEFT, FACING_RIGHT, MAX_ACCUMULATOR_LAG_MS, MAX_FRAMES, MAX_OBJECTS,
    TICK_STEP_BATTLE_MS,
};
use std::sync::Arc;

use lf2_data::{AssetDb, BackgroundDef, DataError, RosterEntry};
use lf2_gameplay::{
    starting_slot, step_lua_hooks_after_tick, AudioEvent, FrameInput, InputState, LuaTickSnapshot,
    NoopObserver, PlayerSlotConfig, RollbackAudioTrigger, SimObserver, WorldEvent, WorldLuaBridge,
    WorldState, ENGINE_FINGERPRINT,
};
use lf2_lua::{HotReloadManager, HotReloadReport, LuaSandbox, SandboxConfig, SandboxError};
#[cfg(not(target_arch = "wasm32"))]
use lf2_net::UdpTransport;
use lf2_net::{
    GameIdentity, PeerId, RemotePeerConfig, SessionConfig, TickReport, WasmDatagramQueue,
};
use lf2_render::{Lf2Renderer, Software794x550Renderer};
use lf2_stream::{MountedPack, PendingMountQueue, StreamError};

const MENU_MUSIC: &str = "bgm/main.wma";

/// Host-side callback event emitted by [`Lf2App`] for the Web JS bridge or 64-bit Desktop host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostCallbackEvent {
    BgmPlay {
        wma_path: String,
        mp3_path: String,
        volume: i32,
        looping: bool,
    },
    BgmStop,
    BgmPause(bool),
    BgmVolume(i32),
    ShowKateModal,
    OpenOnline,
    ToggleFullscreen,
    /// The player saved the control settings of this edition. The host keeps the text for
    /// [`Lf2App::restore_controls`], and calls [`Lf2App::controls_not_kept`] if it cannot.
    ControlsSaved {
        edition: Edition,
        text: String,
    },
    /// Wait on this UDP port for an opponent. Answered through [`Lf2App::router`]'s `net_lobby`.
    NetHost {
        port: u16,
    },
    /// Ask the host at this address, as the player typed it, for a match.
    NetConnect {
        ip: String,
        port: u16,
    },
    /// Stop waiting for the other player.
    NetCancel,
    /// The player asks something of an online room. Answered through the `net_lobby` as well.
    Room(crate::RoomCommand),
    QuitRequested,
}

/// Complete, zero-`unsafe`, host-agnostic LF2 engine instance driving both WebAssembly and Desktop.
pub struct Lf2App {
    pub vfs: MemoryVfs,
    /// See [`Self::set_edition_index`]. [`Self::edition`] is the one that is being played.
    next_edition: Edition,
    /// See [`Self::set_guests`]. [`Self::guests`] are those that take part now.
    next_guests: Vec<Edition>,
    pub is_web: bool,
    pub db: Option<Arc<AssetDb>>,
    pub manifest_loaded: bool,
    /// Why there is no game data after the last attempt to load an edition.
    pub load_error: Option<DataError>,
    pub fallback_roster: Vec<RosterEntry>,

    pub router: MenuRouter,
    pub world: WorldState,
    /// See [`Self::set_random_seed`].
    rand_state: Option<u32>,
    pub lua: LuaSandbox,
    pub lua_hot_reload: HotReloadManager,
    pub last_lua_error: Option<String>,
    pub mount_queue: Arc<PendingMountQueue>,
    pub pack_staging: Option<PackStagingSession>,
    pub last_pack_error: Option<String>,
    pub renderer: Lf2Renderer,
    /// The current picture, unless a GPU draws it. [`Self::software_picture`] is always current.
    pub sw: Software794x550Renderer,
    pub audio: AudioMixer,

    pub active_bg_id: i32,
    pub round_bg_id: i32,
    pub round_roster: [usize; 8],
    pub frame_counter: u32,
    pub loading_state: LoadingRenderState,
    pub recording_notify: RecordingNotifyState,
    pub(crate) prewarm: BattlePrewarm,
    pub online: OnlineRoomState,
    pub(crate) touch: TouchScreen,
    /// What the host of the game has to tell the player during a room match, with its text color
    /// (red, green, blue). Drawn where a rollback match reports its connection.
    pub room_notice: Option<(String, [u8; 3])>,
    /// How the keys of each player get here during a room match, if there is something to say about
    /// it. Drawn in their panels.
    pub room_ways: [Option<SeatWay>; 8],
    pub rollback: Option<RollbackMatchSession>,
    /// How the last rollback match of a room ended, until the next one begins.
    room_outcome: Option<RoomOutcome>,
    /// The player wants to see the movement between two logic ticks.
    pub(crate) subtick_interpolation: bool,
    pub visual_interp: VisualInterpState,
    pub render_subtick_alpha: f32,
    pub(crate) present: PresentState,
    pub(crate) gpu: GpuState,

    pub last_frame_time_ms: Option<f64>,
    pub accumulator_ms: f64,
    pub quit_requested: bool,
    pub(crate) late_files: LateFiles,
    pub(crate) on_demand: OnDemand,

    pub host_events: Vec<HostCallbackEvent>,
    pub audio_mix_buf: Vec<f32>,
    pub vfs_read_scratch: Vec<u8>,
    pub json_cstr_buf: Vec<u8>,
}

impl Default for Lf2App {
    fn default() -> Self {
        Self::new(Edition::Vanilla, true)
    }
}

/// The side of an object in `slot`. "Independent" fighters are each on their own (`0x00429730`).
const fn battle_team(team: i32, slot: usize) -> u32 {
    match team {
        ..=0 => slot as u32 + 10,
        _ => team as u32,
    }
}

/// Refuses arenas that fighters cannot be kept inside of. A match there would end the game, and the
/// files of other players can say anything.
fn check_arenas(db: &AssetDb) -> Result<(), DataError> {
    // Drinks stay 10 away from both sides.
    let works =
        |arena: &BackgroundDef| arena.width >= 20 && arena.zboundary_min <= arena.zboundary_max;
    match db.backgrounds.iter().find(|arena| !works(arena)) {
        Some(arena) => Err(DataError::Parse(format!(
            "no room for anybody in arena {}",
            arena.id
        ))),
        None => Ok(()),
    }
}

impl Lf2App {
    pub fn new(edition: Edition, is_web: bool) -> Self {
        let mut router = MenuRouter::new(edition, is_web);
        router.apply_p1_key_preset(0, None);
        let mut audio = AudioMixer::new();
        audio.set_master_volume_pct(85);
        let renderer = Lf2Renderer::new();

        Self {
            vfs: MemoryVfs::new(),
            next_edition: edition,
            next_guests: Vec::new(),
            is_web,
            db: None,
            manifest_loaded: false,
            load_error: None,
            fallback_roster: default_fallback_roster(),
            router,
            world: WorldState::new(edition),
            rand_state: None,
            lua: LuaSandbox::new(SandboxConfig::default()),
            lua_hot_reload: HotReloadManager::new(),
            last_lua_error: None,
            mount_queue: Arc::new(PendingMountQueue::new()),
            pack_staging: None,
            last_pack_error: None,
            renderer,
            sw: Software794x550Renderer::new(),
            audio,
            active_bg_id: 99,
            round_bg_id: 99,
            round_roster: [0; 8],
            frame_counter: 0,
            loading_state: LoadingRenderState::new(),
            recording_notify: RecordingNotifyState::new(),
            prewarm: BattlePrewarm::new(),
            online: OnlineRoomState::default(),
            touch: TouchScreen::default(),
            room_notice: None,
            room_ways: [None; 8],
            rollback: None,
            room_outcome: None,
            subtick_interpolation: false,
            visual_interp: VisualInterpState::new(false),
            render_subtick_alpha: 1.0,
            present: PresentState::new(),
            gpu: GpuState::default(),
            last_frame_time_ms: None,
            accumulator_ms: 0.0,
            quit_requested: false,
            late_files: LateFiles::default(),
            on_demand: OnDemand::default(),
            host_events: Vec::with_capacity(16),
            audio_mix_buf: vec![0.0f32; 4096],
            vfs_read_scratch: Vec::new(),
            json_cstr_buf: b"{}\0".to_vec(),
        }
    }

    /// The edition of the menus, the game data and the match. All three always agree, because only
    /// [`Self::load_edition_internal`] changes it.
    #[inline]
    pub fn edition(&self) -> Edition {
        self.router.edition()
    }

    /// The editions whose fighters play along with those of [`Self::edition`].
    pub fn guests(&self) -> impl Iterator<Item = Edition> + '_ {
        let guests = self.db.iter().flat_map(|db| &db.guests);
        guests.map(|guest| guest.edition)
    }

    #[inline]
    pub fn roster(&self) -> &[RosterEntry] {
        self.db
            .as_ref()
            .filter(|db| db.roster.len() > 1)
            .map(|db| db.roster.as_slice())
            .unwrap_or(&self.fallback_roster)
    }

    #[inline]
    pub fn backgrounds(&self) -> &[BackgroundDef] {
        self.db
            .as_ref()
            .map(|db| db.backgrounds.as_slice())
            .unwrap_or(&[])
    }

    #[inline]
    pub fn in_battle(&self) -> bool {
        self.router.scene == SceneId::Battle
    }

    #[inline]
    pub fn is_online(&self) -> bool {
        self.online.active || self.rollback.is_some()
    }

    /// Whether Escape leaves an online match that has no room, because the other player is gone.
    pub fn can_leave_match(&self) -> bool {
        self.rollback.as_ref().is_some_and(|rb| rb.can_leave())
    }

    /// The seat of this computer during a match of a room, whichever way it stays in step.
    fn room_seat(&self) -> Option<usize> {
        if self.online.active {
            return Some(self.online.local as usize);
        }
        let match_of_room = self.rollback.as_ref().filter(|rb| rb.is_room());
        match_of_room.map(|rb| rb.local_slot)
    }

    /// Whether a match of a room is going on, which nothing on this computer may change.
    fn in_room_match(&self) -> bool {
        self.room_seat().is_some()
    }

    /// Makes the random players, maps and menu pictures of this run depend on `seed`. Without it
    /// they are the same in every run, which is what tests want.
    ///
    /// Parity: `WinMain` (`0x0043cf40`) calls `srand(timeGetTime())`, and each "Game Start" of the
    /// main menu (`0x004246b0`) fills the random table from there. The pictures behind the menus
    /// follow the clock too (`0x00423840`). Online matches bring a seed of their own.
    pub fn set_random_seed(&mut self, seed: u32) {
        self.rand_state = Some(seed);
        self.router.visual_rng =
            VisualRng::new(u64::from(seed).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let router = &mut self.router;
        router.title.roll_background(&mut router.visual_rng);
        self.request_redraw();
        self.refill_random_table();
    }

    /// Some matches begin without "Game Start", from a button of the web page for example, so a
    /// new world needs this as well.
    fn refill_random_table(&mut self) {
        if self.is_online() {
            return;
        }
        if let Some(state) = &mut self.rand_state {
            self.world.rng.refill(state);
        }
    }

    /// Enables or disables 120/240Hz sub-tick visual position interpolation (leaves
    /// simulation hitboxes & integer coordinates 100% unchanged).
    #[inline]
    pub fn set_subtick_interpolation(&mut self, enabled: bool) {
        self.subtick_interpolation = enabled;
        // A rollback match softens its corrections even if nothing is drawn between its ticks.
        self.visual_interp.enabled = enabled || self.rollback.is_some();
        self.request_redraw();
        if !enabled {
            self.render_subtick_alpha = 1.0;
        }
        if !self.visual_interp.enabled {
            self.visual_interp.reset();
        }
        if let Some(shown) = &mut self.router.options.interpolation {
            *shown = enabled;
        }
    }

    /// Whether movement is drawn between the ticks, see [`Self::set_subtick_interpolation`].
    #[inline]
    pub fn subtick_interpolation(&self) -> bool {
        self.subtick_interpolation
    }

    /// From now on the page with the controls has a line for it.
    pub fn offer_subtick_interpolation(&mut self) {
        self.router.options.interpolation = Some(self.subtick_interpolation);
    }

    #[inline]
    pub fn is_rollback_active(&self) -> bool {
        self.rollback.is_some()
    }

    /// Stores a UTF-8 string as NUL-terminated bytes in `self.json_cstr_buf`.
    pub fn store_cstr(&mut self, s: &str) -> &[u8] {
        self.json_cstr_buf.clear();
        self.json_cstr_buf.extend_from_slice(s.as_bytes());
        self.json_cstr_buf.push(0);
        &self.json_cstr_buf
    }

    /// Drains all host callback events (BGM commands, Kate modal, Online modal, Fullscreen, Quit).
    pub fn drain_host_events(&mut self) -> Vec<HostCallbackEvent> {
        self.flush_bgm_commands();
        std::mem::take(&mut self.host_events)
    }

    pub fn flush_bgm_commands(&mut self) {
        for cmd in self.audio.bgm.take_commands() {
            match cmd {
                BgmCommand::Play {
                    wma_path,
                    mp3_path,
                    volume,
                    looping,
                } => self.host_events.push(HostCallbackEvent::BgmPlay {
                    wma_path,
                    mp3_path,
                    volume,
                    looping,
                }),
                BgmCommand::Stop => self.host_events.push(HostCallbackEvent::BgmStop),
                BgmCommand::Pause(p) => self.host_events.push(HostCallbackEvent::BgmPause(p)),
                BgmCommand::SetVolume(v) => self.host_events.push(HostCallbackEvent::BgmVolume(v)),
            }
        }
    }

    pub fn play_ui_sound(&mut self, id: UiSoundId) {
        self.ensure_ui_sounds_loaded();
        self.audio.play_ui_sound(id);
    }

    /// 7-step authentic edition asset loader (`app.cpp::reload_edition_assets`).
    ///
    /// Blocked while an online room match is active (`qa_online.cjs`).
    pub fn reload_edition_assets(&mut self) -> bool {
        if self.in_room_match() {
            return false;
        }
        self.load_edition_internal(self.next_edition, true) > 0
    }

    /// Loads `data/data.txt` & `data/stage.dat` for `edition`, returning loaded `.dat` count. The
    /// guests that [`Self::set_guests`] named come with it. If one of them cannot, nothing is loaded.
    ///
    /// Used by both `reload_edition_assets` (with title BGM & initial render) and headless `qa_init`.
    pub fn load_edition_internal(&mut self, edition: Edition, enter_title_with_bgm: bool) -> i32 {
        self.request_redraw();
        // Step 1: Tear down previous audio/textures cleanly
        self.cancel_prewarm();
        self.prewarm.enabled = enter_title_with_bgm;
        self.audio.stop_all();
        self.audio.bgm.stop();
        self.audio.clear_item_sounds();
        self.late_files = LateFiles::default();
        self.on_demand = OnDemand::default();
        self.renderer.cache.set_sliced(Default::default());
        self.renderer.clear_textures();

        // Nothing of the previous edition may stay, even if there are no files to load.
        self.next_edition = edition;
        self.router.edition = edition;
        self.world = WorldState::new(edition);
        self.refill_random_table();
        self.db = None;
        self.manifest_loaded = false;
        self.load_error = None;

        // Step 2: Parse data.txt, all object .dat files, backgrounds, stage.dat, and dynamic roster
        let db = AssetDb::load_from_vfs_with_guests(
            edition,
            &self.vfs,
            "data/data.txt",
            Some("data/stage.dat"),
            &self.next_guests,
        );
        let checked = match db {
            Ok(db) if self.router.mode_select.borrowed => check_arenas(&db).map(|()| db),
            db => db,
        };
        let db = match checked {
            Ok(db) => db,
            Err(err) => {
                self.load_error = Some(err);
                self.flush_bgm_commands();
                return 0;
            }
        };

        // Step 3: Register item sound paths & preload UI/fixed WAVs if present in VFS
        self.audio.set_sound_paths(db.sound_paths.clone());
        self.ensure_ui_sounds_loaded();

        // Step 4: Take the controls the player saved, or control.txt if present, and re-apply P1 preset
        if let Some(saved) = self.router.saved_controls() {
            self.router.control_cfg = saved.clone();
        } else if let Some(raw_ctrl) = self.vfs.read_file("data/control.txt") {
            let text = String::from_utf8_lossy(raw_ctrl);
            if let Ok(parsed) = ControlConfig::parse(&text) {
                self.router.control_cfg = parsed;
            }
        }
        let preset = self.router.p1_preset;
        self.router.apply_p1_key_preset(preset, Some(&self.vfs));

        // Step 5: Set the arena bounds of the new simulation world
        if let Some(bg) = db.backgrounds.first() {
            self.active_bg_id = bg.id;
            self.world.set_background(bg, 0);
        } else {
            self.active_bg_id = 99;
            self.world.set_background(&db.default_arena, 0);
        }

        let loaded_count = db.files.len() as i32;
        self.db = Some(Arc::new(db));
        self.manifest_loaded = true;
        self.lua = LuaSandbox::new(SandboxConfig::default());
        self.last_lua_error = None;
        let mod_count = self.load_vfs_lua_mods() as i32;

        // Step 6 & 7: Enter Title scene, start menu BGM if interactive, and render initial frame
        self.router.change_scene(SceneId::Title, Some(&self.vfs));
        if enter_title_with_bgm {
            self.audio.bgm.play(MENU_MUSIC);
            self.flush_bgm_commands();
            self.render();
        } else {
            self.flush_bgm_commands();
        }
        loaded_count + mod_count
    }

    /// Ensures `self.db` exists (creating an empty [`AssetDb`] for pure-Lua `.dat`-free mods).
    pub fn ensure_db(&mut self) -> &mut AssetDb {
        if self.db.is_none() {
            let db = AssetDb::empty(self.edition());
            self.world.set_background(&db.default_arena, 0);
            self.db = Some(Arc::new(db));
            self.manifest_loaded = true;
        }
        Arc::make_mut(self.db.as_mut().expect("db initialized"))
    }

    /// Synchronizes all Lua entities/stages currently inside `self.lua` into `self.db` and `self.audio`.
    pub fn sync_lua_registry_to_db(&mut self) -> usize {
        if self.lua.registry().entity_count() == 0 && self.lua.registry().stage_count() == 0 {
            return 0;
        }
        if self.db.is_none() {
            let db = AssetDb::empty(self.edition());
            self.world.set_background(&db.default_arena, 0);
            self.db = Some(Arc::new(db));
            self.manifest_loaded = true;
        }
        let synced = {
            let db = Arc::make_mut(self.db.as_mut().expect("db initialized"));
            db.sync_from_lua_sandbox(&self.lua)
        };
        if let Some(db) = self.db.as_ref() {
            self.audio.set_sound_paths(db.sound_paths.clone());
        }
        synced
    }

    /// Scans `mods/**/*.lua` and `data/mods/**/*.lua` in `self.vfs`, executing each in the sandbox
    /// and registering pure-Lua characters/items/projectiles/stages directly into `AssetDb`.
    pub fn load_vfs_lua_mods(&mut self) -> usize {
        let mut lua_paths: Vec<String> = self
            .vfs
            .iter()
            .filter_map(|(path, _)| {
                let lower = path.to_ascii_lowercase();
                if lower.ends_with(".lua")
                    && (lower.starts_with("mods/") || lower.starts_with("data/mods/"))
                {
                    Some(path.to_owned())
                } else {
                    None
                }
            })
            .collect();
        lua_paths.sort();

        let mut loaded = 0usize;
        for path in lua_paths {
            let Some(raw) = self.vfs.read_file(&path) else {
                continue;
            };
            let Ok(src) = std::str::from_utf8(raw) else {
                continue;
            };
            match self.lua.load_script(&path, src) {
                Ok(ids) => loaded += ids.len(),
                Err(err) => {
                    self.last_lua_error = Some(format!("{path}: {err}"));
                }
            }
        }
        if loaded > 0 {
            self.sync_lua_registry_to_db();
        }
        loaded
    }

    /// Compiles every legacy `stage.dat` stage currently in `self.db` into `self.lua`
    /// via `lf2.stage.from_legacy_ir(...)`.
    pub fn compile_legacy_stages_to_lua(&mut self) -> Result<usize, SandboxError> {
        let Some(db) = self.db.as_ref() else {
            return Ok(0);
        };
        db.compile_all_stages_to_lua(&mut self.lua)
    }

    /// Enqueues a Lua script update to be swapped atomically at the next tick boundary.
    pub fn queue_lua_hot_reload(&self, module_name: &str, source: &str) {
        self.lua_hot_reload.queue_reload(module_name, source);
    }

    /// Drains pending Lua hot reloads at a tick boundary, updating `AssetDb` in-place while
    /// preserving live fighter kinematics, HP/MP, `EntityVars`, and `StageVars`.
    pub fn apply_pending_lua_hot_reloads(&mut self) -> HotReloadReport {
        if self.lua_hot_reload.pending_len() == 0 {
            return HotReloadReport::default();
        }
        let active_slots: Vec<u16> = (0..MAX_OBJECTS)
            .filter(|&i| self.world.pool.exists[i])
            .map(|i| i as u16)
            .collect();
        let _ = self.ensure_db();
        let report = {
            let db = self.db.as_ref().expect("db initialized");
            let mut bridge = WorldLuaBridge::new(&mut self.world, db);
            self.lua_hot_reload
                .apply_at_tick_boundary(&mut self.lua, &mut bridge, &active_slots)
        };
        if let Some((name, err)) = report.failed.first() {
            self.last_lua_error = Some(format!("{name}: {err}"));
        } else if report.any_applied() {
            self.last_lua_error = None;
        }
        if report.any_applied() {
            self.sync_lua_registry_to_db();
        }
        report
    }

    /// Evaluates and immediately hot-reloads a Lua mod script into the live engine.
    pub fn eval_lua_mod(&mut self, name: &str, source: &str) -> Result<Vec<String>, SandboxError> {
        if self.in_room_match() {
            return Err(SandboxError::Runtime(
                "hot-reload disabled while online room match is active".into(),
            ));
        }
        self.lua_hot_reload.queue_reload(name, source);
        self.request_redraw();
        let report = self.apply_pending_lua_hot_reloads();
        if let Some((_, err)) = report.failed.into_iter().next() {
            return Err(err);
        }
        Ok(report.reloaded_ids)
    }

    /// Hot-reloads a file already updated inside `self.vfs` (`.lua`, `.bmp`, `.dat`, `.txt`, `.wav`).
    pub fn hot_reload_vfs(&mut self, path: &str) -> Result<usize, String> {
        self.request_redraw();
        let lower = lf2_core::to_lower_posix_path(path);
        if lower.ends_with(".lua") {
            let raw = self
                .vfs
                .read_file(path)
                .ok_or_else(|| format!("VFS file not found: {path}"))?
                .to_vec();
            let src =
                String::from_utf8(raw).map_err(|e| format!("invalid UTF-8 in {path}: {e}"))?;
            let ids = self.eval_lua_mod(path, &src).map_err(|e| e.to_string())?;
            return Ok(ids.len());
        }
        if lower.ends_with(".bmp") {
            let _ = self.renderer.release_texture(&self.vfs, path);
            return Ok(1);
        }
        if lower.ends_with(".wav") {
            if let Some(db) = self.db.as_ref() {
                if let Some(pos) = db.sound_paths.iter().position(|p| p == &lower) {
                    let _ = self.audio.load_sound_from_vfs(&self.vfs, pos as u32, path);
                }
            }
            return Ok(1);
        }
        if (lower.ends_with(".dat") || lower.ends_with(".txt")) && !self.in_room_match() {
            return Ok(usize::from(self.reload_edition_assets()));
        }
        Ok(0)
    }

    // =========================================================================
    // Stage-2 Content-Addressed Streaming Pack Mounting (`lf2-stream`)
    // =========================================================================

    /// Returns the shared tick-boundary [`PendingMountQueue`] handle for background loaders.
    #[inline]
    pub fn mount_queue(&self) -> Arc<PendingMountQueue> {
        Arc::clone(&self.mount_queue)
    }

    /// Begins a progressive pack mount session (`lf2_web_pack_begin`), validating
    /// `pack.json` schema, canonical `manifest_root_sha256`, and all VFS paths.
    pub fn pack_begin(&mut self, manifest_json: &[u8]) -> Result<usize, StreamError> {
        if self.in_room_match() {
            return Err(StreamError::Io(
                "pack mounting disabled while online room match is active".into(),
            ));
        }
        match PackStagingSession::begin(manifest_json) {
            Ok(session) => {
                let count = session.expected_entries();
                self.pack_staging = Some(session);
                self.last_pack_error = None;
                Ok(count)
            }
            Err(err) => {
                self.pack_staging = None;
                self.last_pack_error = Some(err.to_string());
                Err(err)
            }
        }
    }

    /// Pushes one content-addressed wire blob into the active staging session
    /// (`lf2_web_pack_push_blob`), running all 4 security guards before acceptance.
    pub fn pack_push_blob(
        &mut self,
        sha256_hex: &str,
        wire_bytes: &[u8],
    ) -> Result<usize, StreamError> {
        let Some(session) = self.pack_staging.as_mut() else {
            let err =
                StreamError::Codec("no active pack staging session; call pack_begin first".into());
            self.last_pack_error = Some(err.to_string());
            return Err(err);
        };
        match session.push_blob(sha256_hex, wire_bytes) {
            Ok(n) => Ok(n),
            Err(err) => {
                self.last_pack_error = Some(err.to_string());
                Err(err)
            }
        }
    }

    /// Finalizes the active staging session (`lf2_web_pack_commit`), verifying all blobs
    /// are present, swapping into the `ArcSwap` mount DB, and hot-registering all VFS/sprite/
    /// sound/Lua assets atomically into the live engine.
    pub fn pack_commit(&mut self) -> Result<String, StreamError> {
        let Some(session) = self.pack_staging.take() else {
            let err = StreamError::Codec("no active pack staging session to commit".into());
            self.last_pack_error = Some(err.to_string());
            return Err(err);
        };
        let pack = match session.commit() {
            Ok(p) => p,
            Err(err) => {
                self.last_pack_error = Some(err.to_string());
                return Err(err);
            }
        };
        let pack_id = pack.pack_id.clone();
        self.mount_queue.enqueue(pack);
        let _ = self.apply_pending_mounted_packs();
        self.last_pack_error = None;
        Ok(pack_id)
    }

    /// Drains any background-verified packs from [`Self::mount_queue`] at a tick boundary,
    /// swaps `ArcSwap<MountedAssetDb>`, writes decoded assets to `MemoryVfs`, invalidates
    /// updated BMP textures, registers WAV SFX, and hot-mounts Lua characters/items/stages
    /// into `AssetDb` & the selectable roster with zero dropped frames.
    pub fn apply_pending_mounted_packs(&mut self) -> Vec<String> {
        let mounted_ids = self.mount_queue.drain_and_swap();
        if mounted_ids.is_empty() {
            return mounted_ids;
        }
        self.request_redraw();
        let packs: Vec<Arc<MountedPack>> = {
            let snap = self.mount_queue.snapshot();
            mounted_ids
                .iter()
                .filter_map(|id| snap.get_pack(id).cloned())
                .collect()
        };

        let mut any_lua = false;
        for pack in &packs {
            let mut paths: Vec<&String> = pack.assets.keys().collect();
            paths.sort();
            for path in paths {
                let asset = &pack.assets[path];
                self.vfs.write_file(path, asset.bytes.clone());
                if path.ends_with(".bmp") {
                    let _ = self.renderer.release_texture(&self.vfs, path);
                } else if path.ends_with(".wav") {
                    let sid = self.ensure_db().intern_sound_path(path);
                    if sid >= 0 {
                        self.audio.register_sound_path(sid as u32, path);
                        let _ = self.audio.load_sound_from_vfs(&self.vfs, sid as u32, path);
                    }
                }
            }

            let mut lua_paths: Vec<&String> = pack.lua_scripts.keys().collect();
            lua_paths.sort();
            for lp in lua_paths {
                let src = &pack.lua_scripts[lp];
                match self.lua.load_script(lp, src) {
                    Ok(_) => any_lua = true,
                    Err(err) => {
                        self.last_lua_error = Some(format!("{lp}: {err}"));
                    }
                }
            }
        }

        if any_lua {
            self.sync_lua_registry_to_db();
        }
        mounted_ids
    }

    /// Standard `main()` entry point invoked by `web/lf2_loader.js` and `lf2-desktop`.
    pub fn startup(&mut self) -> i32 {
        let _ = self.reload_edition_assets();
        if !self.manifest_loaded {
            let _ = self.load_vfs_lua_mods();
            self.router.change_scene(SceneId::Title, Some(&self.vfs));
            self.render();
        }
        0
    }

    // =========================================================================
    // Input & Web Control Bridge (25 lf2_web_* methods)
    // =========================================================================

    /// Chooses the edition for the next [`Self::startup`] or [`Self::reload_edition_assets`]. Until
    /// then the loaded one stays in use.
    pub fn set_edition_index(&mut self, idx: i32) {
        if !self.in_room_match() {
            self.next_edition = Edition::from_index(idx);
        }
    }

    /// Chooses the editions whose fighters play along, for the next loading of an edition and all
    /// after it. `keys` are their names as [`Edition::as_str`] gives them, with commas between them,
    /// or empty for none. Names that nobody has are skipped. Returns how many guests that makes.
    ///
    /// Their files have to be under `guest/<edition>/` by then, see [`lf2_data::guest_path`].
    pub fn set_guests(&mut self, keys: &str) -> usize {
        if !self.in_room_match() {
            let keys = keys.split(',').map(str::trim);
            self.next_guests = keys.filter_map(Edition::from_key).collect();
        }
        self.next_guests.len()
    }

    /// Says whether the files of the edition came from other players, for now and until the next call.
    /// The host says it before each loading. Stages of a borrowed edition, survival included, can
    /// then only be played in an online room. Guests do not count: what matters is the edition.
    pub fn set_borrowed(&mut self, borrowed: bool) {
        if !self.in_room_match() {
            self.router.mode_select.borrowed = borrowed;
        }
    }

    pub fn apply_p1_preset(&mut self, preset_id: i32) {
        if self.in_room_match() {
            return;
        }
        self.router.apply_p1_key_preset(preset_id, Some(&self.vfs));
        self.request_redraw();
    }

    /// Goes back to the control settings that the player saved in the loaded edition, as the host
    /// kept them. Damaged text changes nothing. The title screen says so.
    pub fn restore_controls(&mut self, text: &str) -> bool {
        self.request_redraw();
        match ControlConfig::parse_saved(text) {
            Ok(mut cfg) => {
                adopt_controls(&mut cfg);
                self.router.save_controls(cfg);
                true
            }
            Err(_) => {
                let notice = "Your saved controls cannot be read. The default controls are in use.";
                self.router.title.notice = Some(notice);
                false
            }
        }
    }

    /// The host has no place for the control settings that were just saved.
    pub fn controls_not_kept(&mut self) {
        let notice = "Your controls could not be stored. They are lost when you close the game.";
        self.router.title.notice = Some(notice);
        self.request_redraw();
    }

    pub fn set_master_volume_pct(&mut self, pct: i32) {
        let clamped = pct.clamp(0, 100);
        self.router.input.set_master_volume_pct(clamped);
        self.audio.set_master_volume_pct(clamped);
        self.flush_bgm_commands();
        self.request_redraw();
    }

    pub fn master_volume_pct(&self) -> i32 {
        self.router.input.master_volume_pct()
    }

    pub fn set_sprite_smoothing(&mut self, enabled: bool) {
        if self.prewarm.enabled && (self.in_battle() || self.is_prewarming()) {
            self.renderer.cache.switch_sprite_smoothing(enabled);
        } else {
            self.renderer.set_sprite_smoothing(enabled);
        }
        self.request_redraw();
    }

    /// Toggles matching the 16-bit ground fill to the tiles over it (render only).
    pub fn set_ground_blend(&mut self, enabled: bool) {
        self.renderer.set_ground_blend(enabled);
        self.request_redraw();
    }

    pub fn set_clean_bgm(&mut self, enabled: bool) {
        self.audio.set_clean_kate_bgm_mode(enabled);
    }

    pub fn toggle_hitbox_debug(&mut self) -> bool {
        let next = !self.router.input.frame_debugger_active;
        self.router.input.frame_debugger_active = next;
        self.renderer.set_hitbox_debug(next);
        self.request_redraw();
        next
    }

    pub fn unlock_lf2net(&mut self) {
        if self.in_room_match() {
            return;
        }
        self.router.input.cheat_lf2net = true;
        self.router.input.cheat_herofighter = true;
        self.world.cheat_lf2net = true;
        self.world.cheat_herofighter = true;
        self.request_redraw();
    }

    pub fn test_sound(&mut self) -> i32 {
        self.ensure_ui_sounds_loaded();
        if self.master_volume_pct() == 0 {
            self.set_master_volume_pct(85);
        }
        self.audio.set_mute(false);
        self.audio.play_ui_sound(UiSoundId::Ok);
        self.audio.active_channel_count() as i32
    }

    pub fn refill_mp(&mut self) {
        if self.in_room_match() {
            return;
        }
        let fighters: Vec<usize> = self.world.starters().collect();
        for slot in fighters {
            let o = &mut self.world.pool.slots[slot];
            // As much as the fighter can have, which is more than 500 after a match option.
            let full = o.max_hp.max(500);
            if o.hp > 0 && o.hp < full {
                o.hp = full;
                o.dark_hp = full;
            }
            o.mp = 500;
        }
        self.play_ui_sound(UiSoundId::Join);
        self.request_redraw();
    }

    /// Safe validated P1 frame trigger (`main_web.cpp::lf2_web_trigger_p1_frame`). If the first
    /// player does not take part, it is the next one who does.
    pub fn trigger_p1_frame(&mut self, frame_id: i32, facing: i32) -> i32 {
        if self.in_room_match() {
            return 0;
        }
        let Some(db) = self.db.as_ref() else {
            return 0;
        };
        let Some(slot) = self
            .world
            .starters()
            .find(|&slot| self.world.human_seat_in_slot(slot).is_some())
        else {
            return 0;
        };
        let fidx = self.world.pool.slots[slot].file_idx;
        let Some(file) = db.file(fidx) else {
            return 0;
        };
        let o = &self.world.pool.slots[slot];
        let actively_caught = (o.frame_id1 as usize) < MAX_FRAMES
            && file
                .frames
                .get(o.frame_id1 as usize)
                .is_some_and(|fr| fr.cpoint.kind == 2);
        if o.hp <= 0 || o.weapon_type == 2 || actively_caught {
            return -2;
        }

        let is_safe_chain = |start_f: i32| -> bool {
            if !(0..=399).contains(&start_f) {
                return false;
            }
            let mut cur = start_f;
            for _ in 0..8 {
                if !(0..=399).contains(&cur) {
                    return false;
                }
                let Some(cf) = file.frames.get(cur as usize) else {
                    return false;
                };
                if cf.state == 9998 {
                    return false;
                }
                if cf.state == 9995
                    || (4000..5000).contains(&cf.state)
                    || (8000..9000).contains(&cf.state)
                {
                    return true;
                }
                let nxt = cf.next.abs();
                if nxt == 0 || nxt == 999 || nxt == cur {
                    return true;
                }
                if nxt > 399 {
                    return false;
                }
                cur = nxt;
            }
            true
        };

        let mut chosen = frame_id;
        if !is_safe_chain(chosen) {
            let f0 = file.frames.get(0);
            let mut candidates = [0i32; 17];
            if let Some(f0) = f0 {
                candidates[0] = f0.hit_fa as i32;
                candidates[1] = f0.hit_ua as i32;
                candidates[2] = f0.hit_da as i32;
                candidates[3] = f0.hit_fj as i32;
                candidates[4] = f0.hit_uj as i32;
                candidates[5] = f0.hit_dj as i32;
                candidates[6] = f0.hit_ja as i32;
            }
            let fallbacks = [240, 235, 250, 260, 270, 280, 290, 300, 60];
            candidates[7..16].copy_from_slice(&fallbacks);
            candidates[16] = 0;

            chosen = -1;
            for cand in candidates {
                if cand > 0 && is_safe_chain(cand) {
                    chosen = cand;
                    break;
                }
            }
            if chosen < 0 {
                return -1;
            }
        }

        let o = &mut self.world.pool.slots[slot];
        o.mp = 500;
        if o.hp < 200 {
            o.hp = o.max_hp.max(500);
            o.dark_hp = o.hp;
        }
        if facing == 0 || facing == 1 {
            o.facing = facing as u8;
        }
        o.frame_id1 = chosen as u32;
        o.wait_counter = 0;
        self.request_redraw();
        1
    }

    /// Whether the player is typing an address or a room number in the lobby, so that the host of
    /// the game should take the keys of a paste for one. Everywhere else they are keys to play
    /// with.
    pub fn takes_text(&self) -> bool {
        !self.is_online() && self.router.takes_text()
    }

    /// Text that the player pastes into what [`Self::takes_text`] is about. It is ignored
    /// everywhere else.
    pub fn paste_text(&mut self, text: &str) {
        if !self.is_online() && self.router.paste_text(text) {
            self.request_redraw();
        }
    }

    pub fn send_vk_down(&mut self, vk: u8) {
        self.router.input.devices.is_touching = false;
        if self.is_online() {
            let before = self.battle_key_overlays();
            self.router.input.on_device_key(vk);
            self.sync_device_settings();
            if before != self.battle_key_overlays() {
                self.request_redraw();
            }
        }
        let p1_keys = self.online_keys();
        if let Some(rb) = self.rollback.as_mut() {
            rb.on_local_key(vk, true, &p1_keys);
            if vk == VirtualKey::Escape.as_u8() && rb.can_leave() {
                self.rollback_end();
            }
            return;
        }
        if self.online.active {
            self.online.on_local_key(vk, true, &p1_keys);
            return;
        }
        if self.leave_waiting_match(vk) {
            return;
        }
        let shift = self.router.input.is_key_down(VirtualKey::Shift.as_u8());
        let before = self.battle_key_overlays();
        let acts = self.router.on_key_down(vk, shift, false);
        self.sync_input_side_effects();
        self.handle_host_actions(&acts);
        // In battle, keys show up with the next logic tick except for F10 and the volume OSD.
        // Redrawing on every key-repeat event there would only waste work.
        if !self.in_battle() || before != self.battle_key_overlays() {
            self.request_redraw();
        }
    }

    /// Everything a key press changes on the battle screen without waiting for a logic tick.
    fn battle_key_overlays(&self) -> (bool, bool, i32) {
        let input = &self.router.input;
        (
            input.frame_debugger_active,
            input.volume_display_timer > 0,
            input.master_volume_pct(),
        )
    }

    pub fn send_vk_up(&mut self, vk: u8) {
        let p1_keys = self.online_keys();
        if let Some(rb) = self.rollback.as_mut() {
            rb.on_local_key(vk, false, &p1_keys);
            return;
        }
        if self.online.active {
            self.online.on_local_key(vk, false, &p1_keys);
            return;
        }
        self.router.on_key_up(vk);
    }

    pub fn set_mouse(&mut self, x: i32, y: i32, buttons: u32) {
        if self.in_room_match() {
            return;
        }
        let (x, y) = (x as i16, y as i16);
        // Only the menu scenes draw the cursor.
        if !self.in_battle() && (x, y) != (self.router.input.mouse_x, self.router.input.mouse_y) {
            self.request_redraw();
        }
        self.router.input.on_mouse_move(x, y);
        self.router.input.on_mouse_left((buttons & 1) != 0);
        self.router.input.on_mouse_right((buttons & 2) != 0);
    }

    pub fn reset_input(&mut self) {
        self.router.input.reset();
        self.request_redraw();
    }

    fn sync_input_side_effects(&mut self) {
        // Mirror cheat unlocks & F10 debugger & F11/F12 volume changes from MenuRouter::input
        self.world.cheat_lf2net = self.router.input.cheat_lf2net;
        self.world.cheat_herofighter = self.router.input.cheat_herofighter;
        self.sync_device_settings();
    }

    /// The part of [`Self::sync_input_side_effects`] that leaves the match alone.
    fn sync_device_settings(&mut self) {
        self.renderer
            .set_hitbox_debug(self.router.input.frame_debugger_active);
        let pct = self.router.input.master_volume_pct();
        if (self.audio.master_volume() * 100) / lf2_audio::MIX_MAX_VOLUME != pct
            || self.audio.bgm.volume() != pct
        {
            self.audio.set_master_volume_pct(pct);
            self.flush_bgm_commands();
        }
    }

    pub fn roster_index_for_id(&self, id: i32) -> Option<usize> {
        if id < 0 {
            return None;
        }
        let uid = id as u32;
        self.roster()
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, e)| e.id == uid)
            .map(|(i, _)| i)
    }

    pub fn quick_vs(&mut self, p1_char_id: i32, p2_char_id: i32, bg_id: i32) {
        if self.in_room_match() || self.db.is_none() {
            return;
        }
        self.ensure_ui_sounds_loaded();
        self.unlock_lf2net();

        for slot in &mut self.router.char_select.slots {
            *slot = CharSlotUi::default();
        }
        let r1 = self.roster_index_for_id(p1_char_id).unwrap_or(1);
        let r2 = self.roster_index_for_id(p2_char_id).unwrap_or(1);
        self.router.char_select.slots[0] = CharSlotUi {
            joined: true,
            is_human: true,
            is_ready: true,
            roster_idx: r1,
            team: 1,
        };
        self.router.char_select.slots[1] = CharSlotUi {
            joined: true,
            is_human: false,
            is_ready: true,
            roster_idx: r2,
            team: 2,
        };
        self.router.char_select.selected_mode = GameMode::Vs;
        self.router.char_select.selected_bg_id = bg_id;
        self.enter_battle_from_loading(false);
    }

    /// Starts a stage right away. Returns `false` if that is not possible now, as with a borrowed
    /// edition, see [`Self::set_borrowed`].
    pub fn quick_stage(&mut self, p1_char_id: i32, stage_choice: i32) -> bool {
        let closed = self.router.mode_select.is_closed(GameMode::Stage);
        if self.in_room_match() || self.db.is_none() || closed {
            return false;
        }
        self.ensure_ui_sounds_loaded();
        self.unlock_lf2net();

        for slot in &mut self.router.char_select.slots {
            *slot = CharSlotUi::default();
        }
        let r1 = self.roster_index_for_id(p1_char_id).unwrap_or(1);
        self.router.char_select.slots[0] = CharSlotUi {
            joined: true,
            is_human: true,
            is_ready: true,
            roster_idx: r1,
            team: 1,
        };
        self.router.char_select.selected_mode = GameMode::Stage;
        self.router.char_select.selected_stage_choice = stage_choice;
        self.enter_battle_from_loading(false);
        true
    }

    /// True when local F7 post-round rematch is permitted (`tools/apply_rematch_patches.py`).
    pub fn can_rematch(&self) -> bool {
        self.in_battle()
            && self.world.round_counter > 0
            && self.world.round_counter < 350
            && matches!(self.world.mode, GameMode::Vs | GameMode::Stage)
            && !self.in_room_match()
            && self.world.can_use_battle_helpers()
            && self.world.fkey_state < 2
    }

    // =========================================================================
    // Match Initialization (`app.cpp::update_loading`)
    // =========================================================================

    pub fn enter_battle_from_loading(&mut self, rematch: bool) {
        let Some(db) = self.db.clone() else {
            return;
        };

        self.request_redraw();
        // Positions remembered from the previous match must not pull the new one around.
        self.visual_interp.reset();

        let selected_mode = self.router.char_select.selected_mode;
        let selected_bg_id = self.router.char_select.selected_bg_id;
        let selected_stage_choice = self.router.char_select.selected_stage_choice;
        let difficulty = self.router.char_select.difficulty;
        // Only a versus match lets the players choose how much health they start with.
        let start_hp = match selected_mode {
            GameMode::Vs => self.router.char_select.start_hp,
            _ => 500,
        };

        self.world.reset_match();
        self.world.mode = selected_mode;
        self.world.difficulty = difficulty;
        self.world.cheat_lf2net = self.router.input.cheat_lf2net;
        self.world.cheat_herofighter = self.router.input.cheat_herofighter;
        self.world.slots = [PlayerSlotConfig::default(); 8];

        let demo = (selected_mode == GameMode::Demo).then(|| {
            let slots = &mut self.router.char_select.slots;
            let last_fighters = slots.map(|slot| slot.roster_idx);
            let demo = DemoMatch::draw(&mut self.world.rng, &db, last_fighters);
            *slots = demo.slots;
            demo
        });

        // Choose arena background (rematch preserves prior rolled bg; Random -1 -> id lookup -> Arena 99)
        let mut chosen_bg_id = if rematch {
            self.round_bg_id
        } else {
            demo.as_ref().map_or(selected_bg_id, |demo| demo.bg_id)
        };
        if chosen_bg_id == -1 && !db.backgrounds.is_empty() {
            chosen_bg_id = random_arena(&mut self.world.rng, &db).id;
        }
        self.round_bg_id = chosen_bg_id;

        let (bg_def, bg_idx) = if let Some((idx, bg)) = db
            .backgrounds
            .iter()
            .enumerate()
            .find(|(_, b)| b.id == chosen_bg_id)
        {
            (bg.clone(), idx)
        } else if chosen_bg_id == 99 || db.backgrounds.is_empty() {
            (db.default_arena.clone(), 0)
        } else {
            (db.backgrounds[0].clone(), 0)
        };
        self.active_bg_id = bg_def.id;
        self.world.set_background(&bg_def, bg_idx);

        // In Stage mode, select stage background BEFORE spawning fighters so z_mid matches stage BG
        let mut stage_id_to_start: Option<u32> = None;
        if selected_mode == GameMode::Stage {
            let mut stage_id = if selected_stage_choice >= 100 {
                (selected_stage_choice - 100) as u32
            } else {
                (selected_stage_choice.clamp(0, 5) * 10) as u32
            };
            if stage_id == 0 && db.stages.get(0).is_none() && db.stages.get(1).is_some() {
                stage_id = 1;
            }
            if let Some((bg_idx, bg)) = first_stage_background(&db, stage_id) {
                self.active_bg_id = bg.id;
                self.world.set_background(bg, bg_idx);
            }
            stage_id_to_start = Some(stage_id);
        }

        let z_mid = (self.world.bg_zmin + self.world.bg_zmax) / 2;
        let roster = db.roster.as_slice();
        let std_heroes = standard_heroes(roster);

        // Left behind if the player went from a championship straight to another match.
        if !matches!(selected_mode, GameMode::OneOnOne | GameMode::TwoOnTwo) {
            self.world.tournament_active_match = None;
        }

        let mut num_fighters = 0usize;
        for i in 0..8usize {
            let ui_slot = self.router.char_select.slots[i];
            if !ui_slot.joined {
                continue;
            }
            let mut r_idx = if rematch {
                self.round_roster[i]
            } else {
                ui_slot.roster_idx
            };
            if r_idx == 0 || r_idx >= roster.len() {
                r_idx = if !std_heroes.is_empty() {
                    let pick = self
                        .world
                        .rng
                        .next(0xd9 + i as u32, std_heroes.len() as i32)
                        .max(0) as usize;
                    std_heroes[pick % std_heroes.len()]
                } else {
                    1.min(roster.len().saturating_sub(1))
                };
            }
            self.round_roster[i] = r_idx;
            let Some(entry) = roster.get(r_idx) else {
                continue;
            };
            let Some((fidx, file)) = db.file_by_id(entry.id) else {
                continue;
            };

            let (x, z, facing) = if matches!(selected_mode, GameMode::Vs | GameMode::Stage) {
                let (draw_x, draw_z) = if ui_slot.is_human {
                    (0xdd, 0xde)
                } else {
                    (0xdb, 0xdc)
                };
                let world = &mut self.world;
                let x = world.bg_width / 4 + world.rng.next(draw_x, world.bg_width / 2);
                let depth = world.bg_zmax - world.bg_zmin;
                let z = world.bg_zmin + world.rng.next(draw_z, depth);
                (x, z, FACING_RIGHT)
            } else if num_fighters == 0 {
                (250, z_mid - 20, FACING_RIGHT)
            } else {
                let z = z_mid
                    + if num_fighters.is_multiple_of(2) {
                        -20
                    } else {
                        20
                    };
                (320 + num_fighters as i32 * 130, z, FACING_LEFT)
            };
            let (x, z, facing, mp) = match &demo {
                Some(demo) => (
                    demo.positions[i].0,
                    demo.positions[i].1,
                    FACING_RIGHT,
                    DEMO_MP,
                ),
                None if selected_mode == GameMode::Vs => (x, z, facing, 200),
                None => (x, z, facing, 500),
            };

            // Everyone comes to a championship match as the last one left them.
            let contestant = self.world.tournament_active_match.as_ref();
            let contestant = contestant.and_then(|m| m.seats[i]);
            let hp = contestant.map_or(start_hp, |seat| {
                self.world.tournament_mgr.contestants[seat.contestant as usize].hp
            });

            let slot = starting_slot(i, ui_slot.is_human);
            let obj = &mut self.world.pool.slots[slot];
            obj.reset();
            obj.file_idx = fidx;
            obj.weapon_hp = file.weapon_hp;
            obj.team = battle_team(ui_slot.team, slot);
            obj.owner = slot as i32;
            obj.hp = hp;
            obj.dark_hp = hp;
            obj.max_hp = hp;
            obj.transformed_to_id = contestant.map_or(-1, |seat| seat.transformed_to_id);
            obj.mp = mp;
            obj.blink_time = 75;
            obj.x = x;
            obj.y = 0;
            obj.z = z;
            obj.x_position = f64::from(x);
            obj.y_position = 0.0;
            obj.z_position = f64::from(z);
            obj.facing = facing;
            obj.frame_id1 = 0;

            self.world.pool.exists[slot] = true;
            self.world.slots[i] = PlayerSlotConfig {
                joined: true,
                is_human: ui_slot.is_human,
                char_id: entry.id,
                team: battle_team(ui_slot.team, slot),
            };
            num_fighters += 1;
        }

        if selected_mode == GameMode::Battle {
            self.deploy_armies(&db);
        }

        // On a stage they all enter from the left. The draws go by slot, so humans come first.
        if selected_mode == GameMode::Stage {
            let fighters: Vec<usize> = self.world.starters().collect();
            for slot in fighters {
                let fighter = &mut self.world.pool.slots[slot];
                fighter.x = 50 + self.world.rng.next(0xdf, 30);
                fighter.x_position = f64::from(fighter.x);
            }
        }

        self.world.camera_x = 0;
        self.world.camera_vx = 0;
        self.audio.set_camera_x(0);

        if let Some(stage_id) = stage_id_to_start {
            self.world.start_stage(stage_id);
            if !self.world.stage_has_own_music(&db, stage_id) {
                self.audio.bgm.on_stage_start((stage_id / 10 + 1) as i32);
            }
        } else if let Some(demo) = demo {
            self.audio.bgm.play(bgm_track_filepath(demo.music));
        } else {
            let lot = self.router.visual_rng.next_u32();
            self.audio.bgm.play_choice(lot);
        }

        self.router.scene = SceneId::Battle;
        self.router.input.clear_fkey_latches();
        self.flush_bgm_commands();
        self.begin_battle_prewarm();
    }

    /// Starts a battle with what the setup page says (`0x00438b40`): the leaders wait at both ends
    /// of the arena, and their men come in behind them.
    fn deploy_armies(&mut self, db: &AssetDb) {
        const LEADER_MP: i32 = 200;
        const EDGE_DISTANCE: i32 = 100;

        self.router.battle_setup.prepare(db.edition);
        let armies = self.router.battle_setup.deployment();
        let world = &mut self.world;
        let depth = world.bg_zmax - world.bg_zmin;
        for seat in 0..world.slots.len() {
            let is_human = world.slots[seat].is_human;
            let slot = starting_slot(seat, is_human);
            if !world.pool.exists[slot] {
                continue;
            }
            let draw = if is_human { 0x127 } else { 0x125 };
            let leader = &mut world.pool.slots[slot];
            (leader.x, leader.armor_multiplier) = if leader.team == 1 {
                (EDGE_DISTANCE, armies.team1_defense as u32)
            } else {
                (world.bg_width - EDGE_DISTANCE, armies.team2_defense as u32)
            };
            leader.z = world.bg_zmin + world.rng.next(draw, depth);
            leader.x_position = f64::from(leader.x);
            leader.z_position = f64::from(leader.z);
            leader.facing = FACING_RIGHT;
            leader.mp = LEADER_MP;
            leader.player_index = leader.team as i32;
        }
        world.battle_hud_ctx = armies;
    }

    /// Leaves the match for the choice of the mode, which is the main menu of the original.
    pub fn return_to_menu(&mut self) {
        self.return_to(SceneId::ModeSelect);
    }

    /// Leaves the match for a page that has the music of the menu.
    pub(crate) fn return_to(&mut self, page: SceneId) {
        self.close_match();
        self.router.change_scene(page, Some(&self.vfs));
        self.audio.bgm.play(MENU_MUSIC);
        self.flush_bgm_commands();
    }

    fn close_match(&mut self) {
        self.cancel_prewarm();
        self.world.reset_match();
        self.audio.stop_all();
        self.audio.set_kate_bgm_paused(false);
        self.audio.bgm.set_paused(false);
        // The key that closed the score board must not choose something on the next page as well, not
        // even if it repeats because it is still down. The original forgets all keys at this point
        // (`0x00431c70`).
        self.router.input.ignore_held_menu_keys();
        self.request_redraw();
    }

    /// Where the players go once their match is over (`0x0041bc90`). Where they set it up, everybody
    /// is still in their seats, and the music of the match goes on. A stage may have played its own
    /// as a sound, which ends with the match and leaves nothing to go on. The music of the menu
    /// follows then, as on every other page.
    fn leave_finished_match(&mut self, next: SceneId) {
        if !matches!(next, SceneId::BattleSetup | SceneId::CharSelect) {
            return self.return_to(next);
        }
        if self.world.mode == GameMode::Stage {
            // The options name the stage that the players got to.
            let chapter = self.world.stage_runtime.current_stage_id / 10;
            self.router.char_select.selected_stage_choice = chapter as i32;
        }
        self.close_match();
        if self.audio.bgm.wma_path().is_empty() {
            self.audio.bgm.play(MENU_MUSIC);
        }
        self.router.input.clear_fkey_latches();
        self.router.scene = next;
        let mouse = (self.router.input.mouse_x, self.router.input.mouse_y);
        self.router.battle_setup.resume(mouse);
        (self.router.char_select).show_options(crate::MatchOption::Fight, mouse);
        self.flush_bgm_commands();
    }

    /// Follows one demo with another, as the original does until a player leaves (`0x00429730`).
    fn start_next_demo(&mut self) {
        // The speed that F5 chose stays.
        let fast_forward = self.world.fast_forward;
        self.audio.stop_all();
        self.reset_bg_anim();
        self.enter_battle_from_loading(false);
        self.world.fast_forward = fast_forward;
    }

    // =========================================================================
    // Online Room Driver (8 lf2_web_online_* methods)
    // =========================================================================

    pub fn online_options_json(&self) -> String {
        if !self.manifest_loaded {
            return "{}".to_string();
        }
        let Some(db) = self.db.as_ref() else {
            return "{}".to_string();
        };
        build_online_options_json(db)
    }

    /// What a room compares before it lets this client in, see [`room_build`].
    pub fn online_build(&self) -> String {
        room_build(self.game_identity())
    }

    /// The files that may arrive after the title screen, see [`AssetLayers`].
    pub fn asset_layers_json(&self) -> String {
        let layers = self.db.as_ref().map(|db| AssetLayers::compute(db));
        layers.unwrap_or_default().to_json()
    }

    /// The files of a match in the order it needs them, see [`battle_assets`]. `objects` are ids
    /// with commas between them. A negative `arena` or `stage` stands for none.
    pub fn battle_assets_json(
        &self,
        objects: &str,
        arena: i32,
        stage: i32,
        first_wave: i32,
    ) -> String {
        let query = BattleQuery {
            objects: (objects.split(','))
                .filter_map(|id| id.trim().parse().ok())
                .collect(),
            arena: (arena >= 0).then_some(arena),
            stage: u32::try_from(stage).ok(),
            first_wave: first_wave.max(0) as u32,
        };
        let groups = self.db.as_ref().map(|db| {
            let layers = AssetLayers::compute(db);
            battle_assets(db, &layers, &query)
        });
        groups_to_json(&groups.unwrap_or_default())
    }

    /// What a room asks for first while files of the edition are still on their way, see
    /// [`room_assets`].
    pub fn room_assets(&self, query: &BattleQuery) -> RoomAssets {
        let assets = self.db.as_ref().map(|db| room_assets(db, query));
        assets.unwrap_or_default()
    }

    /// Replaces the world before a match that runs on several machines.
    ///
    /// Each of them has to start from the same world, whatever was played on it before. A reset
    /// match keeps leftovers in the object slots and the stage, and the engine reads some of them.
    fn create_shared_world(&mut self, seed: u32) {
        self.world = WorldState::new(self.edition());
        let tbl = *self.world.rng.table();
        self.world
            .rng
            .load_table(&tbl, seed.wrapping_mul(83), seed.wrapping_mul(211));
    }

    /// Names the health that the fighters start with in the next versus match of a room, one of
    /// [`START_HP_CHOICES`]. Every machine of the room has to name the same before
    /// [`Self::online_begin`], which uses it once. Without it they start with 500.
    pub fn set_online_start_hp(&mut self, hp: i32) -> bool {
        let known = START_HP_CHOICES.contains(&hp);
        if known {
            self.online.next_start_hp = hp;
        }
        known
    }

    pub fn online_begin(
        &mut self,
        mode: i32,
        map: i32,
        difficulty: i32,
        seed: u32,
        local: i32,
        slots: [u32; 8],
    ) -> bool {
        let mut setup = RoomSetup {
            mode,
            map,
            difficulty,
            seed,
            local,
            slots,
            start_hp: START_HP_CHOICES[0],
        };
        let Some(seats) = self.room_seats(&setup) else {
            return false;
        };
        self.leave_every_match();

        // What the room named for this match. The next one has to name it again.
        setup.start_hp = self.online.next_start_hp;
        self.online = OnlineRoomState {
            active: true,
            local,
            seed,
            saved: self.current_setup(),
            ..OnlineRoomState::default()
        };
        self.enter_room_battle(&setup, seats);
        true
    }

    /// The seats of a match as a room describes it, or `None` if this edition cannot play it.
    fn room_seats(&self, setup: &RoomSetup) -> Option<[CharSlotUi; 8]> {
        let &RoomSetup {
            mode,
            map,
            difficulty,
            local,
            slots,
            ..
        } = setup;
        if !self.manifest_loaded
            || !(0..=2).contains(&mode)
            || !(-1..=2).contains(&difficulty)
            || !(0..4).contains(&local)
        {
            return None;
        }
        let db = self.db.as_ref()?;

        if mode == 0 && map != 99 {
            db.background_by_id(map)?;
        }
        if mode == 1 {
            if !(0..50).contains(&map) {
                return None;
            }
            if db.stages.get(map as u32)?.phases.is_empty() {
                return None;
            }
        }
        if mode == 2 && map != 50 {
            return None;
        }

        let mut players = [CharSlotUi::default(); 8];
        let mut teams = 0u32;
        for (i, &raw) in slots.iter().enumerate() {
            if raw == 0 {
                continue;
            }
            let team = (raw >> 16) & 0xFF;
            let ai = (raw & 0x0100_0000) != 0;
            let edition = ((raw >> 25) & 7) as u8;
            if (raw >> 28) != 0
                || !(1..=4).contains(&team)
                || (mode != 0 && team != 1)
                || (!ai && i >= 4)
                || (ai && i as i32 == local)
            {
                return None;
            }
            let fighter = db.file_idx_in(edition.checked_sub(1), raw & 0xFFFF)?;
            let id = db.file(fighter)?.id;
            let (r_idx, _) = (db.roster.iter().enumerate())
                .skip(1)
                .find(|(_, e)| e.id == id)?;
            players[i] = CharSlotUi {
                joined: true,
                is_human: !ai,
                is_ready: true,
                roster_idx: r_idx,
                team: team as i32,
            };
            teams |= 1u32 << team;
        }

        let two_sides = mode != 0 || (teams & teams.wrapping_sub(1)) != 0;
        (players[local as usize].joined && two_sides).then_some(players)
    }

    /// Makes way for a match of a room.
    fn leave_every_match(&mut self) {
        self.online_end();
        self.rollback_end();
        if self.in_battle() || self.is_prewarming() {
            self.return_to_menu();
        }
    }

    /// What [`Self::enter_room_battle`] is about to replace.
    fn current_setup(&self) -> SavedSetup {
        SavedSetup {
            slots: self.router.char_select.slots,
            mode: self.router.char_select.selected_mode,
            bg_id: self.router.char_select.selected_bg_id,
            stage_choice: self.router.char_select.selected_stage_choice,
            difficulty: self.router.char_select.difficulty,
            start_hp: self.router.char_select.start_hp,
            unlock: self.router.input.cheat_lf2net,
            helpers: self.router.input.cheat_herofighter,
            debug: self.router.input.frame_debugger_active,
        }
    }

    /// Sets a match of a room up. Every computer in the room gets the same one from this.
    fn enter_room_battle(&mut self, setup: &RoomSetup, seats: [CharSlotUi; 8]) {
        let &RoomSetup {
            mode, map, seed, ..
        } = setup;
        self.router.char_select.slots = seats;
        self.router.input.frame_debugger_active = false;
        self.renderer.set_hitbox_debug(false);
        self.router.input.cheat_lf2net = true;
        self.router.input.cheat_herofighter = false;
        self.router.char_select.selected_mode = if mode == 0 {
            GameMode::Vs
        } else {
            GameMode::Stage
        };
        self.router.char_select.selected_bg_id = if mode == 0 { map } else { 99 };
        self.router.char_select.selected_stage_choice = if mode == 0 { 0 } else { map + 100 };
        self.router.char_select.difficulty = setup.difficulty;
        self.router.char_select.start_hp = setup.start_hp;
        self.router.input.reset();

        self.create_shared_world(seed);
        self.world.stage_runtime.current_stage_id = if mode == 0 { 0 } else { map as u32 };

        self.audio.stop_all();
        self.audio.set_kate_bgm_paused(false);
        self.audio.bgm.set_paused(false);
        self.reset_bg_anim();
        self.accumulator_ms = 0.0;

        self.enter_battle_from_loading(false);
    }

    /// Leaves a match of a room. The player finds everything as it was before.
    fn leave_room_battle(&mut self, saved: SavedSetup) {
        self.accumulator_ms = 0.0;

        self.return_to_menu();
        self.router.char_select.slots = saved.slots;
        self.router.char_select.selected_mode = saved.mode;
        self.router.char_select.selected_bg_id = saved.bg_id;
        self.router.char_select.selected_stage_choice = saved.stage_choice;
        self.router.char_select.difficulty = saved.difficulty;
        self.router.char_select.start_hp = saved.start_hp;
        self.router.input.cheat_lf2net = saved.unlock;
        self.router.input.cheat_herofighter = saved.helpers;
        self.router.input.frame_debugger_active = saved.debug;
        self.world.cheat_lf2net = saved.unlock;
        self.world.cheat_herofighter = saved.helpers;
        self.renderer.set_hitbox_debug(saved.debug);
        self.router.input.reset();
        self.world.rng.reset();
        self.refill_random_table();
        self.world.stage_runtime.reset_hero_bag();
        self.world.stage_runtime.current_stage_id = 0;
        self.world.stage_runtime.current_phase = 0;
        self.world.survival_runtime.reset();
        self.router.change_scene(SceneId::Title, Some(&self.vfs));
        self.render();
    }

    pub fn online_step(&mut self, frame: u32, actions: [u32; 4]) -> i32 {
        // Ticks do not need the assets that may still be loading.
        if !self.online.active
            || !(self.in_battle() || self.is_prewarming())
            || self.online.result != 0
            || frame == 0
            || frame != self.online.frame + 1
        {
            return 0;
        }
        for (p, &act) in actions.iter().enumerate() {
            let slot = self.router.char_select.slots[p];
            if (act & !0xFE) != 0 || (act != 0 && (!slot.joined || !slot.is_human)) {
                return 0;
            }
        }
        let mut slot_inputs = [None; 8];
        for (p, &act) in actions.iter().enumerate() {
            self.online.inputs[p] = act as u8;
            if self.router.char_select.slots[p].joined && self.router.char_select.slots[p].is_human
            {
                slot_inputs[p] = Some(InputState::from_packed_byte(act as u8));
            }
        }

        let frame_in = FrameInput {
            slot_inputs,
            // What follows a versus match is for the host of the room to say, who has the first
            // seat.
            deciders: 1,
            ..Default::default()
        };
        if self.visual_interp.enabled {
            self.capture_drawn_places();
        }
        let mut obs = NoopObserver;
        self.step_world_tick_inner(&frame_in, &mut obs, self.online.catching_up);
        self.finish_logic_tick();
        // `tick_with_dt_ms` measures the time since a tick that came from the network.
        self.accumulator_ms = 0.0;
        self.online.frame = frame;

        self.online.result = room_result(&self.world, &mut self.online.board_ticks);
        if self.online.result != 0 {
            2
        } else {
            1
        }
    }

    /// Says whether the frames of [`Self::online_receive`] wait for their time, so that they are
    /// played evenly, or are due as they arrive. A match begins with the latter. See [`Playout`].
    pub fn online_pace(&mut self, paced: bool) {
        self.online.playout.set_paced(paced);
    }

    /// Takes a frame of the relay that arrived just now, for [`Self::online_play`]. `false` if it
    /// does not follow the last one.
    ///
    /// `now_ms` is the time of the host, from any beginning.
    pub fn online_receive(&mut self, frame: u32, actions: [u32; 4], now_ms: f64) -> bool {
        let online = &mut self.online;
        let last = online.playout.newest().unwrap_or(online.frame);
        if !online.active || frame != last.wrapping_add(1) {
            return false;
        }
        online.playout.arrive(frame, actions, now_ms);
        true
    }

    /// Plays the next frame of [`Self::online_receive`] if its time has come: `0` if not, `-1` if
    /// it cannot be played, otherwise what [`Self::online_step`] says.
    ///
    /// A host calls it until nothing is due: whenever a frame arrives, and before it draws. One
    /// call never plays more than one frame, so that the state of each can be compared.
    pub fn online_play(&mut self, now_ms: f64) -> i32 {
        let Some((frame, actions)) = self.online.playout.take_due(now_ms) else {
            return 0;
        };
        let result = self.online_step(frame, actions);
        if result != 1 {
            // Nothing follows the end of a match, although the relay was ahead of it.
            self.online.playout.clear();
        }
        if result == 0 {
            -1
        } else {
            result
        }
    }

    pub fn online_input(&mut self) -> i32 {
        let others = self.take_device_bits();
        let keys = self.online.consume_input();
        if self.online.takes_input() {
            keys | i32::from(others)
        } else {
            keys
        }
    }

    /// Lets go of everything that the player has pressed on any device. A stick or a button that is
    /// still down counts again as soon as the host tells about it again.
    pub fn online_clear_input(&mut self) {
        self.online.clear_input();
        if self.online.active {
            self.release_devices();
        }
    }

    pub fn online_catchup(&mut self, enabled: bool) {
        if !self.online.active || enabled == self.online.catching_up {
            return;
        }
        self.online.catching_up = enabled;
        self.online.clear_input();
        self.audio.stop_all();
        let pct = self.master_volume_pct();
        self.audio.set_master_volume_pct(pct);
        self.flush_bgm_commands();
    }

    pub fn online_hash(&self) -> u32 {
        if !self.online.active {
            return 0;
        }
        let Some(db) = self.db.as_ref() else {
            return 0;
        };
        compute_online_hash(
            self.edition(),
            db,
            &self.online,
            &self.world,
            &self.router.char_select.slots,
            self.active_bg_id,
        )
    }

    pub fn online_end(&mut self) {
        if !self.online.active {
            return;
        }
        self.online_catchup(false);
        let saved = self.online.saved;
        self.online = OnlineRoomState::default();
        self.leave_room_battle(saved);
    }

    // =========================================================================
    // Stage-2 Sub-5ms GGPO Deterministic Rollback Netplay (`lf2-net`)
    // =========================================================================

    /// What everybody in a rollback match has to have in common with us.
    pub fn game_identity(&self) -> GameIdentity {
        GameIdentity {
            edition: self.edition().as_index() as u8,
            engine: ENGINE_FINGERPRINT,
            data: self.db.as_ref().map_or(0, |db| db.gameplay_digest),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn start_rollback_with_transport(
        &mut self,
        mode: i32,
        map: i32,
        difficulty: i32,
        seed: u32,
        local_slot: i32,
        player_mask: u32,
        transport: RollbackTransport,
    ) -> bool {
        if !self.manifest_loaded
            || !(0..=2).contains(&mode)
            || !(-1..=2).contains(&difficulty)
            || !(0..8).contains(&local_slot)
        {
            return false;
        }
        let mask = (player_mask & 0xFF) as u8;
        if mask.count_ones() < 2 || (mask & (1u8 << (local_slot as u8))) == 0 {
            return false;
        }
        let Some(db) = self.db.clone() else {
            return false;
        };
        if db.roster.len() <= 1 {
            return false;
        }

        if self.online.active {
            self.online_end();
        }
        if self.rollback.is_some() {
            self.rollback_end();
        }

        let saved = self.current_setup();

        let mut players = [CharSlotUi::default(); 8];
        let playable_count = db.roster.len() - 1;
        for (slot, ui) in players.iter_mut().enumerate() {
            if (mask & (1u8 << (slot as u8))) == 0 {
                continue;
            }
            let r_idx = 1 + (slot % playable_count);
            let team = if mode == 0 { (slot % 2) as i32 + 1 } else { 1 };
            *ui = CharSlotUi {
                joined: true,
                is_human: true,
                is_ready: true,
                roster_idx: r_idx,
                team,
            };
        }

        self.router.char_select.slots = players;
        self.router.char_select.selected_mode = if mode == 0 {
            GameMode::Vs
        } else {
            GameMode::Stage
        };
        self.router.char_select.selected_bg_id = if mode == 0 { map } else { 99 };
        self.router.char_select.selected_stage_choice = if mode == 0 { 0 } else { map + 100 };
        self.router.char_select.difficulty = difficulty;
        // The two sides agree on a seed only, so they cannot agree on another health.
        self.router.char_select.start_hp = START_HP_CHOICES[0];
        self.router.input.reset();

        self.create_shared_world(seed);

        self.audio.stop_all();
        self.enter_battle_from_loading(false);
        // Local unlocks do not count either. Lockstep matches use the same settings.
        self.world.cheat_lf2net = true;
        self.world.cheat_herofighter = false;

        let sim = MatchSim::direct(self.world.clone(), db);
        self.open_rollback_session(sim, transport, local_slot as usize, mask, seed, saved);
        true
    }

    /// Runs the battle that was just set up as a rollback match from here on. `mask` has a bit for
    /// every seat of a human. The number of the seat stands for the computer of that player.
    fn open_rollback_session(
        &mut self,
        sim: MatchSim,
        transport: RollbackTransport,
        local_slot: usize,
        mask: u8,
        seed: u32,
        saved: SavedSetup,
    ) {
        let others = (0..8).filter(|&slot| mask & 1 << slot != 0 && slot != local_slot);
        let cfg = SessionConfig {
            local_peer_id: PeerId(local_slot as u8),
            player_count: mask.count_ones() as usize,
            local_players: vec![local_slot],
            remote_peers: others
                .map(|slot| RemotePeerConfig {
                    peer_id: PeerId(slot as u8),
                    player_slots: vec![slot],
                })
                .collect(),
            spectator_delay_frames: 2,
            game: self.game_identity(),
        };

        self.visual_interp.enabled = true;
        self.visual_interp.reset();
        self.capture_drawn_places();

        self.rollback = Some(RollbackMatchSession::new(
            sim, transport, cfg, mask, seed, saved,
        ));
        // Again, now that the match counts as online and must not stop for a Loading scene later.
        self.begin_battle_prewarm();
    }

    /// The version of the rules by which this client plays rollback matches in a room, or 0 if it
    /// cannot do so at the moment. The room uses rollback if everybody names the same number.
    ///
    /// In lockstep Lua runs after a tick and keeps state of its own, which would not go back with
    /// the world. It does so as soon as a mod brings a fighter, an item or a hook of a stage along,
    /// and then only lockstep is safe.
    pub fn rollback_rules(&self) -> u32 {
        if self.lua.has_any_hooks() {
            0
        } else {
            u32::from(ROLLBACK_RULES)
        }
    }

    /// Sets a match of a room up that stays in step by rollback. It waits for
    /// [`Self::rollback_start`]. `false` if this client cannot play it.
    ///
    /// Whoever calls this carries the datagrams between the players: [`Self::rollback_receive`]
    /// and [`Self::rollback_take_datagram`].
    pub fn rollback_begin_room(&mut self, setup: &RoomSetup) -> bool {
        if self.rollback_rules() == 0 || !START_HP_CHOICES.contains(&setup.start_hp) {
            return false;
        }
        let Some(seats) = self.room_seats(setup) else {
            return false;
        };
        let Some(db) = self.db.clone() else {
            return false;
        };
        self.leave_every_match();
        self.room_outcome = None;

        let saved = self.current_setup();
        self.enter_room_battle(setup, seats);
        let humans = (0..seats.len()).filter(|&seat| seats[seat].joined && seats[seat].is_human);
        let mask = humans.fold(0, |mask, seat| mask | 1 << seat);
        let sim = MatchSim::room(self.world.clone(), db);
        let transport = RollbackTransport::Wasm(WasmDatagramQueue::new());
        let local_slot = setup.local as usize;
        self.open_rollback_session(sim, transport, local_slot, mask, setup.seed, saved);
        true
    }

    /// The match of the room, if it stays in step by rollback.
    fn room_rollback(&mut self) -> Option<&mut RollbackMatchSession> {
        self.rollback.as_mut().filter(|rb| rb.is_room())
    }

    /// Stands for the state at the beginning of a rollback match of a room. The players compare it
    /// before they start.
    pub fn rollback_start_hash(&self) -> u32 {
        let rb = self.rollback.as_ref().filter(|rb| rb.is_held_back());
        rb.map_or(0, |rb| rb.session.sim.world.state_hash32())
    }

    /// Lets the match of [`Self::rollback_begin_room`] begin.
    pub fn rollback_start(&mut self) -> bool {
        let Some(rb) = self.rollback.as_mut().filter(|rb| rb.is_held_back()) else {
            return false;
        };
        rb.start();
        self.accumulator_ms = 0.0;
        true
    }

    /// Runs the ticks that are due at `now_ms` without drawing anything, for a host that shows no
    /// pictures at the moment. `false` if there is no rollback match.
    ///
    /// The time is that of [`Self::frame_tick`]. Both can be mixed at will.
    pub fn rollback_advance(&mut self, now_ms: f64) -> bool {
        if self.rollback.is_some() {
            let dt_ms = self.ms_since_last_frame(now_ms);
            self.run_logic(dt_ms);
        }
        self.rollback.is_some()
    }

    /// Takes in a datagram that the relay got from the player in seat `from`.
    pub fn rollback_receive(&mut self, from: u32, data: &[u8]) -> bool {
        let from = u8::try_from(from).map(PeerId);
        let rb = self.room_rollback();
        rb.is_some_and(|rb| from.is_ok_and(|from| rb.receive_from(from, data)))
    }

    /// The next datagram to send, with the seat of the player whom it is for.
    pub fn rollback_take_datagram(&mut self) -> Option<(u8, Vec<u8>)> {
        let (to, data) = self.rollback.as_mut()?.take_datagram()?;
        Some((to.0, data))
    }

    /// Like [`Self::online_clear_input`].
    pub fn rollback_clear_input(&mut self) {
        if let Some(rb) = self.rollback.as_mut() {
            rb.clear_input();
            self.release_devices();
        }
    }

    /// Where the rollback match of the room is.
    pub fn rollback_phase(&self) -> RoomPhase {
        let rb = self.rollback.as_ref().filter(|rb| rb.is_room());
        rb.map_or(RoomPhase::None, RollbackMatchSession::phase)
    }

    /// How the last rollback match of a room ended, also after [`Self::rollback_end`]. `None`
    /// until that is certain.
    pub fn rollback_outcome(&self) -> Option<RoomOutcome> {
        self.room_outcome
    }

    /// Starts a zero-local-delay GGPO rollback session over `WasmDatagramQueue`
    /// (WebRTC `RTCDataChannel` / WebTransport datagrams / in-memory tests).
    pub fn rollback_begin(
        &mut self,
        mode: i32,
        map: i32,
        difficulty: i32,
        seed: u32,
        local_slot: i32,
        player_mask: u32,
    ) -> bool {
        self.start_rollback_with_transport(
            mode,
            map,
            difficulty,
            seed,
            local_slot,
            player_mask,
            RollbackTransport::Wasm(WasmDatagramQueue::new()),
        )
    }

    /// Starts a zero-local-delay GGPO rollback session over non-blocking native UDP.
    #[cfg(not(target_arch = "wasm32"))]
    #[allow(clippy::too_many_arguments)]
    pub fn rollback_begin_udp(
        &mut self,
        mode: i32,
        map: i32,
        difficulty: i32,
        seed: u32,
        local_slot: i32,
        player_mask: u32,
        transport: UdpTransport,
    ) -> bool {
        self.start_rollback_with_transport(
            mode,
            map,
            difficulty,
            seed,
            local_slot,
            player_mask,
            RollbackTransport::Udp(transport),
        )
    }

    /// Pushes one arriving `48 B` `InputDatagram` from WebRTC / WebTransport.
    pub fn rollback_push_datagram(&mut self, data: &[u8]) -> i32 {
        let Some(rb) = self.rollback.as_mut() else {
            return -1;
        };
        if rb.push_datagram(data) {
            1
        } else {
            0
        }
    }

    /// Pops one outbound `48 B` `InputDatagram` for transmission over WebRTC / WebTransport.
    pub fn rollback_pop_datagram(&mut self, out: &mut [u8]) -> i32 {
        let Some(rb) = self.rollback.as_mut() else {
            return -1;
        };
        rb.pop_datagram(out) as i32
    }

    /// Remembers where everything is drawn before the tick, to interpolate from there.
    fn capture_drawn_places(&mut self) {
        if let Some(db) = self.db.as_ref() {
            self.visual_interp.capture_prev(db, &self.world);
        }
    }

    /// Advances the active GGPO rollback session by 1 local tick (0-frame local delay), or waits
    /// for a peer whose inputs are a full rollback window behind ([`TickReport::stall`]),
    /// applying rollback audio deduplication, 8 ms cosine micro-fades on cancelled voices,
    /// and 2-frame visual smoothing on `>8px` rollback corrections.
    ///
    /// Sounds and the picture follow the prediction. Everything the player cannot un-hear or
    /// un-see (music, jingles, the return to the menu) waits until its tick is confirmed. After a
    /// match has ended, the call that would run the next tick closes the session and returns
    /// `None`.
    ///
    /// A match of a room begins and ends when the room says so, never in here.
    pub fn rollback_step_local_tick(&mut self) -> Option<TickReport> {
        let rb = self.rollback.as_mut()?;
        if rb.is_held_back() {
            return Some(rb.last_report.clone());
        }
        if rb.may_close() {
            self.rollback_end();
            return None;
        }
        let mut before_active = [false; MAX_OBJECTS];
        let mut before_pos = [(0i32, 0i32); MAX_OBJECTS];
        for i in 0..MAX_OBJECTS {
            if self.world.pool.exists[i] {
                before_active[i] = true;
                before_pos[i] = (self.world.pool.slots[i].x, self.world.pool.slots[i].y);
            }
        }
        self.capture_drawn_places();
        if self
            .rollback
            .as_ref()
            .is_some_and(|rb| rb.devices.is_none())
        {
            let bits = self.take_device_bits();
            self.rollback.as_mut().expect("checked").devices = Some(bits);
        }

        let (report, emitted_audio, world_events, simulated, bg_changed) = {
            let rb = self.rollback.as_mut().expect("checked");
            let report = rb.advance_tick();
            let audio_triggers = rb.session.sim.drain_emitted_audio();
            let mut w_events = rb.session.sim.take_confirmed_events(report.confirmed_tick);
            // The arena is part of the state on screen, see below.
            w_events.retain(|event| !matches!(event, WorldEvent::BackgroundChanged { .. }));
            let (tick_before, bg_before) = (self.world.tick_count, self.world.bg_index);
            self.world = rb.session.sim.world.clone();
            let simulated = self.world.tick_count != tick_before;
            let bg_changed = self.world.bg_index != bg_before;
            (report, audio_triggers, w_events, simulated, bg_changed)
        };
        // Follows a wrong prediction back as well, which an event could not.
        if bg_changed {
            let backgrounds = self.db.as_ref().map(|db| &db.backgrounds);
            if let Some(bg) = backgrounds.and_then(|bgs| bgs.get(self.world.bg_index)) {
                self.active_bg_id = bg.id;
            }
        }
        // Re-simulated ticks were already shown once; only the newly reached one counts.
        if simulated {
            self.advance_bg_anim();
        }
        self.finish_logic_tick();

        if report.rollback_depth > 0 {
            self.visual_interp
                .on_rollback_correction(&before_active, &before_pos, &self.world);
        }

        // Sounds that no longer happen fade out, new ones start where they would be by now.
        self.audio.set_camera_x(self.world.camera_x);
        let mut sounds = Vec::new();
        for trig in self.with_confirmed_tracks(&report, emitted_audio) {
            let (world_x, sid) = match trig.event {
                AudioEvent::ItemSound { world_x, sound_id } => match u32::try_from(sound_id) {
                    Ok(sid) => (world_x, sid),
                    Err(_) => continue,
                },
                AudioEvent::FixedSound { world_x, fixed_id } => {
                    (world_x, lf2_audio::FIXED_SOUND_BASE + fixed_id)
                }
            };
            let (l, r) = if self.audio.is_kate_music_track_id(sid) {
                (100, 100)
            } else {
                lf2_audio::compute_ear_volumes(world_x, self.world.camera_x)
            };
            if l <= 0 && r <= 0 {
                continue;
            }
            if matches!(trig.event, AudioEvent::ItemSound { .. })
                && !self.audio.ensure_item_sound(&self.vfs, sid)
            {
                self.audio.wait_for_track(sid);
            }
            sounds.push(TrackedSound {
                sound_id: sid,
                tick: trig.tick,
                voice_id: trig.voice_id,
                catchup_ticks: trig.catchup_ticks,
                left: l,
                right: r,
            });
        }
        let cancelled = report.audio_cancellations.iter().map(|c| c.voice_id);
        let cancelled: Vec<u32> = cancelled.collect();
        self.audio.play_tracked(report.tick, &cancelled, &sounds);

        if self.apply_world_events(world_events, false).is_some() {
            if let Some(rb) = self.rollback.as_mut() {
                rb.finish();
            }
        }
        if let Some(rb) = self.room_rollback() {
            self.room_outcome = rb.outcome();
        }
        Some(report)
    }

    /// Holds back sounds that serve as music until their tick is confirmed, because starting one
    /// stops the background music for good. Returns the sounds to start now.
    fn with_confirmed_tracks(
        &mut self,
        report: &TickReport,
        emitted: Vec<RollbackAudioTrigger>,
    ) -> Vec<RollbackAudioTrigger> {
        let Some(rb) = self.rollback.as_mut() else {
            return emitted;
        };
        let (tracks, mut sounds): (Vec<_>, Vec<_>) =
            emitted.into_iter().partition(|trig| match trig.event {
                AudioEvent::ItemSound { sound_id, .. } => {
                    self.audio.is_kate_music_track_id(sound_id as u32)
                }
                AudioEvent::FixedSound { .. } => false,
            });
        let cancelled = |voice_id| {
            let cancellations = &report.audio_cancellations;
            cancellations.iter().any(|c| c.voice_id == voice_id)
        };
        rb.held_tracks.retain(|trig| !cancelled(trig.voice_id));
        rb.held_tracks.extend(tracks);
        let confirmed = rb
            .held_tracks
            .extract_if(.., |trig| trig.tick <= report.confirmed_tick);
        sounds.extend(confirmed.map(|trig| RollbackAudioTrigger {
            // Music starts at its beginning, not where it would be by now.
            catchup_ticks: 0,
            ..trig
        }));
        sounds
    }

    /// Returns JSON telemetry for the active GGPO rollback session (`lf2_web_rollback_stats_json`).
    pub fn rollback_stats_json(&self) -> String {
        if let Some(rb) = self.rollback.as_ref() {
            rb.stats_json(self.subtick_interpolation)
        } else {
            format!(
                "{{\"active\":false,\"subtickInterp\":{}}}",
                self.subtick_interpolation
            )
        }
    }

    /// Cleanly tears down an active GGPO rollback session and restores prior menu state.
    pub fn rollback_end(&mut self) {
        let Some(rb) = self.rollback.take() else {
            return;
        };
        self.visual_interp.enabled = self.subtick_interpolation;
        self.visual_interp.reset();
        if rb.is_room() {
            return self.leave_room_battle(rb.saved);
        }
        self.return_to_menu();
        self.router.char_select.slots = rb.saved.slots;
        self.router.char_select.selected_mode = rb.saved.mode;
        self.router.char_select.selected_bg_id = rb.saved.bg_id;
        self.router.char_select.selected_stage_choice = rb.saved.stage_choice;
        self.router.char_select.difficulty = rb.saved.difficulty;
        self.router.char_select.start_hp = rb.saved.start_hp;
        self.router.input.reset();
        self.world.cheat_lf2net = self.router.input.cheat_lf2net;
        self.world.cheat_herofighter = self.router.input.cheat_herofighter;
        self.world.rng.reset();
        self.refill_random_table();
        self.router.change_scene(SceneId::Title, Some(&self.vfs));
        self.render();
    }

    // =========================================================================
    // Main Simulation Loop & Rendering (33ms / 3ms Fixed Timestep)
    // =========================================================================

    fn sample_player_input(&self, player_idx: usize) -> InputState {
        let (input, ctrl) = (&self.router.input, &self.router.control_cfg);
        let down = |action| input.is_player_key_down(ctrl, player_idx, action);
        InputState {
            up: down(CtrlAction::Up),
            down: down(CtrlAction::Down),
            left: down(CtrlAction::Left),
            right: down(CtrlAction::Right),
            attack: down(CtrlAction::Attack),
            jump: down(CtrlAction::Jump),
            defend: down(CtrlAction::Defend),
        }
    }

    fn collect_phase0_fkeys(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        let order = [
            VirtualKey::F4,
            VirtualKey::F1,
            VirtualKey::F2,
            VirtualKey::F3,
            VirtualKey::F5,
            VirtualKey::F6,
            VirtualKey::F7,
            VirtualKey::F8,
            VirtualKey::F9,
        ];
        for fk in order {
            if self.router.input.take_fkey_latched(fk) {
                out.push(fk as u8);
            }
        }
        out
    }

    fn build_local_frame_input(&mut self) -> FrameInput {
        let next_phase = (self.world.input_phase + 1) & 1;
        let fkeys = if next_phase == 0 {
            self.collect_phase0_fkeys()
        } else {
            Vec::new()
        };
        // Also of those who did not join, because the keys of every player close the score board.
        let slot_inputs =
            std::array::from_fn(|seat| (seat < 4).then(|| self.sample_player_input(seat)));
        let (input, ctrl) = (&self.router.input, &self.router.control_cfg);
        let curtain_action_pressed = input.is_vk_just_pressed(VirtualKey::Space)
            || input.is_vk_just_pressed(VirtualKey::Return)
            || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Attack)
            || input.is_any_player_key_just_pressed(ctrl, CtrlAction::Jump);
        FrameInput {
            slot_inputs,
            fkeys,
            curtain_action_pressed,
            ..Default::default()
        }
    }

    fn step_world_tick_inner<O: SimObserver>(
        &mut self,
        frame_in: &FrameInput,
        observer: &mut O,
        suppress_audio: bool,
    ) -> Option<ReplayFrame10> {
        let tick_before = self.world.tick_count;
        let rec = {
            let db = self.db.as_ref()?;
            let lua_before = LuaTickSnapshot::capture(&self.world, db, &self.lua);
            self.world.advance_hit_sparks();
            let rec = self.world.step_battle_frame(db, frame_in, observer);
            if !self.world.battle_paused {
                step_lua_hooks_after_tick(&mut self.world, db, &mut self.lua, &lua_before);
            }
            rec
        };
        if self.world.tick_count != tick_before {
            self.advance_bg_anim();
        }

        self.audio.set_camera_x(self.world.camera_x);
        if !suppress_audio {
            for ev in &self.world.audio_events {
                match *ev {
                    AudioEvent::ItemSound { world_x, sound_id } => {
                        self.audio
                            .queue_item_sound_at(world_x, self.world.camera_x, sound_id);
                    }
                    AudioEvent::FixedSound { world_x, fixed_id } => {
                        self.audio.queue_fixed_sound_at(
                            world_x,
                            self.world.camera_x,
                            fixed_id as i32,
                        );
                    }
                }
            }
            self.audio.flush_queued_sounds(Some(&self.vfs));
        }

        let events = std::mem::take(&mut self.world.world_events);
        let next_demo = events.contains(&WorldEvent::NextDemo);
        if let Some(next) = self.apply_world_events(events, suppress_audio) {
            self.leave_finished_match(next);
        } else if next_demo {
            self.start_next_demo();
        }
        Some(rec)
    }

    /// Does what the simulation asked of its host. Returns the scene to go to if the match is over.
    fn apply_world_events(
        &mut self,
        events: Vec<WorldEvent>,
        suppress_audio: bool,
    ) -> Option<SceneId> {
        let mut next_scene = None;
        let mut extra_sfx = false;
        for ev in events {
            match ev {
                WorldEvent::BgmPlay(path) => {
                    if !suppress_audio {
                        self.audio.forget_waiting_track();
                        self.audio.bgm.play(&path);
                    }
                }
                WorldEvent::BgmStageDefault(stage_num) => {
                    if !suppress_audio {
                        self.audio.forget_waiting_track();
                        self.audio.bgm.on_stage_start(stage_num as i32);
                    }
                }
                WorldEvent::BgmPause(paused) => {
                    self.audio.set_kate_bgm_paused(paused);
                    self.audio.bgm.set_paused(paused);
                }
                WorldEvent::UiSound(id) => {
                    if !suppress_audio {
                        self.play_ui_sound(id);
                    }
                }
                WorldEvent::SfxPath { world_x, path } => {
                    if !suppress_audio {
                        if let Some(db) = self.db.as_mut() {
                            // Changing a database that a rollback match shares copies it.
                            let known = db.sound_id_by_path(&path);
                            let sid =
                                known.unwrap_or_else(|| Arc::make_mut(db).intern_sound_path(&path));
                            if sid >= 0 {
                                self.audio.register_sound_path(sid as u32, &path);
                                self.audio
                                    .queue_item_sound_at(world_x, self.world.camera_x, sid);
                                extra_sfx = true;
                            }
                        }
                    }
                }
                WorldEvent::BackgroundChanged { bg_index } => {
                    if let Some(db) = self.db.as_ref() {
                        if let Some(bg) = db.backgrounds.get(bg_index) {
                            self.active_bg_id = bg.id;
                        }
                        self.prewarm.chapter_changed = !self.online.active;
                    }
                }
                WorldEvent::ReturnToMenu => {
                    if !self.in_room_match() {
                        let ended = self.world.survival_runtime.is_curtain_finished();
                        next_scene = Some(match self.world.mode {
                            GameMode::Battle => SceneId::BattleSetup,
                            GameMode::Vs | GameMode::Stage if !ended => SceneId::CharSelect,
                            _ => SceneId::ModeSelect,
                        });
                    }
                }
                // The caller starts the next demo.
                WorldEvent::NextDemo => {}
                WorldEvent::TournamentMatchFinished => next_scene = Some(SceneId::Tournament),
                // Nobody walked to where they stand now.
                WorldEvent::RoundRestarted => self.visual_interp.reset(),
            }
        }
        if extra_sfx && !suppress_audio {
            self.audio.flush_queued_sounds(Some(&self.vfs));
        }
        self.flush_bgm_commands();
        next_scene
    }

    /// Steps one local simulation tick with a custom [`SimObserver`].
    ///
    /// No-op while `online.active` is true (online ticks are exclusively driven by `online_step`).
    pub fn step_one_tick_observed<O: SimObserver>(
        &mut self,
        observer: &mut O,
    ) -> Option<ReplayFrame10> {
        if self.online.active {
            return None;
        }
        // Whoever steps ticks directly does not wait for the Loading scene.
        self.finish_loading();
        let rec = self.step_local_tick(observer);
        self.finish_logic_tick();
        rec
    }

    fn step_local_tick<O: SimObserver>(&mut self, observer: &mut O) -> Option<ReplayFrame10> {
        self.router.input.tick_volume_osd();
        if self.rollback.is_some() {
            self.frame_counter = self.frame_counter.wrapping_add(1);
            let _ = self.rollback_step_local_tick();
            return None;
        }
        if self.mount_queue.pending_len() > 0 {
            let _ = self.apply_pending_mounted_packs();
        }
        if self.lua_hot_reload.pending_len() > 0 {
            let _ = self.apply_pending_lua_hot_reloads();
        }
        self.frame_counter = self.frame_counter.wrapping_add(1);
        self.recording_notify.tick(self.world.battle_paused);
        self.sync_input_side_effects();

        match self.router.scene {
            SceneId::Battle => {
                if self.visual_interp.enabled {
                    self.capture_drawn_places();
                }
                // F7 post-round local rematch (even while paused; runs on Phase-0 matching app.cpp)
                let next_phase = (self.world.input_phase + 1) & 1;
                if next_phase == 0
                    && self.can_rematch()
                    && self.router.input.take_fkey_latched(VirtualKey::F7)
                {
                    self.reset_input();
                    self.audio.stop_all();
                    self.audio.set_kate_bgm_paused(false);
                    self.audio.bgm.set_paused(false);
                    self.reset_bg_anim();
                    self.enter_battle_from_loading(true);
                    return None;
                }
                if !self.world.battle_paused {
                    self.router.input.step_sticks();
                }
                let frame_in = self.build_local_frame_input();
                let rec = self.step_world_tick_inner(&frame_in, observer, false);
                self.router.input.end_tick();
                rec
            }
            SceneId::Loading => {
                self.loading_state.step_pulse();
                self.enter_battle_from_loading(false);
                self.router.input.end_tick();
                None
            }
            _ => {
                let roster_owned = self.roster().to_vec();
                let bgs_owned = self.backgrounds().to_vec();
                let acts = self.router.tick_menu(
                    &roster_owned,
                    &bgs_owned,
                    &mut self.world,
                    Some(&self.vfs),
                );
                self.handle_host_actions(&acts);
                None
            }
        }
    }

    pub fn step_one_tick(&mut self) {
        let mut obs = NoopObserver;
        let _ = self.step_one_tick_observed(&mut obs);
    }

    fn handle_host_actions(&mut self, actions: &[HostAction]) {
        for act in actions {
            match act {
                HostAction::PlayUiSound(id) => self.play_ui_sound(*id),
                HostAction::RefillRandomTable => self.refill_random_table(),
                HostAction::ShowKateModal => {
                    self.host_events.push(HostCallbackEvent::ShowKateModal);
                }
                HostAction::OpenOnline => {
                    self.host_events.push(HostCallbackEvent::OpenOnline);
                }
                HostAction::SaveControlConfig(cfg) => {
                    self.host_events.push(HostCallbackEvent::ControlsSaved {
                        edition: self.edition(),
                        text: cfg.to_control_txt(),
                    });
                }
                HostAction::ToggleFullscreen => {
                    self.host_events.push(HostCallbackEvent::ToggleFullscreen);
                }
                HostAction::ToggleInterpolation => {
                    self.set_subtick_interpolation(!self.subtick_interpolation);
                }
                HostAction::ChangeScene(SceneId::Loading) | HostAction::StartDemoBattle => {
                    self.enter_battle_from_loading(false);
                }
                HostAction::ChangeMusic(step) => {
                    if self.router.char_select.selected_mode == GameMode::Stage {
                        self.audio.bgm.toggle();
                    } else {
                        self.audio.bgm.choose(*step);
                    }
                    self.flush_bgm_commands();
                }
                HostAction::StopMusic => {
                    self.audio.bgm.stop();
                    self.flush_bgm_commands();
                }
                // The setup page may still have the music of the last match.
                HostAction::ChangeScene(SceneId::ModeSelect)
                    if self.audio.bgm.wma_path() != MENU_MUSIC =>
                {
                    self.audio.bgm.play(MENU_MUSIC);
                    self.flush_bgm_commands();
                }
                #[cfg(not(target_arch = "wasm32"))]
                HostAction::EnterNetLobby => {
                    if let Some(ip) = lf2_net::local_ip() {
                        self.router.net_lobby.local_ip = ip.to_string();
                    }
                }
                HostAction::NetStartHost { port } => {
                    self.host_events
                        .push(HostCallbackEvent::NetHost { port: *port });
                }
                HostAction::NetConnectClient { ip, port } => {
                    self.host_events.push(HostCallbackEvent::NetConnect {
                        ip: ip.clone(),
                        port: *port,
                    });
                }
                HostAction::NetCancelAndExit => {
                    self.host_events.push(HostCallbackEvent::NetCancel);
                }
                HostAction::Room(command) => {
                    self.host_events
                        .push(HostCallbackEvent::Room(command.clone()));
                }
                HostAction::RequestQuit => {
                    self.quit_requested = true;
                    self.host_events.push(HostCallbackEvent::QuitRequested);
                }
                _ => {}
            }
        }
    }

    /// Advances the fixed-timestep accumulator (`33ms` normal / `3ms` fast-forward), renders
    /// the picture if [`Self::needs_render`], and returns `false` if a clean exit was requested.
    pub fn tick_with_dt_ms(&mut self, dt_ms: f64) -> bool {
        let goes_on = self.run_logic(dt_ms);
        if goes_on && self.needs_render() {
            self.render();
        }
        goes_on
    }

    /// All of [`Self::tick_with_dt_ms`] but the picture.
    fn run_logic(&mut self, dt_ms: f64) -> bool {
        if self.quit_requested {
            return false;
        }
        self.notice_late_files();
        if self.prewarm.is_waiting() && self.tick_loading(dt_ms) {
            return true;
        }
        let step = self.logic_step_ms();
        self.accumulator_ms += dt_ms.clamp(0.0, MAX_ACCUMULATOR_LAG_MS as f64);
        if self.online.active {
            // `online_step` runs the ticks and restarts this clock; it only drives interpolation.
            // A frame that waited for its time may be drawn a little after it.
            let since_last = self.online.playout.since_last_ms();
            self.accumulator_ms = since_last.unwrap_or(self.accumulator_ms).min(step);
            self.tick_online_osd(dt_ms);
        } else {
            let mut steps = 0u32;
            // A battle entered in here waits for its assets, the rest of the time goes to it later.
            while self.accumulator_ms >= step && steps < 12 && !self.is_prewarming() {
                self.accumulator_ms -= step;
                self.step_one_tick();
                self.hold_for_next_stage();
                steps += 1;
                if self.quit_requested {
                    return false;
                }
            }
        }
        self.prewarm_during_battle();
        self.render_subtick_alpha = if self.subtick_interpolation {
            (self.accumulator_ms / step).clamp(0.0, 1.0) as f32
        } else {
            1.0
        };
        !self.quit_requested
    }

    /// Counts the volume display down. It goes away on time even if the room waits for a player.
    fn tick_online_osd(&mut self, dt_ms: f64) {
        if self.router.input.volume_display_timer == 0 {
            self.online.osd_ms = 0.0;
            return;
        }
        self.online.osd_ms += dt_ms.clamp(0.0, MAX_ACCUMULATOR_LAG_MS as f64);
        while self.online.osd_ms >= TICK_STEP_BATTLE_MS as f64 {
            self.online.osd_ms -= TICK_STEP_BATTLE_MS as f64;
            self.router.input.tick_volume_osd();
        }
        if self.router.input.volume_display_timer == 0 {
            self.request_redraw();
        }
    }

    /// Browser `requestAnimationFrame` tick driven by `lf2_frame_tick(now_ms)`.
    pub fn frame_tick(&mut self, now_ms: f64) {
        let dt = self.ms_since_last_frame(now_ms);
        let _ = self.tick_with_dt_ms(dt);
    }

    fn ms_since_last_frame(&mut self, now_ms: f64) -> f64 {
        match self.last_frame_time_ms {
            // The time stamp of a picture may be older than the last `rollback_advance`. That must
            // not count as another tick.
            Some(prev) if now_ms < prev && self.in_room_match() => return 0.0,
            Some(prev) if now_ms >= prev => {
                self.last_frame_time_ms = Some(now_ms);
                return now_ms - prev;
            }
            _ => self.last_frame_time_ms = Some(now_ms),
        }
        TICK_STEP_BATTLE_MS as f64
    }

    /// Draws the current scene (either Battle compositor or one of the 9 non-battle scenes)
    /// unconditionally: into `self.sw` (`794×550` RGBA8888), or for a GPU if one is in use.
    pub fn render(&mut self) {
        self.record_frame();
        self.draw_recorded();
        self.mark_presented();
    }

    fn record_frame(&mut self) {
        if self.in_battle() {
            if let Some(db) = self.db.as_ref() {
                let bg = active_background(db, self.active_bg_id, self.world.bg_index);
                let alpha = self.render_subtick_alpha;
                let visual_camera_dx = self.visual_interp.camera_dx(&self.world, alpha);
                let visual_overrides = if self.visual_interp.enabled {
                    let ov = self.visual_interp.build_overrides(db, &self.world, alpha);
                    self.visual_interp.step_render_smoothing();
                    ov
                } else {
                    Vec::new()
                };
                let cfg = BattleRenderConfig {
                    hitbox_debug: self.router.input.frame_debugger_active,
                    local_slot: self
                        .room_seat()
                        .or_else(|| self.rollback.as_ref().map(|r| r.local_slot)),
                    visual_overrides,
                    visual_camera_dx,
                    host_decides: self.in_room_match(),
                    seat_ways: self.room_ways,
                    ..Default::default()
                };
                render_battle_world(
                    &self.world,
                    db,
                    &self.vfs,
                    Some(bg),
                    &mut self.renderer,
                    &cfg,
                );
                if self.router.input.volume_display_timer > 0
                    || self.recording_notify.kind != crate::menu_render::RecordingNotifyKind::Idle
                {
                    render_volume_and_notify_osd(
                        &mut self.renderer,
                        &self.router.input,
                        &self.recording_notify,
                    );
                }
                // Whoever keeps the room knows more about the line than the match does.
                let room_notice = self.room_notice.clone().filter(|_| self.in_room_match());
                let online_notice =
                    room_notice.or_else(|| self.rollback.as_ref().and_then(|rb| rb.notice()));
                if let Some((text, [r, g, b])) = &online_notice {
                    // Just above the volume bar.
                    self.renderer.draw_text(text, 4, 0x1FC, *r, *g, *b, 1, true);
                }
                return;
            }
        }

        let roster = self.roster().to_vec();
        let bgs = self.backgrounds().to_vec();
        let ctx = MenuRenderContext {
            vfs: &self.vfs,
            roster: &roster,
            backgrounds: &bgs,
            frame_counter: self.frame_counter,
            loading: &self.loading_state,
            recording: &self.recording_notify,
            music: self.audio.bgm.track_id(),
            championship: &self.world.tournament_mgr,
        };
        render_non_battle_scene(&self.router, &mut self.renderer, &ctx);
    }

    /// Mixes `frames` stereo f32 frames (`frames * 2` floats) into `self.audio_mix_buf`.
    pub fn mix_audio_f32(&mut self, frames: usize) -> &[f32] {
        let clamped = frames.min(2048);
        let needed = clamped * 2;
        if self.audio_mix_buf.len() < needed {
            self.audio_mix_buf.resize(needed, 0.0);
        }
        let out = &mut self.audio_mix_buf[..needed];
        if self.online.catching_up {
            out.fill(0.0);
        } else {
            self.audio.mix_f32(out);
        }
        &self.audio_mix_buf[..needed]
    }

    // =========================================================================
    // 49-Key State JSON Snapshot (`_lf2_web_get_state_json`)
    // =========================================================================

    pub fn build_state_json(&self) -> String {
        let roster = self.roster();
        let mut snap: StateJsonSnapshot = self.router.build_base_state_snapshot(roster);
        if let Some(db) = self.db.as_ref() {
            snap.edition_idx = db.edition.as_index();
        }

        let seat = self.room_seat();
        snap.online = seat.is_some();
        snap.local_slot = seat.map_or(-1, |seat| seat as i32);
        (snap.online_frame, snap.online_result) = match self.rollback.as_ref() {
            Some(rb) if rb.is_room() => {
                let result = rb.outcome().map_or(0, |outcome| outcome.result);
                (rb.last_report.tick, result)
            }
            _ => (self.online.frame, self.online.result),
        };
        snap.in_battle = self.in_battle();
        snap.paused = self.world.battle_paused;
        snap.fast_forward = self.world.fast_forward;
        snap.unlimited_mp = self.world.unlimited_mp;
        snap.function_locked = self.world.fkey_state == 2;
        snap.function_unlocked = !self.in_room_match() && self.world.can_use_battle_helpers();
        snap.stage_mode = self.world.mode == GameMode::Stage;
        snap.round_ending = self.world.round_counter != 0;
        snap.can_rematch = self.can_rematch();
        snap.playback = false;
        snap.hud_visible = self.world.hud_visible;
        snap.function_uses = [
            self.world.f6_uses as i32,
            self.world.f7_uses as i32,
            self.world.f8_uses as i32,
            self.world.f9_uses as i32,
        ];
        snap.hitbox_debug = self.router.input.frame_debugger_active;
        snap.sprite_smoothing = self.renderer.is_sprite_smoothing_enabled();
        snap.ground_blend = self.renderer.is_ground_blend_enabled();
        snap.lf2net = self.world.cheat_lf2net;

        snap.stage_id = self.world.stage_runtime.current_stage_id;
        snap.stage_phase = self.world.stage_runtime.current_phase as i32;
        snap.survival_wave = if self.world.is_survival_stage {
            self.world.survival_runtime.current_wave as i32
        } else {
            0
        };
        snap.waiting_for_files = self.waits_for_files();
        snap.missing_files = self.missing_files().count();
        snap.clean_bgm = self.audio.is_clean_kate_bgm_mode();
        snap.master_vol = self.master_volume_pct();
        snap.active_audio_ch = self.audio.active_channel_count() as usize;
        snap.loaded_sounds = self.audio.loaded_count();
        snap.kate_bgm = self.audio.active_kate_bgm_path().unwrap_or("").to_string();
        snap.wma_bgm = self.audio.bgm.wma_path().to_string();
        snap.wma_playing = self.audio.bgm.is_playing();
        snap.camera_x = self.world.camera_x;
        snap.battle_elapsed = self.world.battle_elapsed;

        if let Some(db) = self.db.as_ref() {
            let abg = active_background(db, self.active_bg_id, self.world.bg_index);
            snap.active_bg_id = abg.id;
            snap.active_bg_name = abg.name.clone();
            snap.active_bg_width = abg.width;
            snap.loaded_files = db.files.len();
            snap.roster_count = db.roster.len();
            snap.bg_count = db.backgrounds.len();

            snap.active_objects = self.world.pool.exists.iter().filter(|&&e| e).count();

            for i in self.world.starters() {
                let o = &self.world.pool.slots[i];
                let Some(f) = db.file(o.file_idx) else {
                    continue;
                };
                snap.fighters.push(FighterJson {
                    slot: i as i32,
                    id: f.id,
                    name: f.name.clone(),
                    owner: o.owner.max(0) as u32,
                    team: o.team,
                    hp: o.hp,
                    mp: o.mp,
                    x: o.x,
                    y: o.y,
                    z: o.z,
                    facing: i32::from(o.facing),
                    frame: o.frame_id1,
                    wtype: o.weapon_type,
                    follow: o.follow_order,
                });
            }

            snap.armies = self.armies(db);
            snap.human_players = build_human_players_json(
                self.router.scene,
                snap.in_battle,
                &self.router.char_select.slots,
                roster,
                &snap.fighters,
            );

            let opps = compute_world_visible_opponents(&self.world, db, seat);
            snap.opponents = opps
                .into_iter()
                .map(|e| OpponentJson {
                    slot: e.slot as i32,
                    hp: e.hp,
                    max_hp: e.max_hp,
                    x: e.x,
                    y: e.y,
                })
                .collect();

            let mut shown = 0usize;
            for i in 8..MAX_OBJECTS {
                if shown >= 25 {
                    break;
                }
                if !self.world.pool.exists[i] {
                    continue;
                }
                let o = &self.world.pool.slots[i];
                let Some(f) = db.file(o.file_idx) else {
                    continue;
                };
                shown += 1;
                snap.spawned_sample.push(SpawnedSampleJson {
                    slot: i as u32,
                    id: f.id,
                    obj_type: f.obj_type,
                    name: f.name.clone(),
                    hp: o.hp,
                    x: o.x,
                    y: o.y,
                    frame: o.frame_id1,
                });
            }
        }

        serialize_state_json(&snap)
    }

    /// Both armies of battle mode, planned on the setup page or fighting.
    fn armies(&self, db: &AssetDb) -> Vec<ArmyJson> {
        /// Milk and beer, the last kinds of unit, are not men.
        const DRINKS: usize = 2;

        let planned = self.router.scene == SceneId::BattleSetup;
        let armies = if planned {
            self.router.battle_setup.deployment()
        } else if self.in_battle() && self.world.mode == GameMode::Battle {
            self.world.battle_hud_ctx.clone()
        } else {
            return Vec::new();
        };
        let kinds = armies.slot_count as usize;
        let units = |team: usize| {
            let unit = |kind: usize| {
                let (id, cell) = (armies.unit_ids[kind], team * kinds + kind);
                let (cap, reserve) = (armies.active_caps[cell], armies.reserve_counts[cell]);
                let (on_field, alive, reserve) = if planned {
                    (cap, cap, reserve - cap)
                } else {
                    let (on_field, alive) = self.troops_on_field(db, team, id);
                    (on_field, alive, reserve)
                };
                ArmyUnitJson {
                    id,
                    on_field,
                    alive,
                    cap,
                    reserve,
                }
            };
            (0..kinds).map(unit).collect::<Vec<_>>()
        };
        let hud = &self.world.last_battle_hud;
        let numbers = [
            [
                armies.team1_formation,
                armies.team1_ratio_mode,
                armies.team1_defense,
                hud.team1_men,
                armies.team1_kills_or_deaths,
            ],
            [
                armies.team2_formation,
                armies.team2_ratio_mode,
                armies.team2_defense,
                hud.team2_men,
                armies.team2_kills_or_deaths,
            ],
        ];
        let army = |(team, [formation, size, defense, men, dead]): (usize, [i32; 5])| {
            let units = units(team);
            let soldiers = &units[..kinds.saturating_sub(DRINKS)];
            let leaders = (self.router.char_select.slots.iter())
                .filter(|seat| seat.joined && (seat.team == 1) == (team == 0));
            ArmyJson {
                formation,
                size,
                defense,
                label: format_battle_formation(formation, size, defense),
                men: if planned {
                    leaders.count() as i32 + soldiers.iter().map(|unit| unit.cap).sum::<i32>()
                } else {
                    men
                },
                reserve: soldiers.iter().map(|unit| unit.reserve).sum(),
                dead,
                units,
            }
        };
        numbers.into_iter().enumerate().map(army).collect()
    }

    /// How many of a unit an army has on the field, and how many of them still stand.
    fn troops_on_field(&self, db: &AssetDb, team: usize, id: i32) -> (i32, i32) {
        let pool = &self.world.pool;
        let file = db.file_idx_by_id(id as u32);
        (20..MAX_OBJECTS)
            .filter(|&slot| pool.exists[slot])
            .map(|slot| &pool.slots[slot])
            .filter(|troop| troop.player_index == team as i32 + 1 && Some(troop.file_idx) == file)
            .fold((0, 0), |(all, alive), troop| {
                (all + 1, alive + i32::from(troop.hp > 0))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ground_blend_defaults_on_and_is_reported_in_state_json() {
        let mut app = Lf2App::new(Edition::Vanilla, true);
        assert!(app.build_state_json().contains("\"groundBlend\":true"));
        app.set_ground_blend(false);
        assert!(app.build_state_json().contains("\"groundBlend\":false"));
    }
}
