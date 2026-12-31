//! Immutable loaded `AssetDb`, dynamic character roster builder, and end-to-end VFS loader.

use crate::background::{default_arena_99, BackgroundDef};
use crate::cipher::{decode_dat_blob, decode_plaintext_or_compressed};
use crate::dat_loader::{
    parse_dat_content_with_sounds, repair_missing_skill_links, FileDef, SoundPathCache,
};
use crate::data_patches::correct_pictures;
use crate::data_txt::DataTxt;
use crate::lua_bridge::{
    entity_script_to_file_def, stage_ir_to_lua_source, stage_script_to_stage_ir,
};
use crate::ruleset::{EditionRuleset, FileTraits};
use crate::stage_dat::{parse_stage_dat_bytes, StageCatalog};
use crate::DataError;
use lf2_core::{
    normalize_posix_path, Edition, FileIdx, Fnv1a64, MemoryVfs, ObjectKey, GUEST_ID_SPAN,
    MAX_FILES, MAX_SOUND_SLOTS, RANDOM_ROSTER_ID, TYPE_CHARACTER,
};
use lf2_lua::{EntityKind, EntityScriptDef, LuaSandbox, SandboxError, StageScriptDef};
use std::collections::HashMap;

/// Character roster entry for selection screens (`app/menu.h`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RosterEntry {
    pub id: u32,
    pub name: String,
    pub dat_file: String,
    pub head_f: String,
    pub head_s: String,
}

impl RosterEntry {
    /// What the edition that a fighter comes from calls it. The number says what kind of fighter it
    /// is, such as a hero or somebody hidden, and means the same in every edition.
    #[inline]
    pub const fn original_id(&self) -> u32 {
        self.id % GUEST_ID_SPAN
    }
}

/// Immutable asset database built once per edition load (or atomically swapped on hot-reload).
#[derive(Clone, Debug)]
pub struct AssetDb {
    /// The edition being played. It decides everything that does not belong to a single object.
    pub edition: Edition,
    pub ruleset: EditionRuleset,
    /// The editions whose objects take part as guests. `FileDef::guest` says which one it is.
    pub guests: Vec<EditionRuleset>,
    pub manifest: DataTxt,
    pub files: Vec<FileDef>,
    pub traits: Vec<FileTraits>,
    pub file_id_map: HashMap<u32, FileIdx>,
    pub backgrounds: Vec<BackgroundDef>,
    pub default_arena: BackgroundDef,
    pub stages: StageCatalog,
    pub sound_paths: Vec<String>,
    pub roster: Vec<RosterEntry>,
    pub data_crc: i32,
    /// Stands for the files that decide how a match goes: `data.txt`, the objects, the arenas and
    /// the stages, as they are once decrypted. Two players need the same ones to play together.
    /// Pictures, sounds and Lua mods do not count. `0` without such files.
    pub gameplay_digest: u32,
    /// Dynamic Lua entity string ID indexed by allocated numeric `FileDef::id`.
    pub lua_entity_ids: HashMap<u32, String>,
    /// Reverse lookup from Lua string ID (e.g. `"shadow_blade"`) to allocated numeric ID.
    pub lua_name_to_id: HashMap<String, u32>,
    /// Dynamic Lua stage string ID indexed by stage numeric ID.
    pub lua_stage_ids: HashMap<u32, String>,
    /// Next auto-allocated numeric ID for pure-Lua entities without an explicit numeric ID.
    pub next_dynamic_id: u32,
}

impl AssetDb {
    /// Loads `data.txt`, all object `.dat`s (with `repair_missing_skill_links`, `correct_pictures` and `FileTraits`),
    /// all `bg.dat`s, optional `stage.dat`, and builds the dynamic roster from an in-memory `MemoryVfs`.
    pub fn load_from_vfs(
        edition: Edition,
        vfs: &MemoryVfs,
        manifest_path: &str,
        stage_dat_path: Option<&str>,
    ) -> Result<Self, DataError> {
        Self::load_from_vfs_with_guests(edition, vfs, manifest_path, stage_dat_path, &[])
    }

