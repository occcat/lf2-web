//! Live `DesktopEngineHost` adapter connecting `lf2-app::Lf2App` to the 64-bit native desktop
//! shell (`winit` + `wgpu` + `cpal` + `symphonia` + `notify`).
//!
//! The files come from a [`Library`]. An online room can bring another edition and other guests
//! along. When it is over, the game goes back to what it was started with.

use std::collections::VecDeque;
use std::fs;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};

use lf2_app::{HostCallbackEvent, Lf2App, RecentServers, SceneId, TouchPhase};
use lf2_core::constants::Edition;
use lf2_core::vfs::MemoryVfs;
use lf2_core::ObjectKey;
use lf2_data::guest_path;
use lf2_net::MatchLobby;
use lf2_stream::ShareSet;
#[cfg(not(target_arch = "wasm32"))]
use lf2_stream::{CasDiskCache, NativePackLoader};

use crate::gamepads::PadEvent;
use crate::host::{BgmCommand, DesktopEngineHost, WindowArea};
use crate::incoming::Incoming;
use crate::lend::Lender;
use crate::library::{Found, Library};
use crate::overlay::Shape;
use crate::room::{Fetching, RoomClient};
use crate::room_host::ROOM_POLL_MS;
use crate::saved_choice::Choice;
use crate::saved_controls;
use crate::saved_servers;
use crate::scaler::PictureRect;
use crate::sfx::SfxSender;
use crate::touch_host::TouchScreenHost;

/// What is in the VFS of the engine.
#[derive(Debug)]
pub(crate) struct Mounted {
    pub(crate) edition: Edition,
    /// The files of the edition came from other players.
    borrowed: bool,
    /// They have changed on the disk since.
    outdated: bool,
    pub(crate) files: usize,
    /// The guests whose files are all there.
    pub(crate) guests: Vec<Edition>,
}

impl Mounted {
    fn new(edition: Edition, found: Found) -> Self {
        Self {
            edition,
            borrowed: found.borrowed,
            outdated: false,
            files: found.files,
            guests: Vec::new(),
        }
    }

    fn add(&mut self, guest: Edition, files: usize) {
        self.files += files;
        self.guests.push(guest);
    }
}

/// Production 64-bit native host wrapping [`Lf2App`].
pub struct AppDesktopHost {
    pub(crate) app: Lf2App,
    /// The other player of a direct match is awaited here.
    pub(crate) lobby: Option<MatchLobby>,
    /// Where "Host Game" waits: on all networks this computer is in.
    pub(crate) host_ip: IpAddr,
    /// The seat in an online room, or the attempt to get one.
    pub(crate) room: Option<RoomClient>,
    /// What the others in a room call this player. Made up when it is first needed.
    pub(crate) room_name: String,
    /// Get ready in a room without being asked.
    pub(crate) room_unattended: bool,
    /// The fighter and the team that the command line named for the room it enters.
    pub(crate) room_choice: Option<(Option<ObjectKey>, Option<u32>)>,
    /// The run is about one match in a room and ends with it.
    pub(crate) room_run: bool,
    pub(crate) room_over: bool,
    pub(crate) room_seated: bool,
    /// Why such a run got no seat, or lost it.
    pub(crate) room_failure: Option<String>,
    /// Whether the files that a room needs may come from the others in it.
    pub(crate) room_fetching: Fetching,
    /// Whether the others in a room can have files from here.
    pub(crate) room_share: bool,
    pub(crate) lender: Option<Lender>,
    /// The files that are on their way from the others in a room.
    pub(crate) incoming: Option<Incoming>,
    pub(crate) library: Library,
    title: String,
    pub(crate) mounted: Mounted,
    /// The files of the edition that the game was started with, while a room plays another one.
    kept: Option<(MemoryVfs, Mounted)>,
    /// The guests that the player chose, or `None` for the usual ones. A room may bring others for
    /// as long as it lasts.
    chosen_guests: Option<Vec<Edition>>,
    /// The usual guests had to go for a direct match. They are back on the title screen.
    guests_away: bool,
    pending_bgm: VecDeque<BgmCommand>,
    fullscreen_toggle: bool,
    /// Where the player's control settings are kept. Without a place they last for this run.
    controls_dir: Option<PathBuf>,
    /// Where the lobby keeps the addresses and whether the player wants direct ways, and what is
    /// written there.
    lobby_dir: Option<PathBuf>,
    kept_servers: RecentServers,
    kept_direct: bool,
    /// Where it is kept whether movement is drawn between the ticks, and what was last said about it.
    kept_interpolation: Option<(PathBuf, bool)>,
    /// The keys on a touch screen, and their menu.
    pub(crate) touch: TouchScreenHost,
}

/// What cannot be written down lasts for this run.
pub(crate) fn report_unwritten(file: &Path, written: std::io::Result<()>) {
    if let Err(err) = written {
        eprintln!("[lf2-desktop] cannot write {}: {err}", file.display());
    }
}

impl AppDesktopHost {
    /// Creates a new `AppDesktopHost`, mounting available assets from `assets_dir` for `edition`
    /// and running `Lf2App::startup()`.
    pub fn load(assets_dir: PathBuf, edition: Edition) -> Result<Self, String> {
        Self::load_with_guests(assets_dir, edition, &[])
    }

    /// Like [`Self::load`], and the fighters of `guests` play along.
    pub fn load_with_guests(
        assets_dir: PathBuf,
        edition: Edition,
        guests: &[Edition],
    ) -> Result<Self, String> {
        Self::load_from(Library::new(assets_dir, edition, None), Some(guests))
    }

    /// Starts with the edition of `library` and with `guests`, or with the usual ones if that is
    /// `None` and their files are there. Without the edition itself nobody can be its guest, and
    /// [`Self::manifest_loaded`] is false.
    pub fn load_from(library: Library, guests: Option<&[Edition]>) -> Result<Self, String> {
        let edition = library.start();
        let mut app = Lf2App::new(edition, false);
        let found = library.mount(edition, &mut app.vfs)?;
        let mut mounted = Mounted::new(edition, found);
        let wanted = match guests {
            Some(guests) => guests.to_vec(),
            None => library.usual_guests(),
        };
        // The player does without guests that nobody asked for.
        let is_needed = guests.is_some();
        if found.files > 0 {
            for guest in wanted {
                match library.mount_guest(guest, &mut app.vfs) {
                    Ok(files) => mounted.add(guest, files),
                    Err(err) if is_needed => return Err(err),
                    Err(err) => eprintln!("[lf2-desktop] {err}"),
                }
            }
        }
        app.set_borrowed(found.borrowed);
        app.set_guests(&keys(&mounted.guests));
        let _ = app.startup();
        if let Some(err) = app
            .load_error
            .as_ref()
            .filter(|_| !mounted.guests.is_empty())
        {
            if is_needed {
                return Err(err.to_string());
            }
            eprintln!("[lf2-desktop] {err}");
            app.set_guests("");
            let _ = app.startup();
        }
        let mut host = Self::with_library(app, library, mounted);
        host.chosen_guests = guests.map(<[Edition]>::to_vec);
        Ok(host)
    }