    /// [`Self::load_from_vfs`] with the objects of other editions, whose files are where
    /// [`guest_path`] says. A guest brings neither arenas nor stages.
    ///
    /// Its objects come after those of the edition being played, in the order of `guests`. They keep
    /// the rules and corrections of their own edition. Everything that belongs to the edition being
    /// played is the same as without them, except for `data_crc` and `gameplay_digest`: those count
    /// the guests as well.
    pub fn load_from_vfs_with_guests(
        edition: Edition,
        vfs: &MemoryVfs,
        manifest_path: &str,
        stage_dat_path: Option<&str>,
        guests: &[Edition],
    ) -> Result<Self, DataError> {
        for (n, guest) in guests.iter().enumerate() {
            if *guest == edition || guests[..n].contains(guest) {
                let guest = guest.as_str();
                return Err(DataError::Guest(format!("{guest} takes part already")));
            }
        }

        let ruleset = EditionRuleset::for_edition(edition);
        let mut loader = Loader::new(vfs);
        loader.digest.write_i32(edition.as_index());
        let manifest = loader.manifest(manifest_path)?;
        loader.objects(&manifest, &ruleset, None)?;

        let mut backgrounds = Vec::with_capacity(manifest.backgrounds.len());
        for bg_entry in &manifest.backgrounds {
            let Some(plain) = loader.dat(&bg_entry.file)? else {
                continue;
            };
            let text = String::from_utf8_lossy(&plain);
            let mut bg = BackgroundDef::parse_content(&text, Some(&mut loader.data_crc));
            bg.id = bg_entry.id;
            backgrounds.push(bg);
        }

        let stages = match stage_dat_path.map(|path| loader.dat(path)).transpose()? {
            Some(Some(plain)) => parse_stage_dat_bytes(&plain),
            _ => StageCatalog::default(),
        };

        let mut roster = build_dynamic_roster(edition, &ruleset, &manifest, &loader.files);

        if !guests.is_empty() && loader.files.iter().any(|file| file.id >= GUEST_ID_SPAN) {
            let edition = edition.as_str();
            return Err(DataError::Guest(format!(
                "{edition} has an object with a number from {GUEST_ID_SPAN} on, which are for guests"
            )));
        }
        let guests = guests
            .iter()
            .map(|&guest| EditionRuleset::for_edition(guest));
        let guests: Vec<EditionRuleset> = guests.collect();
        for (n, guest) in guests.iter().enumerate() {
            loader.digest.write(b"guest");
            loader.digest.write_i32(guest.edition.as_index());
            loader.sounds.enter_guest(&guest_path(guest.edition, ""));
            let manifest = loader.manifest(&guest_path(guest.edition, GUEST_MANIFEST))?;
            loader.objects(&manifest, guest, Some(n as u8))?;
        }
        for (n, guest) in guests.iter().enumerate() {
            let files = loader.files.iter();
            let files = files.filter(|file| file.guest == Some(n as u8));
            let fighters = playable_characters(guest, files);
            roster.extend(fighters.map(|file| roster_entry(file, file.source_path.clone())));
        }

        Ok(Self {
            edition,
            ruleset,
            guests,
            manifest,
            files: loader.files,
            traits: loader.traits,
            file_id_map: loader.file_id_map,
            backgrounds,
            default_arena: default_arena_99(),
            stages,
            sound_paths: loader.sounds.paths().to_vec(),
            roster,
            data_crc: loader.data_crc,
            gameplay_digest: loader.digest.finish32(),
            lua_entity_ids: HashMap::new(),
            lua_name_to_id: HashMap::new(),
            lua_stage_ids: HashMap::new(),
            next_dynamic_id: 10_000,
        })
    }

    /// Creates an empty [`AssetDb`] suitable for pure-Lua mods running with zero `.dat` files.
    pub fn empty(edition: Edition) -> Self {
        let ruleset = EditionRuleset::for_edition(edition);
        let roster = vec![RosterEntry {
            id: RANDOM_ROSTER_ID,
            name: "Random".into(),
            dat_file: "lua:random".into(),
            head_f: "RFACE".into(),
            head_s: "sprite/sys/davis_s.bmp".into(),
        }];
        Self {
            edition,
            ruleset,
            guests: Vec::new(),
            manifest: DataTxt::default(),
            files: Vec::new(),
            traits: Vec::new(),
            file_id_map: HashMap::new(),
            backgrounds: Vec::new(),
            default_arena: default_arena_99(),
            stages: StageCatalog::default(),
            sound_paths: Vec::new(),
            roster,
            data_crc: 0,
            gameplay_digest: 0,
            lua_entity_ids: HashMap::new(),
            lua_name_to_id: HashMap::new(),
            lua_stage_ids: HashMap::new(),
            next_dynamic_id: 10_000,
        }
    }

    /// Id of a sound path that is registered already.
    pub fn sound_id_by_path(&self, raw_path: &str) -> Option<i32> {
        let norm = lf2_core::to_lower_posix_path(raw_path);
        let position = self.sound_paths.iter().position(|p| *p == norm);
        position.map(|pos| pos as i32)
    }

    /// Interns a sound path into `self.sound_paths`, returning its slot index, or -1 if all are taken.
    pub fn intern_sound_path(&mut self, raw_path: &str) -> i32 {
        if let Some(sound_id) = self.sound_id_by_path(raw_path) {
            return sound_id;
        }
        let norm = lf2_core::to_lower_posix_path(raw_path);
        if self.sound_paths.len() >= MAX_SOUND_SLOTS * (1 + self.guests.len()) {
            return -1;
        }
        let idx = self.sound_paths.len() as i32;
        self.sound_paths.push(norm);
        idx
    }

    /// Resolves a Lua entity string ID or decimal numeric string to its numeric `FileDef::id`.
    #[inline]
    pub fn resolve_entity_numeric_id(&self, id_str: &str) -> Option<u32> {
        if let Some(&nid) = self.lua_name_to_id.get(id_str) {
            return Some(nid);
        }
        id_str
            .parse::<u32>()
            .ok()
            .filter(|id| self.file_id_map.contains_key(id))
    }

    /// Returns the registered Lua entity string ID for `file_idx`, if any.
    #[inline]
    pub fn lua_entity_id_for_file(&self, file_idx: FileIdx) -> Option<&str> {
        let f = self.file(file_idx)?;
        self.lua_entity_ids.get(&f.id).map(String::as_str)
    }

    /// Returns the registered Lua stage string ID for `stage_id`, if any.
    #[inline]
    pub fn lua_stage_id_for_stage(&self, stage_id: u32) -> Option<&str> {
        self.lua_stage_ids.get(&stage_id).map(String::as_str)
    }

    /// Registers or hot-updates a pure-Lua entity directly into `self.files` (preserving
    /// `FileIdx` stability in-place so live fighters retain HP, MP, kinematics, and `EntityVars`!).
    ///
    /// Refuses a number from [`GUEST_ID_SPAN`] on, with guests or without. It would replace somebody
    /// of a guest, and count as whoever has the rest of that number in the original.
    pub fn register_lua_entity(&mut self, def: &EntityScriptDef) -> Option<(u32, FileIdx)> {
        let numeric_id = if let Some(&existing) = self.lua_name_to_id.get(&def.id) {
            existing
        } else if let Some(explicit) = def.numeric_id {
            explicit
        } else {
            while self.file_id_map.contains_key(&self.next_dynamic_id) {
                self.next_dynamic_id = self.next_dynamic_id.saturating_add(1);
            }
            let id = self.next_dynamic_id;
            self.next_dynamic_id = self.next_dynamic_id.saturating_add(1);
            id
        };
        if numeric_id >= GUEST_ID_SPAN {
            return None;
        }

        let mut sound_cache = SoundPathCache::resume(self.sound_paths.clone(), self.guests.len());
        let lookup = self.lua_name_to_id.clone();
        let file_id_map = self.file_id_map.clone();
        let file_def = entity_script_to_file_def(def, numeric_id, &mut sound_cache, &|oid| {
            lookup.get(oid).copied().or_else(|| {
                oid.parse::<u32>()
                    .ok()
                    .filter(|n| file_id_map.contains_key(n))
            })
        });
        self.sound_paths = sound_cache.paths().to_vec();

        let file_traits = self.ruleset.derive_traits(&file_def);
        let idx = if let Some(&existing_idx) = self.file_id_map.get(&numeric_id) {
            let slot = existing_idx.as_usize();
            self.files[slot] = file_def;
            self.traits[slot] = file_traits;
            existing_idx
        } else {
            if self.files.len() >= MAX_FILES * (1 + self.guests.len()) {
                return None;
            }
            let new_idx = FileIdx(self.files.len() as u16);
            self.file_id_map.insert(numeric_id, new_idx);
            self.files.push(file_def);
            self.traits.push(file_traits);
            new_idx
        };

        self.lua_entity_ids.insert(numeric_id, def.id.clone());
        self.lua_name_to_id.insert(def.id.clone(), numeric_id);

        if def.kind == EntityKind::Character {
            let f = &self.files[idx.as_usize()];
            let entry = RosterEntry {
                id: numeric_id,
                name: f.name.clone(),
                dat_file: f.source_path.clone(),
                head_f: f.head.clone(),
                head_s: f.small.clone(),
            };
            if let Some(existing) = self.roster.iter_mut().find(|r| r.id == numeric_id) {
                *existing = entry;
            } else {
                self.roster.push(entry);
            }
        }
        Some((numeric_id, idx))
    }

    /// Registers or updates a Lua [`StageScriptDef`] into `self.stages`.
    pub fn register_lua_stage(&mut self, def: &StageScriptDef) -> u32 {
        let numeric_id = def.numeric_id.unwrap_or_else(|| {
            if let Some((&existing, _)) = self.lua_stage_ids.iter().find(|(_, s)| *s == &def.id) {
                existing
            } else {
                let mut cand = 60u32;
                while self.stages.stages.contains_key(&cand) {
                    cand += 1;
                }
                cand
            }
        });
        let lookup = self.lua_name_to_id.clone();
        let file_id_map = self.file_id_map.clone();
        let ir = stage_script_to_stage_ir(def, numeric_id, &|s| {
            lookup.get(s).copied().or_else(|| {
                s.parse::<u32>()
                    .ok()
                    .filter(|n| file_id_map.contains_key(n))
            })
        });
        self.stages.stages.insert(numeric_id, ir);
        self.lua_stage_ids.insert(numeric_id, def.id.clone());
        numeric_id
    }

    /// Synchronizes all entities and stages currently registered inside `sandbox` into this `AssetDb`.
    ///
    /// Performs a two-pass entity sync so `opoint.oid` cross-references (e.g. character referencing
    /// a newly registered Lua projectile in the same script) resolve cleanly on first load.
    pub fn sync_from_lua_sandbox(&mut self, sandbox: &LuaSandbox) -> usize {
        // Pass 1: register non-characters (projectiles/items) first so character `opoint.oid` resolves!
        let mut defs: Vec<&EntityScriptDef> = sandbox.registry().entities().collect();
        defs.sort_by(|a, b| {
            let rank = |k: EntityKind| match k {
                EntityKind::Projectile => 0,
                EntityKind::Item => 1,
                EntityKind::Character => 2,
            };
            rank(a.kind)
                .cmp(&rank(b.kind))
                .then_with(|| a.id.cmp(&b.id))
        });

        let mut synced = 0usize;
        for def in &defs {
            if self.register_lua_entity(def).is_some() {
                synced += 1;
            }
        }
        // Pass 2: re-resolve any forward opoint cross-references among entities.
        for def in &defs {
            if def.frames.values().any(|f| f.opoint.is_some()) {
                let _ = self.register_lua_entity(def);
            }
        }

        let mut stages: Vec<&StageScriptDef> = sandbox.registry().stages().collect();
        stages.sort_by(|a, b| a.id.cmp(&b.id));
        for st in stages {
            if !st.from_legacy_ir {
                self.register_lua_stage(st);
                synced += 1;
            }
        }
        synced
    }