    /// Around an engine that has everything already.
    #[cfg(test)]
    pub(crate) fn new(app: Lf2App, assets_dir: PathBuf, mounted_files: usize) -> Self {
        let library = Library::new(assets_dir, app.edition(), None);
        let mut mounted = Mounted::new(app.edition(), Found::default());
        mounted.files = mounted_files;
        mounted.guests = app.guests().collect();
        let guests = mounted.guests.clone();
        let mut host = Self::with_library(app, library, mounted);
        host.chosen_guests = Some(guests);
        host
    }

    fn with_library(app: Lf2App, library: Library, mounted: Mounted) -> Self {
        let title = window_title(&app);
        let mut host = Self {
            app,
            lobby: None,
            host_ip: Ipv4Addr::UNSPECIFIED.into(),
            room: None,
            room_name: String::new(),
            room_unattended: false,
            room_choice: None,
            room_run: false,
            room_over: false,
            room_seated: false,
            room_failure: None,
            room_fetching: Fetching::default(),
            room_share: true,
            lender: None,
            incoming: None,
            title,
            mounted,
            library,
            kept: None,
            chosen_guests: None,
            guests_away: false,
            pending_bgm: VecDeque::new(),
            fullscreen_toggle: false,
            controls_dir: None,
            lobby_dir: None,
            kept_servers: RecentServers::default(),
            kept_direct: true,
            kept_interpolation: None,
            touch: TouchScreenHost::default(),
        };
        host.drain_app_events();
        host
    }

    /// Loads `edition` with the fighters of `guests`. The scene and what its menus show stay as they
    /// are. After an error nothing of use may be loaded, so [`Self::load_own`] is next then. The
    /// error says what is missing.
    pub(crate) fn load_setup(
        &mut self,
        edition: Edition,
        guests: &[Edition],
    ) -> Result<(), String> {
        let is_new = self.mounted.edition != edition || self.mounted.outdated;
        if is_new {
            self.mount(edition)?;
            // Each edition has its own controls.
            self.app.router.p1_preset = 0;
            self.pending_bgm.push_back(BgmCommand::Edition(edition));
        }
        for &guest in guests {
            if !self.mounted.guests.contains(&guest) {
                let files = self.library.mount_guest(guest, &mut self.app.vfs)?;
                self.mounted.add(guest, files);
            }
        }
        let scene = self.app.router.scene;
        self.app.set_edition_index(edition.as_index());
        self.app.set_guests(&keys(guests));
        self.app.set_borrowed(self.mounted.borrowed);
        let loaded = self.app.reload_edition_assets();
        let awaited = self.library.incoming_paths();
        if !awaited.is_empty() {
            self.app.expect_files(&awaited);
        }
        if is_new {
            self.take_up_controls();
        }
        self.app.router.change_scene(scene, None);
        self.title = window_title(&self.app);
        match &self.app.load_error {
            Some(err) if !loaded => Err(err.to_string()),
            _ => Ok(()),
        }
    }

    /// Puts the files of `edition` in the place of those of another one.
    fn mount(&mut self, edition: Edition) -> Result<(), String> {
        let kept = self.kept.take_if(|(_, kept)| kept.edition == edition);
        let (vfs, mounted) = match kept {
            Some(kept) => kept,
            None => {
                let mut vfs = MemoryVfs::new();
                let found = self.library.mount(edition, &mut vfs)?;
                if found.files == 0 {
                    return Err(format!("there are no files of {}", edition.as_str()));
                }
                (vfs, Mounted::new(edition, found))
            }
        };
        let vfs = std::mem::replace(&mut self.app.vfs, vfs);
        let mounted = std::mem::replace(&mut self.mounted, mounted);
        if mounted.edition == self.library.start() && !mounted.outdated {
            // The player may have changed it, for example with packs.
            self.kept = Some((vfs, mounted));
        }
        Ok(())
    }

    /// The files of `sets` on the disk are new, so what is mounted of them is not. The next
    /// [`Self::load_setup`] takes the new ones.
    pub(crate) fn forget(&mut self, sets: &[ShareSet]) {
        let names = sets.iter().filter(|set| !self.library.owns(set));
        let names = names.filter_map(|set| Edition::from_key(set.edition()));
        let changed: Vec<Edition> = names.collect();
        let is_changed = |mounted: &Mounted| mounted.borrowed && changed.contains(&mounted.edition);
        self.kept.take_if(|(_, kept)| is_changed(kept));
        self.mounted.outdated |= is_changed(&self.mounted);
        let current = (&mut self.app.vfs, &mut self.mounted);
        let kept = self.kept.as_mut().map(|(vfs, mounted)| (vfs, mounted));
        for (vfs, mounted) in std::iter::once(current).chain(kept) {
            for guest in changed
                .iter()
                .filter(|guest| mounted.guests.contains(guest))
            {
                let folder = guest_path(*guest, "");
                let files = vfs.iter().map(|(path, _)| path.to_owned());
                let files: Vec<String> = files.filter(|path| path.starts_with(&folder)).collect();
                mounted.files -= files.iter().filter(|path| vfs.unlink(path)).count();
            }
            mounted.guests.retain(|guest| !changed.contains(guest));
        }
    }

    /// The guests that play along outside of a room.
    fn own_guests(&self) -> Vec<Edition> {
        let chosen = self.chosen_guests.clone();
        chosen.unwrap_or_else(|| self.library.usual_guests())
    }