    /// Compiles every legacy `stage.dat` stage in `self.stages` into `sandbox` via
    /// `lf2.stage.from_legacy_ir(...)`, returning the compiled stage count.
    pub fn compile_all_stages_to_lua(
        &self,
        sandbox: &mut LuaSandbox,
    ) -> Result<usize, SandboxError> {
        let mut count = 0usize;
        for (&sid, stage) in &self.stages.stages {
            let lua_src = stage_ir_to_lua_source(stage);
            sandbox.load_script(&format!("legacy_stage_{sid}.lua"), &lua_src)?;
            sandbox.gc_collect();
            count += 1;
        }
        Ok(count)
    }

    #[inline]
    pub fn file(&self, idx: FileIdx) -> Option<&FileDef> {
        self.files.get(idx.as_usize())
    }

    #[inline]
    pub fn file_idx_by_id(&self, id: u32) -> Option<FileIdx> {
        self.file_id_map.get(&id).copied()
    }

    #[inline]
    pub fn file_by_id(&self, id: u32) -> Option<(FileIdx, &FileDef)> {
        let idx = self.file_idx_by_id(id)?;
        Some((idx, &self.files[idx.as_usize()]))
    }

    /// Rules of the edition an object comes from: the one being played, unless it is a guest or
    /// there is no such file.
    #[inline]
    pub fn home_ruleset(&self, idx: FileIdx) -> &EditionRuleset {
        let guest = self.file(idx).and_then(|file| file.guest);
        guest
            .and_then(|guest| self.guests.get(usize::from(guest)))
            .unwrap_or(&self.ruleset)
    }

    /// The edition an object comes from, by the same rule as [`Self::home_ruleset`].
    #[inline]
    pub fn home_edition(&self, idx: FileIdx) -> Edition {
        self.home_ruleset(idx).edition
    }

    /// What the edition an object comes from calls it.
    #[inline]
    pub fn original_id(&self, idx: FileIdx) -> Option<u32> {
        self.file(idx).map(|file| file.original_id)
    }

    /// The name of an object that stays the same whatever else is loaded.
    pub fn object_key(&self, idx: FileIdx) -> Option<ObjectKey> {
        Some(ObjectKey {
            id: self.original_id(idx)?,
            edition: self.home_edition(idx),
        })
    }

    /// The object a key names, if its edition takes part.
    pub fn file_idx_by_key(&self, key: ObjectKey) -> Option<FileIdx> {
        let guest = if key.edition == self.edition {
            None
        } else {
            let mut guests = self.guests.iter();
            Some(guests.position(|guest| guest.edition == key.edition)? as u8)
        };
        self.file_idx_in(guest, key.id)
    }

    /// Whom the file `from` means by an id: always an object of the same edition. Without such a
    /// file it is one of the edition being played.
    ///
    /// Everything a `.dat` says goes through here, `oid:` and `state: 8000` with an id added for
    /// example, and so do ids that the rules of an edition name. [`Self::file_idx_by_id`] takes the
    /// `FileDef::id` of an object that is loaded, whatever its edition.
    #[inline]
    pub fn resolve_ref(&self, from: FileIdx, original_id: u32) -> Option<FileIdx> {
        let guest = self.file(from).and_then(|file| file.guest);
        self.file_idx_in(guest, original_id)
    }

    /// The object that the edition being played or a guest calls `original_id`. The guests are
    /// counted from 0, in the order of [`Self::guests`].
    #[inline]
    pub fn file_idx_in(&self, guest: Option<u8>, original_id: u32) -> Option<FileIdx> {
        self.file_idx_by_id(id_of(guest, original_id)?)
    }

    /// [`Self::resolve_ref`] with the file it leads to.
    #[inline]
    pub fn file_by_ref(&self, from: FileIdx, original_id: u32) -> Option<(FileIdx, &FileDef)> {
        let idx = self.resolve_ref(from, original_id)?;
        Some((idx, self.file(idx)?))
    }

    #[inline]
    pub fn traits(&self, idx: FileIdx) -> Option<&FileTraits> {
        self.traits.get(idx.as_usize())
    }

    #[inline]
    pub fn traits_by_id(&self, id: u32) -> Option<&FileTraits> {
        let idx = self.file_idx_by_id(id)?;
        self.traits.get(idx.as_usize())
    }

    pub fn background_by_id(&self, id: i32) -> Option<&BackgroundDef> {
        if id == 99 {
            return self
                .backgrounds
                .iter()
                .find(|b| b.id == 99)
                .or(Some(&self.default_arena));
        }
        self.backgrounds.iter().find(|b| b.id == id)
    }

    /// Whether an arena is one of the unfinished ones in `bg\template`, which explain how to make
    /// your own.
    pub fn is_template_arena(&self, id: i32) -> bool {
        self.manifest.find_background(id).is_some_and(|entry| {
            let path = entry.file.replace('\\', "/").to_ascii_lowercase();
            path.starts_with("bg/template/")
        })
    }

    #[inline]
    pub fn sound_path(&self, sound_id: i32) -> Option<&str> {
        if sound_id < 0 {
            return None;
        }
        self.sound_paths.get(sound_id as usize).map(String::as_str)
    }

    /// The name of a fighter of the roster that stays the same whatever else is loaded. "Random" has
    /// none, and neither has a fighter without a file.
    pub fn roster_key(&self, entry: &RosterEntry) -> Option<ObjectKey> {
        self.object_key(self.file_idx_by_id(entry.id)?)
    }

    /// Returns playable roster candidates eligible for Tournament random fill
    /// (excludes `RANDOM_ROSTER_ID`, `id == 99`, and hidden NTSD helper summons).
    pub fn tournament_candidates(&self) -> Vec<&RosterEntry> {
        let excluded = |id: u32| match self.file_by_id(id) {
            Some((idx, file)) => {
                let ruleset = self.home_ruleset(idx);
                ruleset.is_tournament_excluded(file.original_id)
            }
            None => self.ruleset.is_tournament_excluded(id),
        };
        self.roster
            .iter()
            .filter(|r| r.id != RANDOM_ROSTER_ID && !excluded(r.id))
            .collect()
    }
}

/// The `FileDef::id` of the object that an edition calls `original_id`. A guest edition has none
/// from [`GUEST_ID_SPAN`] on, where those of the next one begin.
#[inline]
pub(crate) fn id_of(guest: Option<u8>, original_id: u32) -> Option<u32> {
    match guest {
        None => Some(original_id),
        Some(_) if original_id >= GUEST_ID_SPAN => None,
        Some(guest) => Some(GUEST_ID_SPAN * (u32::from(guest) + 1) + original_id),
    }
}

/// Where a file of a guest edition is in the VFS, given its path in that edition.
pub fn guest_path(edition: Edition, path: &str) -> String {
    format!("guest/{}/{}", edition.as_str(), normalize_posix_path(path))
}

/// Where the file of a guest is in its own edition, the reverse of [`guest_path`]. Any other path
/// stays as it is.
pub fn home_path(path: &str) -> &str {
    let guest = path.strip_prefix("guest/");
    guest
        .and_then(|rest| rest.split_once('/'))
        .map_or(path, |(_, home)| home)
}

/// `data.txt` of a guest edition, by its path there.
const GUEST_MANIFEST: &str = "data/data.txt";

/// What the editions of an [`AssetDb`] load into one after the other.
struct Loader<'a> {
    vfs: &'a MemoryVfs,
    digest: Fnv1a64,
    data_crc: i32,
    sounds: SoundPathCache,
    files: Vec<FileDef>,
    traits: Vec<FileTraits>,
    file_id_map: HashMap<u32, FileIdx>,
}

impl<'a> Loader<'a> {
    fn new(vfs: &'a MemoryVfs) -> Self {
        Self {
            vfs,
            digest: Fnv1a64::new(),
            data_crc: 0,
            sounds: SoundPathCache::new(),
            files: Vec::new(),
            traits: Vec::new(),
            file_id_map: HashMap::new(),
        }
    }

    fn count(&mut self, plain: &[u8]) {
        self.digest.write_u32(plain.len() as u32);
        self.digest.write(plain);
    }

    fn manifest(&mut self, path: &str) -> Result<DataTxt, DataError> {
        let raw = self.vfs.read_file(path);
        let raw = raw.ok_or_else(|| DataError::NotFound(path.to_string()))?;
        let plain = decode_plaintext_or_compressed(raw)?;
        self.count(&plain);
        DataTxt::parse(&String::from_utf8_lossy(&plain), Some(&mut self.data_crc))
    }

    /// An object, an arena or the stages once decrypted, or `None` without such a file.
    fn dat(&mut self, path: &str) -> Result<Option<Vec<u8>>, DataError> {
        let Some(raw) = self.vfs.read_file(path) else {
            return Ok(None);
        };
        let plain = decode_dat_blob(raw, has_dat_extension(path))?;
        self.count(&plain);
        Ok(Some(plain))
    }

    /// Loads the objects of the edition being played, or of a guest given its position in
    /// [`AssetDb::guests`].
    fn objects(
        &mut self,
        manifest: &DataTxt,
        ruleset: &EditionRuleset,
        guest: Option<u8>,
    ) -> Result<(), DataError> {
        let edition = ruleset.edition;
        let others = self.files.len();
        for entry in &manifest.objects {
            if self.files.len() - others >= MAX_FILES {
                break;
            }
            let path = match guest {
                None => entry.file.clone(),
                Some(_) => guest_path(edition, &entry.file),
            };
            let Some(plain) = self.dat(&path)? else {
                continue;
            };
            let mut file = parse_dat_content_with_sounds(
                &plain,
                entry.id as u32,
                entry.obj_type as u32,
                Some(&mut self.sounds),
                Some(&mut self.data_crc),
            );
            file.source_path = path;
            repair_missing_skill_links(edition, &mut file);
            correct_pictures(edition, &mut file);
            let traits = ruleset.derive_traits(&file);
            if guest.is_some() {
                let (path, id) = (&file.source_path, entry.id);
                file.id = id_of(guest, file.original_id)
                    .ok_or_else(|| DataError::Guest(format!("{path} has the number {id}")))?;
                file.guest = guest;
                let sheets = file.sheets.iter_mut().map(|sheet| &mut sheet.path);
                for picture in sheets.chain([&mut file.head, &mut file.small]) {
                    if !picture.is_empty() && picture != "none" {
                        *picture = guest_path(edition, picture);
                    }
                }
            }

            let idx = FileIdx(self.files.len() as u16);
            self.file_id_map.insert(file.id, idx);
            self.files.push(file);
            self.traits.push(traits);
        }
        Ok(())
    }
}