    /// Goes back to what the player started the game with, once a room with something else is over.
    pub(crate) fn load_own(&mut self) {
        self.guests_away = false;
        let (edition, guests) = (self.library.start(), self.own_guests());
        let is_loaded = self.app.manifest_loaded && self.mounted.edition == edition;
        let is_there = |guest| self.mounted.guests.contains(guest);
        let is_current = !self.mounted.outdated && guests.iter().all(is_there);
        if is_loaded && is_current && self.app.guests().eq(guests.iter().copied()) {
            return;
        }
        if let Err(err) = self.load_setup(edition, &guests) {
            // They were there before, or nobody asked for them.
            eprintln!("[lf2-desktop] {err}");
            if !guests.is_empty() {
                if let Err(err) = self.load_setup(edition, &[]) {
                    eprintln!("[lf2-desktop] {err}");
                }
            }
        }
    }

    /// Sends away guests that the player did not ask for. The other side of a direct match may not
    /// have them, and a room can get them when everybody is there.
    pub(crate) fn leave_usual_guests(&mut self) {
        if self.chosen_guests.is_none() && self.app.guests().next().is_some() {
            if let Err(err) = self.load_setup(self.library.start(), &[]) {
                eprintln!("[lf2-desktop] {err}");
            }
            self.guests_away = true;
        }
    }

    /// Brings them back once the player is done.
    fn bring_usual_guests_back(&mut self) {
        let is_busy = self.lobby.is_some() || self.room.is_some() || self.app.is_online();
        if self.guests_away && !is_busy && self.app.router.scene == SceneId::Title {
            self.load_own();
        }
    }

    pub fn app(&self) -> &Lf2App {
        &self.app
    }

    pub fn app_mut(&mut self) -> &mut Lf2App {
        &mut self.app
    }

    pub fn mounted_files(&self) -> usize {
        self.mounted.files
    }

    pub fn manifest_loaded(&self) -> bool {
        self.app.manifest_loaded
    }

    /// Goes back to the control settings that the player saved in an earlier run, and keeps new ones
    /// in the same directory.
    pub fn keep_controls_in(&mut self, dir: PathBuf) {
        self.controls_dir = Some(dir);
        self.take_up_controls();
    }

    /// Goes back to the control settings that the player saved in the edition that is loaded now.
    fn take_up_controls(&mut self) {
        if let Some(saved) = self.app.router.saved_controls().cloned() {
            return self.app.router.save_controls(saved);
        }
        let Some(dir) = &self.controls_dir else {
            return;
        };
        let edition = self.app.edition();
        let file = saved_controls::file(dir, edition);
        let text = saved_controls::read(dir, edition).unwrap_or_else(|err| {
            eprintln!("[lf2-desktop] cannot read {}: {err}", file.display());
            Some(String::new())
        });
        if text.is_some_and(|text| !self.app.restore_controls(&text)) {
            let file = file.display();
            eprintln!("[lf2-desktop] {file} has no usable controls, the default ones are in use");
        }
    }

    /// Goes back to what the player did in the lobby in earlier runs, and keeps what is new in the
    /// same directory: the addresses, and whether there can be direct ways.
    pub fn keep_lobby_in(&mut self, dir: PathBuf) {
        let text = saved_servers::read(&dir).unwrap_or_else(|err| {
            let file = saved_servers::file(&dir);
            eprintln!("[lf2-desktop] cannot read {}: {err}", file.display());
            None
        });
        let recent = RecentServers::parse(&text.unwrap_or_default());
        self.kept_servers = recent.clone();
        self.app.router.net_lobby.set_recent(recent);
        self.kept_direct = Choice::Direct.read(&dir).unwrap_or_else(|err| {
            let file = Choice::Direct.file(&dir);
            eprintln!("[lf2-desktop] cannot read {}: {err}", file.display());
            false // It may say so, and then the others must not see the address.
        });
        self.app.router.net_lobby.direct = self.kept_direct;
        self.lobby_dir = Some(dir);
    }

    /// Reaches the others in a room by way of the relay only, for now and not in the next run.
    pub(crate) fn do_without_direct(&mut self) {
        self.app.router.net_lobby.direct = false;
        self.kept_direct = false;
    }

    /// Writes down what has changed in the lobby and is meant to last.
    fn keep_lobby(&mut self) {
        let lobby = &self.app.router.net_lobby;
        let (recent, direct) = (&lobby.recent, lobby.direct);
        if *recent != self.kept_servers {
            self.kept_servers = recent.clone();
            if let Some(dir) = &self.lobby_dir {
                let written = saved_servers::write(dir, &recent.to_text());
                report_unwritten(&saved_servers::file(dir), written);
            }
        }
        if direct != self.kept_direct {
            self.kept_direct = direct;
            if let Some(dir) = &self.lobby_dir {
                let written = Choice::Direct.write(dir, direct);
                report_unwritten(&Choice::Direct.file(dir), written);
            }
        }
    }

    /// Draws movement between the ticks if the player wanted it in an earlier run, and keeps it in
    /// the same directory when that changes in the menu. What the command line `said` comes first,
    /// for now and not in the next run.
    pub fn keep_interpolation_in(&mut self, dir: PathBuf, said: Option<bool>) {
        let on = said.unwrap_or_else(|| {
            Choice::Interpolation.read(&dir).unwrap_or_else(|err| {
                let file = Choice::Interpolation.file(&dir);
                eprintln!("[lf2-desktop] cannot read {}: {err}", file.display());
                true
            })
        });
        self.app.set_subtick_interpolation(on);
        self.kept_interpolation = Some((dir, on));
    }

    fn keep_interpolation(&mut self) {
        let on = self.app.subtick_interpolation();
        if let Some((dir, kept)) = self.kept_interpolation.as_mut() {
            if *kept != on {
                *kept = on;
                let written = Choice::Interpolation.write(dir, on);
                report_unwritten(&Choice::Interpolation.file(dir), written);
            }
        }
    }

    fn write_controls(&mut self, edition: Edition, text: &str) {
        let written = match &self.controls_dir {
            Some(dir) => saved_controls::write(dir, edition, text).map_err(|err| {
                let file = saved_controls::file(dir, edition);
                format!("cannot write {}: {err}", file.display())
            }),
            None => Err("there is no directory for the controls".into()),
        };
        if let Err(err) = written {
            eprintln!("[lf2-desktop] {err}");
            self.app.controls_not_kept();
        }
    }