/// Builds the dynamic character roster matching `app.cpp:587-625`: a leading `RANDOM_ROSTER_ID`
/// ("Random") entry and the [`playable_characters`]. Guests go after it.
pub fn build_dynamic_roster(
    _edition: Edition,
    ruleset: &EditionRuleset,
    manifest: &DataTxt,
    files: &[FileDef],
) -> Vec<RosterEntry> {
    let mut roster = vec![RosterEntry {
        id: RANDOM_ROSTER_ID,
        name: "Random".into(),
        dat_file: "data/davis.dat".into(),
        head_f: "RFACE".into(),
        head_s: "sprite/sys/davis_s.bmp".into(),
    }];

    roster.extend(playable_characters(ruleset, files.iter()).map(|file| {
        let dat_file = manifest
            .find_object(file.id as i32)
            .map(|e| e.file.clone())
            .unwrap_or_else(|| "data/davis.dat".into());
        roster_entry(file, dat_file)
    }));

    if roster.len() <= 1 {
        return fallback_classic_roster();
    }
    roster
}

/// The characters of one edition that can be chosen, by the rules of that edition:
/// 1. Base playable heroes (`type == 0`, `id in 1..=29`)
/// 2. Unlockable/enemy characters (`type == 0`, `id >= 30` and `frame[0].next != 1000`),
///    excluding NTSD summon helpers `{33, 39, 55}`.
fn playable_characters<'a>(
    ruleset: &'a EditionRuleset,
    files: impl Iterator<Item = &'a FileDef> + Clone,
) -> impl Iterator<Item = &'a FileDef> {
    let characters = files.filter(|file| file.obj_type == TYPE_CHARACTER);
    let heroes = characters.clone();
    let heroes = heroes.filter(|file| (1..=29).contains(&file.original_id));
    let others = characters.filter(|file| {
        let unfinished = file.frames.get(0).is_some_and(|frame| frame.next == 1000);
        file.original_id >= 30 && !unfinished && !ruleset.is_roster_hidden(file.original_id)
    });
    heroes.chain(others)
}

fn roster_entry(file: &FileDef, dat_file: String) -> RosterEntry {
    let name = if !file.name.is_empty() && file.name != "none" {
        file.name.clone()
    } else {
        format!("ID_{}", file.original_id)
    };
    RosterEntry {
        id: file.id,
        name,
        dat_file,
        head_f: file.head.clone(),
        head_s: file.small.clone(),
    }
}

/// Authentic 24-entry fallback roster from `app/menu.cpp` when no characters were loaded.
pub fn fallback_classic_roster() -> Vec<RosterEntry> {
    let rows: &[(u32, &str, &str, &str, &str)] = &[
        (
            RANDOM_ROSTER_ID,
            "Random",
            "data/davis.dat",
            "RFACE",
            "sprite/sys/davis_s.bmp",
        ),
        (
            11,
            "Davis",
            "data/davis.dat",
            "sprite/sys/davis_f.bmp",
            "sprite/sys/davis_s.bmp",
        ),
        (
            10,
            "Woody",
            "data/woody.dat",
            "sprite/sys/woody_f.bmp",
            "sprite/sys/woody_s.bmp",
        ),
        (
            9,
            "Dennis",
            "data/dennis.dat",
            "sprite/sys/dennis_f.bmp",
            "sprite/sys/dennis_s.bmp",
        ),
        (
            8,
            "Freeze",
            "data/freeze.dat",
            "sprite/sys/freeze_f.bmp",
            "sprite/sys/freeze_s.bmp",
        ),
        (
            7,
            "Firen",
            "data/firen.dat",
            "sprite/sys/firen_f.bmp",
            "sprite/sys/firen_s.bmp",
        ),
        (
            6,
            "Louis",
            "data/louis.dat",
            "sprite/sys/louis_f.bmp",
            "sprite/sys/louis_s.bmp",
        ),
        (
            5,
            "Rudolf",
            "data/rudolf.dat",
            "sprite/sys/rudolf_f.bmp",
            "sprite/sys/rudolf_s.bmp",
        ),
        (
            4,
            "Henry",
            "data/henry.dat",
            "sprite/sys/henry_f.bmp",
            "sprite/sys/henry_s.bmp",
        ),
        (
            2,
            "John",
            "data/john.dat",
            "sprite/sys/john_f.bmp",
            "sprite/sys/john_s.bmp",
        ),
        (
            1,
            "Deep",
            "data/deep.dat",
            "sprite/sys/deep_f.bmp",
            "sprite/sys/deep_s.bmp",
        ),
        (
            30,
            "Bandit",
            "data/bandit.dat",
            "sprite/sys/bandit_f.bmp",
            "sprite/sys/bandit_s.bmp",
        ),
        (
            31,
            "Hunter",
            "data/hunter.dat",
            "sprite/sys/hunter_f.bmp",
            "sprite/sys/hunter_s.bmp",
        ),
        (
            32,
            "Mark",
            "data/mark.dat",
            "sprite/sys/mark_f.bmp",
            "sprite/sys/mark_s.bmp",
        ),
        (
            33,
            "Jack",
            "data/jack.dat",
            "sprite/sys/jack_f.bmp",
            "sprite/sys/jack_s.bmp",
        ),
        (
            34,
            "Sorcerer",
            "data/sorcerer.dat",
            "sprite/sys/sorcerer_f.bmp",
            "sprite/sys/sorcerer_s.bmp",
        ),
        (
            35,
            "Monk",
            "data/monk.dat",
            "sprite/sys/monk_f.bmp",
            "sprite/sys/monk_s.bmp",
        ),
        (
            36,
            "Jan",
            "data/jan.dat",
            "sprite/sys/jan_f.bmp",
            "sprite/sys/jan_s.bmp",
        ),
        (
            37,
            "Knight",
            "data/knight.dat",
            "sprite/sys/knight_f.bmp",
            "sprite/sys/knight_s.bmp",
        ),
        (
            38,
            "Bat",
            "data/bat.dat",
            "sprite/sys/bat_f.bmp",
            "sprite/sys/bat_s.bmp",
        ),
        (
            39,
            "Justin",
            "data/justin.dat",
            "sprite/sys/justin_f.bmp",
            "sprite/sys/justin_s.bmp",
        ),
        (
            50,
            "LouisEX",
            "data/louisEX.dat",
            "sprite/sys/louisEX_f.bmp",
            "sprite/sys/louisEX_s.bmp",
        ),
        (
            51,
            "Firzen",
            "data/firzen.dat",
            "sprite/sys/firzen_f.bmp",
            "sprite/sys/firzen_s.bmp",
        ),
        (
            52,
            "Julian",
            "data/julian.dat",
            "sprite/sys/julian_f.bmp",
            "sprite/sys/julian_s.bmp",
        ),
    ];
    rows.iter()
        .map(|&(id, name, dat, hf, hs)| RosterEntry {
            id,
            name: name.into(),
            dat_file: dat.into(),
            head_f: hf.into(),
            head_s: hs.into(),
        })
        .collect()
}

fn has_dat_extension(path: &str) -> bool {
    path.len() >= 4 && path[path.len() - 4..].eq_ignore_ascii_case(".dat")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cipher::encrypt_dat;

    #[test]
    fn loads_full_vfs_manifest_and_filters_roster() {
        let mut vfs = MemoryVfs::new();
        let data_txt = r#"
<object>
id: 11 type: 0 file: data\davis.dat
id: 33 type: 0 file: data\clone.dat
id: 40 type: 0 file: data\dummy.dat
id: 99 type: 0 file: data\special99.dat
<object_end>
<background>
id: 4 file: bg\hkc.dat
<background_end>
"#;
        vfs.write_file("data/data.txt", data_txt.as_bytes().to_vec());
        vfs.write_file(
            "data/davis.dat",
            encrypt_dat(
                b"<bmp_begin>\nname: Davis\n<bmp_end>\n<frame> 0 standing next: 0 <frame_end>\n",
            ),
        );
        vfs.write_file(
            "data/clone.dat",
            encrypt_dat(
                b"<bmp_begin>\nname: Clone\n<bmp_end>\n<frame> 0 standing next: 0 <frame_end>\n",
            ),
        );
        vfs.write_file(
            "data/dummy.dat",
            encrypt_dat(b"<bmp_begin>\nname: FilteredDummy\n<bmp_end>\n<frame> 0 standing next: 1000 <frame_end>\n"),
        );
        vfs.write_file(
            "data/special99.dat",
            encrypt_dat(
                b"<bmp_begin>\nname: Boss99\n<bmp_end>\n<frame> 0 standing next: 0 <frame_end>\n",
            ),
        );
        vfs.write_file(
            "bg/hkc.dat",
            encrypt_dat(b"name: HK_Coliseum\nwidth: 2400\nzboundary: 350 500\n"),
        );
        vfs.write_file(
            "data/stage.dat",
            encrypt_dat(
                b"<stage> id: 0 <phase> bound: 900 id: 30 hp: 100 <phase_end> <stage_end>\n",
            ),
        );

        let db =
            AssetDb::load_from_vfs(Edition::Ntsd, &vfs, "data/data.txt", Some("data/stage.dat"))
                .expect("load AssetDb");

        assert_eq!(db.files.len(), 4);
        assert_eq!(db.backgrounds.len(), 1);
        assert_eq!(db.background_by_id(99).unwrap().name, "Lee On Road");
        assert_eq!(db.stages.stage_count(), 1);

        // Roster: Random + Davis(11) + Boss99(99). Filtered out: Clone(33) (NTSD summon) & Dummy(40) (frame[0].next==1000)
        let ids: Vec<u32> = db.roster.iter().map(|r| r.id).collect();
        assert_eq!(ids, vec![RANDOM_ROSTER_ID, 11, 99]);

        // Tournament candidates exclude RANDOM_ROSTER_ID and id==99
        let tourney_ids: Vec<u32> = db.tournament_candidates().iter().map(|r| r.id).collect();
        assert_eq!(tourney_ids, vec![11]);
    }

    /// Adds an object the way loading does.
    fn add(db: &mut AssetDb, guest: Option<u8>, original_id: u32) -> FileIdx {
        let mut file = FileDef::new(original_id, TYPE_CHARACTER);
        file.guest = guest;
        file.id = id_of(guest, original_id).expect("an id below the span");
        let idx = FileIdx(db.files.len() as u16);
        db.file_id_map.insert(file.id, idx);
        db.files.push(file);
        let traits = db
            .home_ruleset(idx)
            .derive_traits(&db.files[idx.as_usize()]);
        db.traits.push(traits);
        idx
    }

    #[test]
    fn without_guests_an_id_means_the_same_everywhere() {
        for edition in Edition::ALL {
            let mut db = AssetDb::empty(edition);
            // The data of the original may have any number.
            let ids = [1, 38, 200, 10_000, GUEST_ID_SPAN, GUEST_ID_SPAN + 38];
            for id in ids {
                add(&mut db, None, id);
            }
            for from in (0..ids.len() as u16).map(FileIdx).chain([FileIdx::NONE]) {
                assert_eq!(db.home_edition(from), edition);
                assert_eq!(db.home_ruleset(from), &db.ruleset);
                assert_eq!(db.original_id(from), db.file(from).map(|file| file.id));
                for id in ids.into_iter().chain([0, 2, 999, u32::MAX]) {
                    assert_eq!(db.resolve_ref(from, id), db.file_idx_by_id(id), "{id}");
                    assert_eq!(db.file_by_ref(from, id), db.file_by_id(id), "{id}");
                }
            }
            for (idx, id) in ids.into_iter().enumerate() {
                let key = ObjectKey { edition, id };
                assert_eq!(db.object_key(FileIdx(idx as u16)), Some(key));
                assert_eq!(db.file_idx_by_key(key), Some(FileIdx(idx as u16)));
            }
            assert_eq!(db.object_key(FileIdx::NONE), None);
        }
    }

    #[test]
    fn an_id_means_an_object_of_the_edition_that_wrote_it() {
        let mut db = AssetDb::empty(Edition::Kate3);
        let guests = [Edition::Ntsd, Edition::Vanilla];
        db.guests = guests.map(EditionRuleset::for_edition).to_vec();
        let host = [1, 6, 300].map(|id| add(&mut db, None, id));
        let ntsd = [1, 6, 200].map(|id| add(&mut db, Some(0), id));
        let vanilla = [1, 6].map(|id| add(&mut db, Some(1), id));
        let ids = |files: &[FileIdx]| files.iter().map(|&i| db.files[i.as_usize()].id).collect();
        let ids: [Vec<u32>; 3] = [ids(&host), ids(&ntsd), ids(&vanilla)];
        assert_eq!(ids[0], [1, 6, 300]);
        assert_eq!(ids[1], [100_001, 100_006, 100_200]);
        assert_eq!(ids[2], [200_001, 200_006]);

        for (edition, files) in [
            (Edition::Kate3, &host[..]),
            (Edition::Ntsd, &ntsd[..]),
            (Edition::Vanilla, &vanilla[..]),
        ] {
            for &from in files {
                assert_eq!(db.home_edition(from), edition);
                assert_eq!(db.home_ruleset(from), &EditionRuleset::for_edition(edition));
                for &to in files {
                    let id = db.original_id(to).unwrap();
                    assert_eq!(db.resolve_ref(from, id), Some(to), "{edition:?} {id}");
                    assert_eq!(db.file_idx_by_key(ObjectKey { edition, id }), Some(to));
                }
            }
        }
        // Each edition lacks something that another one has.
        assert_eq!(db.resolve_ref(host[0], 200), None);
        assert_eq!(db.resolve_ref(ntsd[0], 300), None);
        assert_eq!(db.resolve_ref(vanilla[0], 200), None);
        // A guest cannot reach the objects of the next one or leave the range of numbers.
        assert_eq!(db.resolve_ref(ntsd[0], GUEST_ID_SPAN + 1), None);
        assert_eq!(db.resolve_ref(ntsd[0], u32::MAX), None);
        // An empty slot of the object pool belongs to nobody.
        assert_eq!(db.resolve_ref(FileIdx::NONE, 6), Some(host[1]));

        let key = db.object_key(ntsd[1]).unwrap();
        assert_eq!(key.to_string(), "ntsd:6");
        assert_eq!(db.file_idx_by_key("ver1:6".parse().unwrap()), None);

        // Number 6 is Louis in two of them. The rules for him do not hold for the third.
        let gate = |idx| db.traits(idx).unwrap().transform_policy.dja_hp_gate;
        assert_eq!(gate(host[1]), Some((300, 178)));
        assert_eq!(gate(ntsd[1]), None);
        assert_eq!(gate(vanilla[1]), Some((300, 178)));
    }

    #[test]
    fn the_gameplay_digest_only_depends_on_files_that_decide_a_match() {
        const OBJECTS: &str = "<object>\nid: 1 type: 0 file: data\\deep.dat\n<object_end>\n\
                               <background>\nid: 0 file: bg\\arena.dat\n<background_end>\n";
        let mut vfs = MemoryVfs::new();
        let files = [
            ("data/data.txt", OBJECTS),
            ("data/deep.dat", "<bmp_begin>\nname: Deep\n<bmp_end>\n"),
            ("bg/arena.dat", "name: Arena\nwidth: 2400\n"),
            ("data/stage.dat", "<stage> id: 0 <stage_end>\n"),
            ("sprite/deep.bmp", "a picture"),
            ("data/hit.wav", "a sound"),
            ("data/unused.dat", "<bmp_begin>\nname: Nobody\n<bmp_end>\n"),
        ];
        let write = |vfs: &mut MemoryVfs, path: &str, text: &str| {
            let secret = path.ends_with(".dat");
            let bytes = text.as_bytes();
            vfs.write_file(
                path,
                if secret {
                    encrypt_dat(bytes)
                } else {
                    bytes.into()
                },
            );
        };
        for (path, text) in files {
            write(&mut vfs, path, text);
        }
        let digest = |edition, vfs: &MemoryVfs| {
            let stages = Some("data/stage.dat");
            let db = AssetDb::load_from_vfs(edition, vfs, "data/data.txt", stages);
            db.expect("load AssetDb").gameplay_digest
        };
        let before = digest(Edition::Vanilla, &vfs);
        assert_ne!(before, 0);
        assert_ne!(before, digest(Edition::Ntsd, &vfs));
        for (path, text) in files {
            write(&mut vfs, path, &format!("{text}\n"));
            let counts = files[..4].iter().any(|(name, _)| *name == path);
            assert_eq!(digest(Edition::Vanilla, &vfs) != before, counts, "{path}");
            write(&mut vfs, path, text);
        }
        assert_eq!(before, digest(Edition::Vanilla, &vfs));
    }
}