    /// Spawns a non-blocking background thread to stream, verify (all 4 security guards),
    /// decode, and enqueue a content-addressed pack into `Lf2App::mount_queue()` for
    /// zero-frame-drop tick-boundary mounting. What was fetched stays below `cache_dir`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn mount_pack_async(&self, url_or_path: &str, cache_dir: &Path) {
        let cas_root = cache_dir.join("lf2-cas-v1");
        let cache = CasDiskCache::new(&cas_root).ok();
        let loader = NativePackLoader::new(cache);
        let queue = self.app.mount_queue();
        let src = url_or_path.to_owned();
        let _ = std::thread::Builder::new()
            .name("lf2-pack-mount".into())
            .spawn(
                move || match loader.spawn_fetch_pack(src.clone(), queue).join() {
                    Ok(Ok(stats)) => {
                        eprintln!(
                            "[lf2-desktop] queued pack '{}' (cache={}, http={}, decoded={} B)",
                            src,
                            stats.blobs_from_cache,
                            stats.blobs_from_http,
                            stats.decoded_bytes_total
                        );
                    }
                    Ok(Err(err)) => {
                        eprintln!("[lf2-desktop] pack '{}' rejected: {err}", src);
                    }
                    Err(_) => {
                        eprintln!("[lf2-desktop] pack '{}' loader thread panicked", src);
                    }
                },
            );
    }

    pub(crate) fn drain_app_events(&mut self) {
        for ev in self.app.drain_host_events() {
            match ev {
                HostCallbackEvent::BgmPlay {
                    wma_path,
                    volume,
                    looping,
                    ..
                } => self.pending_bgm.push_back(BgmCommand::Play {
                    path: wma_path,
                    volume: volume.clamp(0, 100) as u8,
                    looping,
                }),
                HostCallbackEvent::BgmStop => self.pending_bgm.push_back(BgmCommand::Stop),
                HostCallbackEvent::BgmPause(p) => self.pending_bgm.push_back(BgmCommand::Pause(p)),
                HostCallbackEvent::BgmVolume(v) => {
                    self.pending_bgm
                        .push_back(BgmCommand::SetVolume(v.clamp(0, 100) as u8));
                }
                HostCallbackEvent::ToggleFullscreen => self.fullscreen_toggle ^= true,
                HostCallbackEvent::ControlsSaved { edition, text } => {
                    self.write_controls(edition, &text);
                }
                HostCallbackEvent::NetHost { port } => self.host_from_menu(port),
                HostCallbackEvent::NetConnect { ip, port } => self.join_from_menu(&ip, port),
                HostCallbackEvent::NetCancel => self.lobby = None,
                HostCallbackEvent::Room(command) => self.room_command(command),
                // Only in the browser: outside it the game shows its own screens for these.
                HostCallbackEvent::ShowKateModal | HostCallbackEvent::OpenOnline => {}
                HostCallbackEvent::QuitRequested => {}
            }
        }
    }
}

impl DesktopEngineHost for AppDesktopHost {
    fn on_key(&mut self, vk: u8, down: bool) {
        if self.panel_key(vk, down) {
            return;
        }
        self.room_key(vk, down);
        if down {
            self.app.send_vk_down(vk);
        } else {
            self.app.send_vk_up(vk);
        }
        self.drain_app_events();
    }

    fn on_pad(&mut self, event: PadEvent) {
        if self.panel_pad(&event) {
            return;
        }
        match event {
            PadEvent::Connected(pad) => self.app.connect_pad(pad),
            PadEvent::Disconnected(pad) => self.app.disconnect_pad(pad),
            PadEvent::Button {
                pad,
                button,
                is_down,
            } => {
                if let Some(key) = self.app.pad_button(pad, button, is_down) {
                    self.room_key(key as u8, is_down);
                }
            }
            PadEvent::Stick { pad, x, y } => self.app.pad_stick(pad, x, y),
        }
        self.drain_app_events();
    }

    fn on_focus_lost(&mut self) {
        if let Some(room) = self.room.as_ref() {
            room.clear_input(&mut self.app);
        }
        self.lift_fingers();
    }

    fn takes_text(&self) -> bool {
        self.app.takes_text()
    }

    fn on_paste(&mut self, text: &str) {
        self.app.paste_text(text);
    }

    fn on_mouse(&mut self, x: i32, y: i32, buttons: u32) {
        if !self.panel_mouse(x, y, buttons) {
            self.app.set_mouse(x, y, buttons);
        }
    }

    fn on_window(&mut self, area: WindowArea) {
        self.touch_window(area);
    }

    fn on_finger(&mut self, finger: u64, phase: TouchPhase, x: f32, y: f32) {
        self.touch_finger(finger, phase, x, y);
    }

    fn picture_rect(&self) -> Option<PictureRect> {
        self.touch_picture()
    }

    fn overlay(&mut self) -> &[Shape] {
        self.touch_shapes()
    }

    fn tick(&mut self, dt_ms: f64) -> bool {
        self.poll_lobby(dt_ms);
        self.poll_room(dt_ms);
        let keep = self.app.tick_with_dt_ms(dt_ms);
        if let Some(room) = self.room.as_mut() {
            // At once, not with the next call: the others wait for it.
            room.exchange(&mut self.app);
        }
        self.drain_app_events();
        self.keep_lobby();
        self.keep_interpolation();
        self.tick_touch(dt_ms);
        self.bring_usual_guests_back();
        keep && !self.room_over
    }

    fn take_fullscreen_toggle(&mut self) -> bool {
        std::mem::take(&mut self.fullscreen_toggle)
    }

    fn ms_until_next_step(&self) -> f64 {
        let step = self.app.ms_until_next_step();
        // The frames of a room match come from the relay, not from the clock.
        match self.room {
            Some(_) => step.min(ROOM_POLL_MS),
            None => step,
        }
    }

    fn runs_in_real_time(&self) -> bool {
        self.room_run
    }

    fn others_wait(&self) -> bool {
        self.room.is_some() || self.app.rollback.is_some()
    }

    fn failure(&self) -> Option<String> {
        self.room_failure.clone()
    }

    fn frame_serial(&self) -> u32 {
        self.app.frame_serial()
    }

    fn wants_frame(&self) -> bool {
        self.app.needs_render() || self.touch_changes()
    }

    fn rgba_framebuffer(&mut self) -> &[u8] {
        self.app.software_picture().as_rgba_bytes()
    }

    fn game(&mut self) -> Option<&mut Lf2App> {
        Some(&mut self.app)
    }

    fn mix_audio(&mut self, out_stereo_f32: &mut [f32]) {
        if self.app.online.catching_up {
            out_stereo_f32.fill(0.0);
        } else {
            self.app.audio.mix_f32(out_stereo_f32);
        }
    }

    fn stream_sfx(&mut self, sfx: &mut SfxSender) -> bool {
        if !self.app.audio.is_streaming() {
            self.app.audio_stream_begin();
        }
        self.app.audio.advance_stream(sfx.take_played_frames());
        let commands = self.app.audio_stream_commands();
        sfx.send(commands, &mut self.app.audio);
        if !sfx.is_open() {
            self.app.audio_stream_end();
        }
        sfx.is_open()
    }

    fn take_bgm_command(&mut self) -> Option<BgmCommand> {
        self.pending_bgm.pop_front()
    }

    fn on_files_changed(&mut self, paths: &[PathBuf]) {
        if self.mounted.edition != self.library.start() {
            // They belong to the edition that is put aside. It is read again later.
            self.kept = None;
            return;
        }
        let mut need_data_reload = false;
        for path in paths {
            let Ok(rel) = path.strip_prefix(self.library.own()) else {
                continue;
            };
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            let lower = rel_str.to_ascii_lowercase();
            if !is_engine_asset_ext(&lower) {
                continue;
            }
            if let Ok(bytes) = fs::read(path) {
                if lower.ends_with(".lua") {
                    if let Ok(src) = String::from_utf8(bytes.clone()) {
                        self.app.vfs.write_file(&rel_str, bytes);
                        if !self.app.is_online() {
                            self.app.queue_lua_hot_reload(&rel_str, &src);
                        }
                    }
                } else {
                    self.app.vfs.write_file(&rel_str, bytes);
                    if lower.ends_with(".bmp") {
                        let _ = self.app.renderer.release_texture(&self.app.vfs, &rel_str);
                        self.app.request_redraw();
                    } else if lower.ends_with(".dat") || lower.ends_with(".txt") {
                        need_data_reload = true;
                    }
                }
            }
        }
        if need_data_reload && !self.app.is_online() {
            let _ = self.app.reload_edition_assets();
            self.drain_app_events();
        }
    }

    fn edition(&self) -> Option<Edition> {
        Some(self.app.edition())
    }

    fn window_title(&self) -> &str {
        &self.title
    }
}

pub(crate) fn is_engine_asset_ext(lower_path: &str) -> bool {
    lower_path.ends_with(".dat")
        || lower_path.ends_with(".txt")
        || lower_path.ends_with(".bmp")
        || lower_path.ends_with(".wav")
        || lower_path.ends_with(".lua")
}

/// The names of `editions` as the engine reads them.
fn keys(editions: &[Edition]) -> String {
    let names: Vec<&str> = editions.iter().map(|edition| edition.as_str()).collect();
    names.join(",")
}

fn window_title(app: &Lf2App) -> String {
    let guests: String = app.guests().map(|g| format!(" + {}", g.as_str())).collect();
    format!(
        "LF2 · Pure Rust 64-Bit ({}{guests}{})",
        app.edition().as_str(),
        if app.manifest_loaded {
            ""
        } else {
            " · No Assets"
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::FB_BYTE_LEN;
    use lf2_app::devices::Device;
    use lf2_app::scenes::options::{device_box, key_box, FULLSCREEN_BUTTON, SAVE_BUTTON};
    use lf2_app::{CharSelectPhase, MatchOption, NetLobbyState, VISIBLE_MODES};
    use lf2_core::constants::VirtualKey;
    use lf2_core::{CtrlAction, GameMode, GUEST_ID_SPAN};
    use lf2_render::Rect;
    use lf2_testkit::synthetic::synthetic_vfs;
    use serde_json::{json, Value};
    use std::collections::BTreeSet;

    #[test]
    fn app_desktop_host_loads_empty_dir_and_ticks_cleanly() {
        let mut host =
            AppDesktopHost::load(PathBuf::from("/nonexistent-lf2-dir"), Edition::Vanilla)
                .expect("graceful startup without assets");
        assert!(!host.manifest_loaded());
        assert_eq!(host.mounted_files(), 0);
        assert!(host.tick(33.0));
        assert_eq!(host.rgba_framebuffer().len(), FB_BYTE_LEN);
        let mut pcm = [1.0f32; 256];
        host.mix_audio(&mut pcm);
        assert!(pcm.iter().all(|&s| s == 0.0));
    }

    /// Writes the files of a made-up edition below `dir`, each under all of `folders`.
    fn write_files(dir: &Path, folders: &[&str]) {
        for (path, bytes) in synthetic_vfs().iter() {
            for folder in folders {
                let file = dir.join(folder).join(path);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, bytes).unwrap();
            }
        }
    }

    fn guests_of(host: &AppDesktopHost) -> Vec<Edition> {
        assert!(host.manifest_loaded());
        host.app.guests().collect()
    }

    #[test]
    fn a_raw_directory_has_its_guests_in_a_folder_of_their_own() {
        let root = std::env::temp_dir().join(format!("lf2_raw_guests_{}", std::process::id()));
        let load = |guests: &[Edition]| {
            AppDesktopHost::load_with_guests(root.clone(), Edition::Kate3, guests)
        };
        // Nobody can be a guest of an edition that is not there. The notice for that is another one.
        assert_eq!(load(&[Edition::Ntsd]).unwrap().mounted_files(), 0);

        write_files(&root, &[""]);
        let err = load(&[Edition::Ntsd]).err().unwrap();
        assert!(err.contains("guest/ntsd/data/data.txt"), "{err}");
        assert_eq!(guests_of(&load(&[]).unwrap()), []);

        write_files(&root, &["guest/ntsd"]);
        assert_eq!(guests_of(&load(&[Edition::Ntsd]).unwrap()), [Edition::Ntsd]);
        assert_eq!(guests_of(&load(&[]).unwrap()), []);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn packed_guests_bring_what_their_list_names() {
        let root = std::env::temp_dir().join(format!("lf2_packed_guests_{}", std::process::id()));
        let load = |guests: &[Edition]| {
            AppDesktopHost::load_with_guests(root.clone(), Edition::Kate3, guests)
        };
        write_files(&root, &["cas"]);
        let vfs = synthetic_vfs();
        let mut paths: Vec<&str> = vfs.iter().map(|(path, _)| path).collect();
        paths.sort_unstable();
        let files = paths
            .iter()
            .map(|path| (path.to_string(), json!({"url": format!("cas/{path}")})));
        let files: serde_json::Map<String, Value> = files.collect();
        for folder in ["manifests", "guests"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        for edition in ["ver3", "ntsd"] {
            let manifest = json!({"edition": edition, "files": files}).to_string();
            fs::write(root.join(format!("manifests/{edition}.json")), manifest).unwrap();
        }
        let alone = load(&[]).unwrap();
        assert_eq!(
            (alone.mounted_files(), guests_of(&alone)),
            (paths.len(), vec![])
        );

        let list = root.join("guests/ntsd.json");
        let err = load(&[Edition::Ntsd]).err().unwrap();
        assert!(err.contains("--guests-only"), "{err}");
        // Arenas are for hosts only.
        let named: Vec<&str> = paths
            .iter()
            .copied()
            .filter(|path| !path.starts_with("bg/"))
            .collect();
        assert!(named.len() < paths.len());
        fs::write(
            &list,
            json!({"edition": "ntsd", "paths": named}).to_string(),
        )
        .unwrap();
        let host = load(&[Edition::Ntsd]).unwrap();
        assert_eq!(guests_of(&host), [Edition::Ntsd]);
        assert_eq!(host.mounted_files(), paths.len() + named.len());
        for path in &paths {
            let is_there = host.app.vfs.exists(&guest_path(Edition::Ntsd, path));
            assert_eq!(is_there, named.contains(path), "{path}");
        }

        // One that is gone is not found out in the middle of a match.
        let more = [named.as_slice(), &["sprite/gone.bmp"]].concat();
        fs::write(&list, json!({"edition": "ntsd", "paths": more}).to_string()).unwrap();
        let err = load(&[Edition::Ntsd]).err().unwrap();
        assert!(
            err.starts_with("1 files of the guest ntsd are missing"),
            "{err}"
        );
        fs::write(&list, "{}").unwrap();
        let err = load(&[Edition::Ntsd]).err().unwrap();
        assert!(err.contains("names no files"), "{err}");
        fs::remove_dir_all(&root).unwrap();
    }

    /// The program with the real files, played with nothing but its keys.
    struct Player(AppDesktopHost);

    impl Player {
        fn starts(edition: Edition, guest: Edition) -> Self {
            let dist = lf2_testkit::dist::DistDir::locate().root().to_path_buf();
            let mut player =
                Self(AppDesktopHost::load_with_guests(dist, edition, &[guest]).unwrap());
            assert!(player.0.window_title().contains(guest.as_str()));
            player.waits_until("the title", |app| app.router.scene == SceneId::Title);
            player
        }

        fn waits_until(&mut self, what: &str, done: impl Fn(&Lf2App) -> bool) {
            for _ in 0..600 {
                if done(&self.0.app) {
                    return;
                }
                assert!(self.0.tick(33.0));
            }
            panic!("no {what} but {:?}", self.0.app.router.scene);
        }

        fn presses(&mut self, action: CtrlAction) {
            let key = self.0.app.router.control_cfg.players[0].keys[action as usize] as u8;
            for down in [true, false] {
                self.0.on_key(key, down);
                assert!(self.0.tick(33.0));
            }
        }

        /// From the title to a match of `mode` as `fighter`, with computers as the menu has them.
        fn plays(&mut self, mode: GameMode, fighter: u32) {
            let key = VirtualKey::Return.as_u8();
            self.0.on_key(key, true);
            self.0.on_key(key, false);
            self.waits_until("list of modes", |app| {
                app.router.scene == SceneId::ModeSelect
            });
            let row = VISIBLE_MODES.iter().position(|&m| m == mode).unwrap();
            for _ in 0..row {
                self.presses(CtrlAction::Down);
            }
            self.presses(CtrlAction::Attack);
            assert_eq!(self.0.app.router.scene, SceneId::CharSelect);
            self.presses(CtrlAction::Attack);
            let chosen = |app: &Lf2App| {
                let seat = &app.router.char_select.slots[0];
                app.db.as_ref().unwrap().roster[seat.roster_idx].id
            };
            for _ in 0..60 {
                if chosen(&self.0.app) != fighter {
                    self.presses(CtrlAction::Right);
                }
            }
            assert_eq!(chosen(&self.0.app), fighter);
            // Agrees to everything else that the menu asks, up to its last page.
            let phase = |app: &Lf2App| app.router.char_select.phase;
            for _ in 0..600 {
                match phase(&self.0.app) {
                    CharSelectPhase::MatchOptions => break,
                    _ => self.presses(CtrlAction::Attack),
                }
            }
            assert_eq!(phase(&self.0.app), CharSelectPhase::MatchOptions);
            while self.0.app.router.char_select.option != MatchOption::Fight {
                self.presses(CtrlAction::Up);
            }
            self.presses(CtrlAction::Attack);
            self.waits_until("match", Lf2App::in_battle);
        }
    }

    /// Kate's people in NTSD and the other way around: selection, a versus match and a stage.
    #[test]
    #[ignore = "requires dist/"]
    fn real_guests_are_played_from_the_title_on() {
        std::thread::scope(|scope| {
            for (host, guest, fighters) in [
                (Edition::Ntsd, Edition::Kate3, [8, 11]),
                (Edition::Kate3, Edition::Ntsd, [2, 1]),
            ] {
                scope.spawn(move || {
                    for (mode, original) in
                        [GameMode::Vs, GameMode::Stage].into_iter().zip(fighters)
                    {
                        let mut player = Player::starts(host, guest);
                        let fighter = GUEST_ID_SPAN + original;
                        player.plays(mode, fighter);
                        let what = format!("{original} of {guest:?} in {mode:?} of {host:?}");
                        let app = &player.0.app;
                        let db = app.db.clone().unwrap();
                        assert_eq!(app.world.mode, mode, "{what}");
                        let file = |app: &Lf2App| db.file(app.world.pool.slots[0].file_idx);
                        assert_eq!(file(app).unwrap().id, fighter, "{what}");
                        let start = app.world.pool.slots[0].x;

                        // Walks and hits for half a minute. The picture moves, and there is sound.
                        let right =
                            app.router.control_cfg.players[0].keys[CtrlAction::Right as usize];
                        player.0.on_key(right as u8, true);
                        for _ in 0..30 {
                            assert!(player.0.tick(33.0));
                        }
                        player.0.on_key(right as u8, false);
                        assert!(player.0.app.world.pool.slots[0].x > start, "{what} walks");
                        let mut loudest = 0.0f32;
                        for _ in 0..450 {
                            player.presses(CtrlAction::Attack);
                            let mut pcm = [0.0f32; 2940];
                            player.0.mix_audio(&mut pcm);
                            loudest = pcm.iter().fold(loudest, |most, s| most.max(s.abs()));
                        }
                        assert!(loudest > 0.0, "{what} is silent");
                        let picture = player.0.rgba_framebuffer();
                        let colours: BTreeSet<&[u8]> = picture.chunks_exact(4).collect();
                        assert!(colours.len() > 50, "{what}: {} colours", colours.len());
                    }
                });
            }
        });
    }

    #[test]
    fn the_fullscreen_button_of_the_control_settings_reaches_the_window() {
        let mut host =
            AppDesktopHost::load(PathBuf::from("/nonexistent-lf2-dir"), Edition::Vanilla)
                .expect("graceful startup without assets");
        host.app.router.change_scene(SceneId::Options, None);
        assert!(!host.take_fullscreen_toggle());
        host.on_mouse(FULLSCREEN_BUTTON.x, FULLSCREEN_BUTTON.y, 1);
        assert!(host.tick(33.0));
        assert!(host.take_fullscreen_toggle());
        assert!(!host.take_fullscreen_toggle(), "reported once");
    }

    #[test]
    fn control_settings_are_there_again_in_the_next_run() {
        let root = std::env::temp_dir().join(format!("lf2_controls_test_{}", std::process::id()));
        let dir = root.join("made/when/needed");
        let start = |edition, dir: &Path| {
            let mut host = AppDesktopHost::load(PathBuf::from("/nonexistent-lf2-dir"), edition)
                .expect("graceful startup without assets");
            host.keep_controls_in(dir.to_path_buf());
            host
        };
        let up = |host: &AppDesktopHost| host.app.router.control_cfg.action_key(0, CtrlAction::Up);
        let notice = |host: &AppDesktopHost| host.app.router.title.notice;
        let click = |host: &mut AppDesktopHost, area: Rect| {
            for buttons in [1, 0] {
                host.on_mouse(area.x, area.y, buttons);
                assert!(host.tick(33.0));
            }
        };
        let change_up_to_t = |host: &mut AppDesktopHost| {
            host.app.router.change_scene(SceneId::Options, None);
            click(host, key_box(0, 0));
            host.on_key(b'T', true);
            host.on_key(b'T', false);
            click(host, SAVE_BUTTON);
            assert_eq!(host.app.router.scene, SceneId::Title);
            assert_eq!(up(host), i32::from(b'T'));
        };

        let mut host = start(Edition::Kate1, &dir);
        let default = up(&host);
        assert_ne!(default, i32::from(b'T'));
        assert!(!dir.exists(), "nothing was saved yet");
        change_up_to_t(&mut host);
        assert_eq!(notice(&host), None);

        let host = start(Edition::Kate1, &dir);
        assert_eq!((up(&host), notice(&host)), (i32::from(b'T'), None));
        let host = start(Edition::Kate2, &dir);
        assert_eq!((up(&host), notice(&host)), (default, None), "has its own");

        // Half of the file is missing.
        let file = saved_controls::file(&dir, Edition::Kate1);
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            1,
            "nothing but the file"
        );
        fs::write(&file, &text[..text.len() / 2]).unwrap();
        let mut host = start(Edition::Kate1, &dir);
        assert_eq!(up(&host), default);
        assert!(notice(&host).unwrap().contains("cannot be read"));
        change_up_to_t(&mut host);
        assert_eq!(fs::read_to_string(&file).unwrap(), text);

        // A file stands where the directory should be.
        let mut host = start(Edition::Kate1, &file);
        change_up_to_t(&mut host);
        assert!(notice(&host).unwrap().contains("could not be stored"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_gamepad_is_chosen_for_the_next_run_too() {
        let root = std::env::temp_dir().join(format!("lf2_pads_test_{}", std::process::id()));
        let start = || {
            let nowhere = PathBuf::from("/nonexistent-lf2-dir");
            let mut host = AppDesktopHost::load(nowhere, Edition::Kate1)
                .expect("graceful startup without assets");
            host.keep_controls_in(root.clone());
            // Another number each time, as systems do it.
            host.on_pad(PadEvent::Connected(std::process::id() as i32));
            host
        };
        let press = |host: &mut AppDesktopHost, button: u8| {
            for is_down in [true, false] {
                host.on_pad(PadEvent::Button {
                    pad: std::process::id() as i32,
                    button,
                    is_down,
                });
            }
            assert!(host.tick(33.0));
        };
        let device = |host: &AppDesktopHost| Device::of(&host.app.router.control_cfg.players[0]);
        let attack = |host: &AppDesktopHost| {
            let input = &host.app.router.input;
            input.is_player_key_just_pressed(&host.app.router.control_cfg, 0, CtrlAction::Attack)
        };

        let mut host = start();
        assert_eq!(device(&host), Device::Keyboard);
        host.app.router.change_scene(SceneId::Options, None);
        for area in [device_box(0), key_box(0, 4)] {
            for buttons in [1, 0] {
                host.on_mouse(area.x + area.w - 2, area.y + 2, buttons);
                assert!(host.tick(33.0));
            }
        }
        press(&mut host, 3);
        for buttons in [1, 0] {
            host.on_mouse(SAVE_BUTTON.x, SAVE_BUTTON.y, buttons);
            assert!(host.tick(33.0));
        }
        assert_eq!(host.app.router.scene, SceneId::Title);

        let mut host = start();
        assert_eq!(device(&host), Device::Pad(0));
        for (button, attacks) in [(2, false), (3, true)] {
            let pad = std::process::id() as i32;
            let is_down = true;
            host.on_pad(PadEvent::Button {
                pad,
                button,
                is_down,
            });
            assert_eq!(attack(&host), attacks, "button {button}");
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn addresses_of_the_lobby_are_there_again_in_the_next_run() {
        let root = std::env::temp_dir().join(format!("lf2_servers_test_{}", std::process::id()));
        let dir = root.join("made/when/needed");
        let start = |dir: &Path| {
            let mut host =
                AppDesktopHost::load(PathBuf::from("/nonexistent-lf2-dir"), Edition::Kate1)
                    .expect("graceful startup without assets");
            host.keep_lobby_in(dir.to_path_buf());
            host.app.router.change_scene(SceneId::NetLobby, None);
            host
        };
        let tap = |host: &mut AppDesktopHost, vk: VirtualKey| {
            host.on_key(vk.as_u8(), true);
            host.on_key(vk.as_u8(), false);
            assert!(host.tick(33.0));
        };

        let mut host = start(&dir);
        assert_eq!(host.app.router.net_lobby.room_server, "127.0.0.1");
        assert!(!host.takes_text());
        host.on_paste("10.7.3.2:90");
        assert_eq!(host.app.router.net_lobby.room_server, "127.0.0.1", "no box");
        // "Online Room", then the address from the clipboard.
        host.app.router.net_lobby.cursor = 2;
        tap(&mut host, VirtualKey::Return);
        assert_eq!(
            host.app.router.net_lobby.state,
            NetLobbyState::RoomServerInput
        );
        assert!(host.takes_text());
        host.on_paste("tcp://Relay.Example:80/");
        assert_eq!(host.app.router.net_lobby.room_server, "relay.example:80");
        assert!(host.tick(33.0));
        assert!(!dir.exists(), "nothing worked yet");

        // The room service gave a seat, and later an opponent started a match.
        let lobby = &mut host.app.router.net_lobby;
        lobby.state = NetLobbyState::RoomConnecting;
        lobby.show_room();
        assert!(host.tick(33.0));
        let file = saved_servers::file(&dir);
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "room relay.example:80\n"
        );
        let lobby = &mut host.app.router.net_lobby;
        lobby.dialed = "10.7.3.2:90".into();
        lobby.remember_host();
        assert!(host.tick(33.0));
        let text = "host 10.7.3.2:90\nroom relay.example:80\n";
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            1,
            "nothing but the file"
        );

        let host = start(&dir);
        let lobby = &host.app.router.net_lobby;
        assert_eq!(
            lobby.room_server, "relay.example:80",
            "where the player was"
        );
        assert_eq!(lobby.recent.hosts, ["10.7.3.2:90"]);

        // A file stands where the directory should be: the addresses last for this run.
        let mut host = start(&file);
        assert!(host.app.router.net_lobby.recent.rooms.is_empty());
        host.app.router.net_lobby.dialed = "10.7.3.9".into();
        host.app.router.net_lobby.remember_host();
        assert!(host.tick(33.0));
        assert_eq!(host.app.router.net_lobby.recent.hosts, ["10.7.3.9"]);
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn whoever_does_without_direct_ways_does_so_in_the_next_run_too() {
        let root = std::env::temp_dir().join(format!("lf2_direct_test_{}", std::process::id()));
        let start = |dir: &Path| {
            let mut host =
                AppDesktopHost::load(PathBuf::from("/nonexistent-lf2-dir"), Edition::Kate1)
                    .expect("graceful startup without assets");
            host.keep_lobby_in(dir.to_path_buf());
            host.app.router.change_scene(SceneId::NetLobby, None);
            host.app.router.net_lobby.state = NetLobbyState::RoomCodeInput;
            host
        };
        let change = |host: &mut AppDesktopHost| {
            host.on_key(VirtualKey::Right.as_u8(), true);
            host.on_key(VirtualKey::Right.as_u8(), false);
            assert!(host.tick(33.0));
        };
        let is_direct = |host: &AppDesktopHost| host.app.router.net_lobby.direct;

        let mut host = start(&root);
        assert!(is_direct(&host) && host.tick(33.0) && !root.exists());
        change(&mut host);
        assert!(!is_direct(&host) && !is_direct(&start(&root)));
        change(&mut host);
        assert!(is_direct(&host) && is_direct(&start(&root)));

        // The command line says no for one run.
        let mut host = start(&root);
        host.do_without_direct();
        assert!(host.tick(33.0) && !is_direct(&host));
        assert!(is_direct(&start(&root)));

        // Nobody knows what was meant here, and a directory cannot be read.
        let file = Choice::Direct.file(&root);
        fs::write(&file, "of").unwrap();
        assert!(!is_direct(&start(&root)));
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        assert!(!is_direct(&start(&root)));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn smooth_motion_is_chosen_in_the_menu_and_stays_that_way() {
        let root = std::env::temp_dir().join(format!("lf2_smooth_test_{}", std::process::id()));
        let start = |said: Option<bool>| {
            let mut host =
                AppDesktopHost::load(PathBuf::from("/nonexistent-lf2-dir"), Edition::Kate1)
                    .expect("graceful startup without assets");
            host.keep_interpolation_in(root.clone(), said);
            host.app.offer_subtick_interpolation();
            host.app.router.change_scene(SceneId::Options, None);
            host
        };
        let change = |host: &mut AppDesktopHost| {
            host.on_key(VirtualKey::Left.as_u8(), true);
            host.on_key(VirtualKey::Left.as_u8(), false);
            assert!(host.tick(33.0));
        };
        let is_smooth = |host: &AppDesktopHost| {
            let on = host.app.subtick_interpolation();
            assert_eq!(host.app.router.options.interpolation, Some(on));
            on
        };

        // Nobody has chosen anything yet, and looking at the page is no choice.
        let mut host = start(None);
        assert!(is_smooth(&host) && host.tick(33.0) && !root.exists());
        change(&mut host);
        assert!(!is_smooth(&host) && !is_smooth(&start(None)));
        change(&mut host);
        assert!(is_smooth(&host) && is_smooth(&start(None)));

        // The command line is about one run.
        let mut host = start(Some(false));
        assert!(host.tick(33.0) && !is_smooth(&host) && is_smooth(&start(None)));
        // Two changes in such a run end where it began, and that is what the player wants now.
        change(&mut host);
        change(&mut host);
        assert!(!is_smooth(&host) && !is_smooth(&start(None)));
        let mut host = start(Some(true));
        assert!(host.tick(33.0) && is_smooth(&host) && !is_smooth(&start(None)));

        // What cannot be read says nothing.
        let file = Choice::Interpolation.file(&root);
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        assert!(is_smooth(&start(None)));
        fs::remove_dir_all(&root).unwrap();
    }
}
