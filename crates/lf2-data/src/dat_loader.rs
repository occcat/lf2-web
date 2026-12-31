//! Fault-tolerant LF2 `.dat` parser (`0x0040ef70`), memory-compact `SparseFrameTable`,
//! 512-slot `SoundPathCache` (`0x0040bd90`), and `repair_missing_skill_links`.

use lf2_core::{
    accumulate_token_crc, to_lower_posix_path, Edition, Fnv1a64, BAT_CHASE_DAT, FIREN_FLAME_DAT,
    FIRZEN_CHASEF_DAT, FIRZEN_CHASEI_DAT, FREEZE_COLUMN_DAT, JAN_CHASEH_DAT, JAN_CHASE_DAT,
    JULIAN_BALL_DAT, LOUISE_EX_DAT, LOUIS_ARMOUR_DAT, LOUIS_WRISTER_DAT, MAX_BDYS_PER_FRAME,
    MAX_BMP_SHEETS, MAX_FRAMES, MAX_ITRS_PER_FRAME, MAX_SOUND_SLOTS, TYPE_CHARACTER,
};
use std::ops::Range;
use std::sync::LazyLock;

/// Unthrown `cpoint.throwvx` sentinel preserved across MSVC uninitialized values (`-842150451` / `-559038737`).
pub const CPOINT_THROWVX_SENTINEL: i32 = -0x2152_4111;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Itr {
    pub kind: u32,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub dvx: i32,
    pub dvy: i32,
    /// Signed to preserve 215 real mod frames with `fall: -1` (non-staggering burn/poison).
    pub fall: i32,
    pub arest: u32,
    pub vrest: u32,
    pub respond: u32,
    pub effect: u32,
    pub catching_act_1: u32,
    pub catching_act_2: u32,
    pub caught_act_1: u32,
    pub caught_act_2: u32,
    pub bdefend: u32,
    pub injury: i32,
    pub zwidth: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bdy {
    pub kind: u32,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Opoint {
    pub kind: u32,
    pub x: i32,
    pub y: i32,
    pub action: u32,
    pub dvx: i32,
    pub dvy: i32,
    pub oid: u32,
    /// Signed: Jan's chasing ball has `facing: -2`, a single object that faces right.
    pub facing: i32,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Bpoint {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wpoint {
    pub kind: u32,
    pub x: i32,
    pub y: i32,
    pub weaponact: u32,
    pub attacking: u32,
    pub cover: u32,
    pub dvx: i32,
    pub dvy: i32,
    pub dvz: i32,
}

/// Catch point (`cpoint:`). Replaces the legacy C++ `union { injury, fronthurtact }` and
/// `union { cover, backhurtact }` with explicit typed accessors.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cpoint {
    pub kind: i32,
    pub x: i32,
    pub y: i32,
    pub injury_or_front: i32,
    pub cover_or_back: i32,
    pub vaction: i32,
    pub aaction: i32,
    pub jaction: i32,
    pub daction: i32,
    pub throwvx: i32,
    pub throwvy: i32,
    pub hurtable: i32,
    pub decrease: i32,
    pub dircontrol: i32,
    pub taction: i32,
    pub throwinjury: i32,
    pub throwvz: i32,
}

impl Cpoint {
    #[inline]
    pub const fn injury(&self) -> i32 {
        self.injury_or_front
    }

    #[inline]
    pub const fn fronthurtact(&self) -> i32 {
        self.injury_or_front
    }

    #[inline]
    pub const fn cover(&self) -> i32 {
        self.cover_or_back
    }

    #[inline]
    pub const fn backhurtact(&self) -> i32 {
        self.cover_or_back
    }

    #[inline]
    pub const fn is_unthrown(&self) -> bool {
        self.throwvx == CPOINT_THROWVX_SENTINEL
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpriteSheetDesc {
    /// Number of the first cell: the cells of all sheets before this one.
    pub start_idx: i32,
    pub end_idx: i32,
    pub w: i32,
    pub h: i32,
    pub row: i32,
    pub col: i32,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameDef {
    pub frame_id: u16,
    pub pic: u32,
    pub state: u32,
    pub wait: u32,
    pub next: i32,
    pub dvx: i32,
    pub dvy: i32,
    pub dvz: i32,
    pub hit_a: u32,
    pub hit_d: u32,
    pub hit_j: u32,
    pub hit_fa: u32,
    pub hit_ua: u32,
    pub hit_da: u32,
    pub hit_fj: u32,
    pub hit_uj: u32,
    pub hit_dj: u32,
    pub hit_ja: u32,
    pub mp: i32,
    pub centerx: i32,
    pub centery: i32,
    pub opoint: Opoint,
    pub bpoint: Bpoint,
    pub cpoint: Cpoint,
    pub wpoint: Wpoint,
    pub sound_id: i32,
    pub name: [u8; 4],
    pub itr_range: Range<u32>,
    pub bdy_range: Range<u32>,
}

impl Default for FrameDef {
    fn default() -> Self {
        Self {
            frame_id: 0,
            pic: 0,
            state: 0,
            wait: 1,
            next: 0,
            dvx: 0,
            dvy: 0,
            dvz: 0,
            hit_a: 0,
            hit_d: 0,
            hit_j: 0,
            hit_fa: 0,
            hit_ua: 0,
            hit_da: 0,
            hit_fj: 0,
            hit_uj: 0,
            hit_dj: 0,
            hit_ja: 0,
            mp: 0,
            centerx: 0,
            centery: 0,
            opoint: Opoint::default(),
            bpoint: Bpoint::default(),
            cpoint: Cpoint::default(),
            wpoint: Wpoint::default(),
            sound_id: -1,
            name: [0; 4],
            itr_range: 0..0,
            bdy_range: 0..0,
        }
    }
}

impl FrameDef {
    #[inline]
    pub fn itrs<'a>(&self, table: &'a SparseFrameTable) -> &'a [Itr] {
        &table.itrs[self.itr_range.start as usize..self.itr_range.end as usize]
    }

    #[inline]
    pub fn bdys<'a>(&self, table: &'a SparseFrameTable) -> &'a [Bdy] {
        &table.bdys[self.bdy_range.start as usize..self.bdy_range.end as usize]
    }

    /// The object its `opoint` spawns, if it has one.
    #[inline]
    pub fn opoint_id(&self) -> Option<u32> {
        (self.opoint.kind > 0 && self.opoint.oid > 0).then_some(self.opoint.oid)
    }

    /// The other objects it involves: what its `state` turns an object of type `obj_type` into, and
    /// what the rules spawn for its `state` or `hit_Fa`.
    ///
    /// With [`Self::opoint_id`] these are all the ids a frame can name. They are those of the
    /// edition its file comes from, so look them up with `AssetDb::resolve_ref`.
    pub fn ids_by_rule(&self, obj_type: u32) -> impl Iterator<Item = u32> {
        let is_char = obj_type == TYPE_CHARACTER;
        // `hit_Fa` is an input combo on characters and a homing opcode on everything else.
        let spawned: &[u32] = match self.hit_fa {
            _ if is_char => &[],
            5 => &[JAN_CHASEH_DAT],
            6 => &[JAN_CHASE_DAT],
            8 => &[BAT_CHASE_DAT],
            9 => &[FIRZEN_CHASEF_DAT, FIRZEN_CHASEI_DAT],
            11 => &[FIREN_FLAME_DAT, FIRZEN_CHASEF_DAT, FREEZE_COLUMN_DAT],
            13 => &[JULIAN_BALL_DAT],
            _ => &[],
        };
        let (other, fixed): (Option<u32>, &[u32]) = match self.state {
            4000..=4999 => (Some(self.state - 4000), &[]),
            8000..=8999 => (Some(self.state - 8000), &[]),
            9995 if is_char => (None, &[LOUISE_EX_DAT]),
            9996 if is_char => (None, &[LOUIS_ARMOUR_DAT, LOUIS_WRISTER_DAT]),
            _ => (None, &[]),
        };
        let fixed = spawned.iter().chain(fixed).copied();
        fixed.chain(other)
    }
}

/// What the original reads from a frame the `.dat` never defines: its loader (`0x0040bbf0`) zeroes
/// all 400 `frame_t` records up front and only sets `sound` to -1.
///
/// This is not `FrameDef::default()`, whose `wait: 1` is the parser's default for defined frames.
static BLANK_FRAME: LazyLock<FrameDef> = LazyLock::new(|| FrameDef {
    wait: 0,
    ..FrameDef::default()
});

/// Memory-compact sparse frame storage (`10.5x` smaller than dense `[frame_t; 400]`):
/// `[u16; 400]` LUT (`u16::MAX` = absent) + dense `Vec<FrameDef>` + flat `Vec<Itr>` / `Vec<Bdy>` arenas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SparseFrameTable {
    pub lut: [u16; MAX_FRAMES],
    pub frames: Vec<FrameDef>,
    pub itrs: Vec<Itr>,
    pub bdys: Vec<Bdy>,
}

impl Default for SparseFrameTable {
    fn default() -> Self {
        Self::new()
    }
}

impl SparseFrameTable {
    pub fn new() -> Self {
        Self {
            lut: [u16::MAX; MAX_FRAMES],
            frames: Vec::new(),
            itrs: Vec::new(),
            bdys: Vec::new(),
        }
    }

    /// Parity: `0x0040d940` (`dat_loader_t::is_frame_present`).
    #[inline]
    pub fn is_present(&self, frame_id: i32) -> bool {
        if frame_id < 0 || (frame_id as usize) >= MAX_FRAMES {
            return false;
        }
        self.lut[frame_id as usize] != u16::MAX
    }

    #[inline]
    pub fn get(&self, frame_id: usize) -> Option<&FrameDef> {
        let dense = *self.lut.get(frame_id)?;
        if dense == u16::MAX {
            None
        } else {
            self.frames.get(dense as usize)
        }
    }

    /// Whether `frame_id` is inside `0..400` but the `.dat` never defines it.
    #[inline]
    pub fn is_blank(&self, frame_id: usize) -> bool {
        self.lut.get(frame_id) == Some(&u16::MAX)
    }

    /// Frame as the simulation sees it: an undefined frame inside `0..400` reads as the original's
    /// blank record, and only an out-of-range id yields `None`.
    ///
    /// The original tests `present` in frame transitions (`0x0040e2d0`) and drawing alone, so those
    /// use [`Self::get`] and all other game logic uses this.
    #[inline]
    pub fn get_or_blank(&self, frame_id: usize) -> Option<&FrameDef> {
        if self.is_blank(frame_id) {
            Some(&BLANK_FRAME)
        } else {
            self.get(frame_id)
        }
    }

    #[inline]
    pub fn get_mut(&mut self, frame_id: usize) -> Option<&mut FrameDef> {
        let dense = *self.lut.get(frame_id)?;
        if dense == u16::MAX {
            None
        } else {
            self.frames.get_mut(dense as usize)
        }
    }

    #[inline]
    pub fn itrs(&self, frame_id: usize) -> &[Itr] {
        match self.get(frame_id) {
            Some(f) => f.itrs(self),
            None => &[],
        }
    }

    #[inline]
    pub fn bdys(&self, frame_id: usize) -> &[Bdy] {
        match self.get(frame_id) {
            Some(f) => f.bdys(self),
            None => &[],
        }
    }

    #[inline]
    pub fn present_count(&self) -> usize {
        self.frames.len()
    }

    /// Inserts or replaces a frame at `frame_id`, appending its `itrs` and `bdys` into the flat arenas.
    /// Returns `true` if an existing frame was overwritten.
    pub fn upsert_frame(
        &mut self,
        frame_id: usize,
        mut def: FrameDef,
        itrs: &[Itr],
        bdys: &[Bdy],
    ) -> bool {
        debug_assert!(frame_id < MAX_FRAMES);
        def.frame_id = frame_id as u16;

        let itr_start = self.itrs.len() as u32;
        self.itrs.extend_from_slice(itrs);
        def.itr_range = itr_start..(self.itrs.len() as u32);

        let bdy_start = self.bdys.len() as u32;
        self.bdys.extend_from_slice(bdys);
        def.bdy_range = bdy_start..(self.bdys.len() as u32);

        let existing = self.lut[frame_id];
        if existing != u16::MAX {
            self.frames[existing as usize] = def;
            true
        } else {
            let dense_idx = self.frames.len() as u16;
            self.lut[frame_id] = dense_idx;
            self.frames.push(def);
            false
        }
    }

    /// Rebuilds the `itrs` and `bdys` arenas so overwritten duplicate frames leave zero dead entries.
    pub fn compact_arenas(&mut self) {
        let mut new_itrs = Vec::with_capacity(self.itrs.len());
        let mut new_bdys = Vec::with_capacity(self.bdys.len());
        for fr in &mut self.frames {
            let is = new_itrs.len() as u32;
            new_itrs.extend_from_slice(
                &self.itrs[fr.itr_range.start as usize..fr.itr_range.end as usize],
            );
            fr.itr_range = is..(new_itrs.len() as u32);

            let bs = new_bdys.len() as u32;
            new_bdys.extend_from_slice(
                &self.bdys[fr.bdy_range.start as usize..fr.bdy_range.end as usize],
            );
            fr.bdy_range = bs..(new_bdys.len() as u32);
        }
        self.itrs = new_itrs;
        self.bdys = new_bdys;
    }
}

/// Deduplicated `.dat` sound path cache (replaces C++ global `s_sound_path_cache`) with 512 slots
/// for each edition.
///
/// Parity: `0x0040bd90` (`dat_loader_t::load_dat_sound_slot`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SoundPathCache {
    paths: Vec<String>,
    total_assigned: i32,
    /// What the paths of a guest edition start with. Empty for the edition being played.
    root: String,
    /// Slots that belong to the other editions.
    others: usize,
}

impl SoundPathCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Goes on after `paths`, of which `guests` guest editions have a share, with the edition being
    /// played.
    pub(crate) fn resume(paths: Vec<String>, guests: usize) -> Self {
        Self {
            total_assigned: paths.len() as i32,
            paths,
            root: String::new(),
            others: MAX_SOUND_SLOTS * guests,
        }
    }

    /// Goes on with a guest edition, whose files are all below `root`.
    pub(crate) fn enter_guest(&mut self, root: &str) {
        // Those without a slot have a number all the same.
        let assigned = self.total_assigned as usize;
        self.paths.resize(assigned, String::new());
        self.root = root.to_owned();
        self.others = assigned;
    }

    pub fn intern(&mut self, raw_sound_path: &str) -> i32 {
        let mut path = to_lower_posix_path(raw_sound_path);
        let fits = path.len() < 64;
        if !fits {
            path = path[..63].to_string();
        }
        path.insert_str(0, &self.root);
        if fits {
            if let Some(idx) = self.paths.iter().position(|known| *known == path) {
                return idx as i32;
            }
        }
        let slot = self.total_assigned;
        if self.paths.len() < self.others + MAX_SOUND_SLOTS {
            self.paths.push(path);
        }
        self.total_assigned += 1;
        slot
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.paths.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    #[inline]
    pub fn assigned_count(&self) -> i32 {
        self.total_assigned
    }

    #[inline]
    pub fn get(&self, slot: i32) -> Option<&str> {
        if slot < 0 {
            return None;
        }
        self.paths.get(slot as usize).map(String::as_str)
    }

    #[inline]
    pub fn paths(&self) -> &[String] {
        &self.paths
    }
}

/// Immutable parsed representation of a single `.dat` entity/weapon/projectile file (`file_t`).
#[derive(Clone, Debug, PartialEq)]
pub struct FileDef {
    /// Unique among all loaded objects, see [`lf2_core::GUEST_ID_SPAN`].
    pub id: u32,
    /// What the edition it comes from calls it. The same as `id` for everything but guests. Rules
    /// about certain objects compare this one, and so does what the `.dat` files say.
    pub original_id: u32,
    /// Position of its edition in `AssetDb::guests`, or `None` for the edition being played.
    pub guest: Option<u8>,
    pub obj_type: u32,
    pub source_path: String,
    pub name: String,
    pub head: String,
    pub small: String,
    pub sheets: Vec<SpriteSheetDesc>,
    pub walking_frame_rate: u32,
    pub walking_speed: f64,
    pub walking_speedz: f64,
    pub running_frame_rate: u32,
    pub running_speed: f64,
    pub running_speedz: f64,
    pub heavy_walking_speed: f64,
    pub heavy_walking_speedz: f64,
    pub heavy_running_speed: f64,
    pub heavy_running_speedz: f64,
    pub jump_height: f64,
    pub jump_distance: f64,
    pub jump_distancez: f64,
    pub dash_height: f64,
    pub dash_distance: f64,
    pub dash_distancez: f64,
    pub rowing_height: f64,
    pub rowing_distance: f64,
    pub weapon_hp: i32,
    pub weapon_drop_hurt: i32,
    pub weapon_hit_sound_id: i32,
    pub weapon_drop_sound_id: i32,
    pub weapon_broken_sound_id: i32,
    /// 1-based weapon strength table (`entry: 1..=4`, index 0 unused for 1:1 parity with `file_t`).
    pub attacking_itrs: [Itr; 5],
    pub frames: SparseFrameTable,
    pub data_crc: i32,
}

impl FileDef {
    /// A file before anything is read into it (`0x0040bbf0`, `0x0040ef70`).
    ///
    /// The original has no defaults for the walking and running speeds: it parses into memory it does
    /// not clear, so a file without them gets whatever was there. The 3000 comes from the C++ port.
    /// Characters get `set_usual_speeds` instead, the rest never walks.
    pub fn new(id: u32, obj_type: u32) -> Self {
        Self {
            id,
            original_id: id,
            guest: None,
            obj_type,
            source_path: String::new(),
            name: "none".into(),
            head: "none".into(),
            small: "none".into(),
            sheets: Vec::new(),
            walking_frame_rate: 3,
            walking_speed: 3000.0,
            walking_speedz: 3000.0,
            running_frame_rate: 3,
            running_speed: 3000.0,
            running_speedz: 3000.0,
            heavy_walking_speed: 3000.0,
            heavy_walking_speedz: 3000.0,
            heavy_running_speed: 3000.0,
            heavy_running_speedz: 3000.0,
            jump_height: 0.0,
            jump_distance: 0.0,
            jump_distancez: 0.0,
            dash_height: 0.0,
            dash_distance: 0.0,
            dash_distancez: 0.0,
            rowing_height: 0.0,
            rowing_distance: 0.0,
            weapon_hp: 0,
            weapon_drop_hurt: 0,
            weapon_hit_sound_id: -1,
            weapon_drop_sound_id: -1,
            weapon_broken_sound_id: -1,
            attacking_itrs: Default::default(),
            frames: SparseFrameTable::new(),
            data_crc: 0,
        }
    }

    /// Walks and runs like an ordinary fighter. For characters that do not say how fast they are,
    /// which happens in homemade data only: every character of the five editions sets all eight.
    pub(crate) fn set_usual_speeds(&mut self) {
        self.walking_speed = 4.0;
        self.walking_speedz = 2.0;
        self.running_speed = 8.0;
        self.running_speedz = 2.0;
        self.heavy_walking_speed = 3.0;
        self.heavy_walking_speedz = 1.5;
        self.heavy_running_speed = 5.0;
        self.heavy_running_speedz = 1.5;
    }

    #[inline]
    pub fn bmp_count(&self) -> usize {
        self.sheets.len()
    }

    /// Computes the exact 64-bit parity hash used by the C++ `exp3_cpp_ref` 380-file oracle.
    pub fn hash_parity(&self) -> u64 {
        let mut h = Fnv1a64::new();
        h.write_u32(self.walking_frame_rate);
        h.write_f64(self.walking_speed);
        h.write_f64(self.walking_speedz);
        h.write_u32(self.running_frame_rate);
        h.write_f64(self.running_speed);
        h.write_f64(self.running_speedz);
        h.write_f64(self.heavy_walking_speed);
        h.write_f64(self.heavy_walking_speedz);
        h.write_f64(self.heavy_running_speed);
        h.write_f64(self.heavy_running_speedz);
        h.write_f64(self.jump_height);
        h.write_f64(self.jump_distance);
        h.write_f64(self.jump_distancez);
        h.write_f64(self.dash_height);
        h.write_f64(self.dash_distance);
        h.write_f64(self.dash_distancez);
        h.write_f64(self.rowing_height);
        h.write_f64(self.rowing_distance);
        h.write_i32(self.weapon_hp);
        h.write_i32(self.weapon_drop_hurt);
        for w in &self.attacking_itrs {
            h.write_i32(w.dvx);
            h.write_i32(w.dvy);
            h.write_i32(w.fall);
            h.write_u32(w.arest);
            h.write_u32(w.vrest);
            h.write_u32(w.respond);
            h.write_u32(w.effect);
            h.write_u32(w.bdefend);
            h.write_i32(w.injury);
        }
        h.write_i32(self.sheets.len() as i32);
        h.write_i32(self.data_crc);

        for idx in 0..MAX_FRAMES {
            let Some(fr) = self.frames.get(idx) else {
                continue;
            };
            h.write_u32(idx as u32);
            h.write_u32(1); // present
            h.write_u32(fr.pic);
            h.write_u32(fr.state);
            h.write_u32(fr.wait);
            h.write_i32(fr.next);
            h.write_i32(fr.dvx);
            h.write_i32(fr.dvy);
            h.write_i32(fr.dvz);
            h.write_u32(fr.hit_a);
            h.write_u32(fr.hit_d);
            h.write_u32(fr.hit_j);
            h.write_u32(fr.hit_fa);
            h.write_u32(fr.hit_ua);
            h.write_u32(fr.hit_da);
            h.write_u32(fr.hit_fj);
            h.write_u32(fr.hit_uj);
            h.write_u32(fr.hit_dj);
            h.write_u32(fr.hit_ja);
            h.write_i32(fr.mp);
            h.write_i32(fr.centerx);
            h.write_i32(fr.centery);
            h.write_u32(fr.opoint.kind);
            h.write_i32(fr.opoint.x);
            h.write_i32(fr.opoint.y);
            h.write_u32(fr.opoint.action);
            h.write_i32(fr.opoint.dvx);
            h.write_i32(fr.opoint.dvy);
            h.write_u32(fr.opoint.oid);
            h.write_i32(fr.opoint.facing);
            h.write_i32(fr.bpoint.x);
            h.write_i32(fr.bpoint.y);
            h.write_i32(fr.cpoint.kind);
            h.write_i32(fr.cpoint.x);
            h.write_i32(fr.cpoint.y);
            h.write_i32(fr.cpoint.injury_or_front);
            h.write_i32(fr.cpoint.cover_or_back);
            h.write_i32(fr.cpoint.vaction);
            h.write_i32(fr.cpoint.aaction);
            h.write_i32(fr.cpoint.jaction);
            h.write_i32(fr.cpoint.daction);
            h.write_i32(fr.cpoint.throwvx);
            h.write_i32(fr.cpoint.throwvy);
            h.write_i32(fr.cpoint.hurtable);
            h.write_i32(fr.cpoint.decrease);
            h.write_i32(fr.cpoint.dircontrol);
            h.write_i32(fr.cpoint.taction);
            h.write_i32(fr.cpoint.throwinjury);
            h.write_i32(fr.cpoint.throwvz);
            h.write_u32(fr.wpoint.kind);
            h.write_i32(fr.wpoint.x);
            h.write_i32(fr.wpoint.y);
            h.write_u32(fr.wpoint.weaponact);
            h.write_u32(fr.wpoint.attacking);
            h.write_u32(fr.wpoint.cover);
            h.write_i32(fr.wpoint.dvx);
            h.write_i32(fr.wpoint.dvy);
            h.write_i32(fr.wpoint.dvz);

            let itrs = fr.itrs(&self.frames);
            h.write_u32(itrs.len() as u32);
            for it in itrs {
                h.write_u32(it.kind);
                h.write_i32(it.x);
                h.write_i32(it.y);
                h.write_i32(it.w);
                h.write_i32(it.h);
                h.write_i32(it.dvx);
                h.write_i32(it.dvy);
                h.write_i32(it.fall);
                h.write_u32(it.arest);
                h.write_u32(it.vrest);
                h.write_u32(it.effect);
                h.write_u32(it.catching_act_1);
                h.write_u32(it.catching_act_2);
                h.write_u32(it.caught_act_1);
                h.write_u32(it.caught_act_2);
                h.write_u32(it.bdefend);
                h.write_i32(it.injury);
                h.write_u32(it.zwidth);
            }

            let bdys = fr.bdys(&self.frames);
            h.write_u32(bdys.len() as u32);
            for b in bdys {
                h.write_u32(b.kind);
                h.write_i32(b.x);
                h.write_i32(b.y);
                h.write_i32(b.w);
                h.write_i32(b.h);
            }
            h.write(&fr.name);
        }
        h.finish()
    }
}

/// Whether a word closes an `itr` whose `itr_end:` is missing. The original reads on until the next
/// `itr_end:`, through whatever the file means to say in between.
fn ends_unclosed_itr(word: &[u8]) -> bool {
    matches!(word, b"bdy:" | b"opoint:")
}

struct DatScanner {
    tokens: Vec<Vec<u8>>, // reversed stack
}

#[inline]
fn is_c_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C)
}

impl DatScanner {
    fn new(src: &[u8]) -> Self {
        let mut tokens = Vec::new();
        for mut line in src.split(|&b| b == b'\n') {
            // Rule 1: strip '#' inline comments to EOL (object/bg .dat ONLY — never stage.dat!)
            if let Some(pos) = line.iter().position(|&b| b == b'#') {
                line = &line[..pos];
            }
            let mut i = 0;
            while i < line.len() {
                while i < line.len() && is_c_space(line[i]) {
                    i += 1;
                }
                let start = i;
                while i < line.len() && !is_c_space(line[i]) {
                    i += 1;
                }
                if i > start {
                    let tok = &line[start..i];
                    // Rule 2: normalize malformed `<frame_end` / `<bmp_end` missing '>'
                    if tok.starts_with(b"<frame_end") && tok != b"<frame_end>" {
                        tokens.push(b"<frame_end>".to_vec());
                    } else if tok.starts_with(b"<bmp_end") && tok != b"<bmp_end>" {
                        tokens.push(b"<bmp_end>".to_vec());
                    } else {
                        tokens.push(tok.to_vec());
                    }
                }
            }
        }
        tokens.reverse();
        Self { tokens }
    }

    fn next(&mut self) -> Option<Vec<u8>> {
        self.tokens.pop()
    }

    fn push_back(&mut self, tok: Vec<u8>) {
        if !tok.is_empty() {
            self.tokens.push(tok);
        }
    }

    fn starts_numeric(s: &[u8]) -> bool {
        if s.is_empty() {
            return false;
        }
        let mut i = 0;
        if s[0] == b'+' || s[0] == b'-' {
            i += 1;
        }
        if i >= s.len() {
            return false;
        }
        if s[i].is_ascii_digit() {
            return true;
        }
        s[i] == b'.' && i + 1 < s.len() && s[i + 1].is_ascii_digit()
    }

    fn maybe_push_rest(&mut self, rest: &[u8]) {
        if !rest.is_empty()
            && (rest.ends_with(b":") || rest[0] == b'<' || rest[0].is_ascii_alphabetic())
        {
            self.push_back(rest.to_vec());
        }
    }

    /// Mimics C `strtod` prefix parsing on an ASCII byte token.
    fn parse_strtod_prefix(t: &[u8]) -> (f64, usize) {
        let mut i = 0;
        if i < t.len() && (t[i] == b'+' || t[i] == b'-') {
            i += 1;
        }
        let mut saw_digit = false;
        while i < t.len() && t[i].is_ascii_digit() {
            saw_digit = true;
            i += 1;
        }
        if i < t.len() && t[i] == b'.' {
            i += 1;
            while i < t.len() && t[i].is_ascii_digit() {
                saw_digit = true;
                i += 1;
            }
        }
        if saw_digit && i < t.len() && (t[i] == b'e' || t[i] == b'E') {
            let save = i;
            i += 1;
            if i < t.len() && (t[i] == b'+' || t[i] == b'-') {
                i += 1;
            }
            let exp_start = i;
            while i < t.len() && t[i].is_ascii_digit() {
                i += 1;
            }
            if i == exp_start {
                i = save;
            }
        }
        let s = std::str::from_utf8(&t[..i]).unwrap_or("0");
        let v = s.parse::<f64>().unwrap_or(0.0);
        (if v.is_finite() { v } else { 0.0 }, i)
    }

    fn read_double(&mut self, out: &mut f64) -> bool {
        let Some(t) = self.next() else {
            return false;
        };
        if !Self::starts_numeric(&t) {
            self.push_back(t);
            *out = 0.0;
            return false;
        }
        let (val, end) = Self::parse_strtod_prefix(&t);
        self.maybe_push_rest(&t[end..]);
        *out = val;
        true
    }

    /// 1:1 parity with `dat_scanner_t::read_int_any` (`vc6_fscanf_wrapping_int32_parser_p6`).
    fn read_i32(&mut self, out: &mut i32, preserve_cpoint_sentinel: bool) -> bool {
        let Some(t) = self.next() else {
            return false;
        };
        if !Self::starts_numeric(&t) {
            self.push_back(t);
            *out = 0;
            return false;
        }
        let mut pos = 0usize;
        let mut neg = false;
        if t[pos] == b'+' || t[pos] == b'-' {
            neg = t[pos] == b'-';
            pos += 1;
        }
        let digit_start = pos;
        let mut acc: u32 = 0;
        while pos < t.len() && t[pos].is_ascii_digit() {
            acc = acc.wrapping_mul(10).wrapping_add(u32::from(t[pos] - b'0'));
            pos += 1;
        }
        let digit_count = pos - digit_start;
        let is_float_tok = pos < t.len() && matches!(t[pos], b'.' | b'e' | b'E');
        if !is_float_tok && digit_count > 0 {
            self.maybe_push_rest(&t[pos..]);
            let iv = if neg {
                0u32.wrapping_sub(acc) as i32
            } else {
                acc as i32
            };
            if digit_count <= 10 && (iv == -842_150_451 || iv == -559_038_737) {
                *out = if preserve_cpoint_sentinel {
                    CPOINT_THROWVX_SENTINEL
                } else {
                    0
                };
                return true;
            }
            *out = iv;
            return true;
        }
        let (mut val, end) = Self::parse_strtod_prefix(&t);
        self.maybe_push_rest(&t[end..]);
        let ll = val as i64;
        if ll == -842_150_451 || ll == -559_038_737 {
            *out = if preserve_cpoint_sentinel {
                CPOINT_THROWVX_SENTINEL
            } else {
                0
            };
            return true;
        }
        val = val.clamp(-10_000_000.0, 10_000_000.0);
        *out = val as i32;
        true
    }

    fn read_u32(&mut self, out: &mut u32) -> bool {
        let mut v = 0i32;
        let ok = self.read_i32(&mut v, false);
        *out = v as u32;
        ok
    }

    fn read_path_token(&mut self) -> Option<Vec<u8>> {
        let out = self.next()?;
        if out.ends_with(b":") || out == b"<frame_end>" || out == b"<bmp_end>" || out == b"<frame>"
        {
            self.push_back(out);
            return None;
        }
        Some(out)
    }
}

/// What a weapon does in the hand, by the kind of swing (`0x0040EF70`). A field that is left out is 0.
fn read_weapon_strengths(scan: &mut DatScanner, strengths: &mut [Itr; 5]) {
    let mut entry = 0;
    while let Some(word) = scan.next() {
        match word.as_slice() {
            b"<weapon_strength_list_end>" => break,
            // The original would read on for the end of the list, and hang without one.
            b"<frame>" => {
                scan.push_back(word);
                break;
            }
            b"entry:" => {
                scan.read_i32(&mut entry, false);
                scan.next(); // Its name, which is only there for the reader.
                continue;
            }
            _ => {}
        }
        // Entry 0 is never used, because `attacking: 0` is a weapon that only is held.
        let Some(strength) = usize::try_from(entry)
            .ok()
            .and_then(|entry| strengths.get_mut(entry))
        else {
            continue;
        };
        match word.as_slice() {
            b"dvx:" => scan.read_i32(&mut strength.dvx, false),
            b"dvy:" => scan.read_i32(&mut strength.dvy, false),
            b"fall:" => scan.read_i32(&mut strength.fall, false),
            b"arest:" => scan.read_u32(&mut strength.arest),
            b"vrest:" => scan.read_u32(&mut strength.vrest),
            b"respond:" => scan.read_u32(&mut strength.respond),
            b"effect:" => scan.read_u32(&mut strength.effect),
            b"bdefend:" => scan.read_u32(&mut strength.bdefend),
            b"injury:" => scan.read_i32(&mut strength.injury, false),
            b"zwidth:" => scan.read_u32(&mut strength.zwidth),
            _ => false,
        };
    }
}

/// Parses decrypted `.dat` content into a sparse `FileDef` without populating a sound path cache.
pub fn parse_dat_content(content: &[u8], id: u32, obj_type: u32) -> FileDef {
    parse_dat_content_with_sounds(content, id, obj_type, None, None)
}

/// Parses decrypted `.dat` content into a sparse `FileDef` with 1:1 parity to `0x0040ef70`
/// (`dat_loader_t::parse_content`), optionally updating a shared `SoundPathCache` and `data_crc`.
pub fn parse_dat_content_with_sounds(
    content: &[u8],
    id: u32,
    obj_type: u32,
    mut sound_cache: Option<&mut SoundPathCache>,
    mut inout_crc: Option<&mut i32>,
) -> FileDef {
    let mut f = FileDef::new(id, obj_type);
    if obj_type == TYPE_CHARACTER {
        f.set_usual_speeds();
    }
    let mut scan = DatScanner::new(content);
    let mut had_duplicate_frame = false;

    while let Some(token) = scan.next() {
        accumulate_token_crc(&token, &mut f.data_crc);
        if let Some(ext) = inout_crc.as_deref_mut() {
            accumulate_token_crc(&token, ext);
        }

        if token == b"<bmp_begin>" {
            while let Some(t) = scan.next() {
                if t == b"<bmp_end>" {
                    break;
                }
                if t == b"<frame>" {
                    scan.push_back(t);
                    break;
                }
                match t.as_slice() {
                    b"name:" => {
                        if let Some(v) = scan.next() {
                            f.name = String::from_utf8_lossy(&v).into_owned();
                        }
                    }
                    b"head:" => {
                        if let Some(v) = scan.read_path_token() {
                            f.head = String::from_utf8_lossy(&v).into_owned();
                        }
                    }
                    b"small:" => {
                        if let Some(v) = scan.read_path_token() {
                            f.small = String::from_utf8_lossy(&v).into_owned();
                        }
                    }
                    b"weapon_hit_sound:" => {
                        if let Some(v) = scan.read_path_token() {
                            let s = String::from_utf8_lossy(&v);
                            if let Some(cache) = sound_cache.as_deref_mut() {
                                f.weapon_hit_sound_id = cache.intern(&s);
                            }
                        }
                    }
                    b"weapon_drop_sound:" => {
                        if let Some(v) = scan.read_path_token() {
                            let s = String::from_utf8_lossy(&v);
                            if let Some(cache) = sound_cache.as_deref_mut() {
                                f.weapon_drop_sound_id = cache.intern(&s);
                            }
                        }
                    }
                    b"weapon_broken_sound:" => {
                        if let Some(v) = scan.read_path_token() {
                            let s = String::from_utf8_lossy(&v);
                            if let Some(cache) = sound_cache.as_deref_mut() {
                                f.weapon_broken_sound_id = cache.intern(&s);
                            }
                        }
                    }
                    // The original compares four characters and never reads the range in
                    // `file(0-69):`, which the real data gets wrong in places.
                    s if s.starts_with(b"file") => {
                        let path_val = scan.read_path_token();
                        let mut w = 79i32;
                        let mut h = 79i32;
                        let mut row = 10i32;
                        let mut col = 7i32;
                        while let Some(prop) = scan.next() {
                            match prop.as_slice() {
                                b"w:" => {
                                    scan.read_i32(&mut w, false);
                                }
                                b"h:" => {
                                    scan.read_i32(&mut h, false);
                                }
                                b"row:" => {
                                    scan.read_i32(&mut row, false);
                                }
                                b"col:" => {
                                    scan.read_i32(&mut col, false);
                                    break;
                                }
                                _ => {
                                    scan.push_back(prop);
                                    break;
                                }
                            }
                        }
                        if f.sheets.len() < MAX_BMP_SHEETS {
                            if let Some(pv) = path_val {
                                let start_idx = f
                                    .sheets
                                    .last()
                                    .map_or(0, |last| last.end_idx.saturating_add(1));
                                let cells = row.saturating_mul(col);
                                f.sheets.push(SpriteSheetDesc {
                                    start_idx,
                                    end_idx: start_idx.saturating_add(cells).saturating_sub(1),
                                    w,
                                    h,
                                    row,
                                    col,
                                    path: String::from_utf8_lossy(&pv).into_owned(),
                                });
                            }
                        }
                    }
                    b"walking_frame_rate" => {
                        scan.read_u32(&mut f.walking_frame_rate);
                    }
                    b"walking_speed" => {
                        scan.read_double(&mut f.walking_speed);
                    }
                    b"walking_speedz" => {
                        scan.read_double(&mut f.walking_speedz);
                    }
                    b"running_frame_rate" => {
                        scan.read_u32(&mut f.running_frame_rate);
                    }
                    b"running_speed" => {
                        scan.read_double(&mut f.running_speed);
                    }
                    b"running_speedz" => {
                        scan.read_double(&mut f.running_speedz);
                    }
                    b"heavy_walking_speed" => {
                        scan.read_double(&mut f.heavy_walking_speed);
                    }
                    b"heavy_walking_speedz" => {
                        scan.read_double(&mut f.heavy_walking_speedz);
                    }
                    b"heavy_running_speed" => {
                        scan.read_double(&mut f.heavy_running_speed);
                    }
                    b"heavy_running_speedz" => {
                        scan.read_double(&mut f.heavy_running_speedz);
                    }
                    b"jump_height" => {
                        scan.read_double(&mut f.jump_height);
                    }
                    b"jump_distance" => {
                        scan.read_double(&mut f.jump_distance);
                    }
                    b"jump_distancez" => {
                        scan.read_double(&mut f.jump_distancez);
                    }
                    b"dash_height" => {
                        scan.read_double(&mut f.dash_height);
                    }
                    b"dash_distance" => {
                        scan.read_double(&mut f.dash_distance);
                    }
                    b"dash_distancez" => {
                        scan.read_double(&mut f.dash_distancez);
                    }
                    b"rowing_height" => {
                        scan.read_double(&mut f.rowing_height);
                    }
                    b"rowing_distance" => {
                        scan.read_double(&mut f.rowing_distance);
                    }
                    b"weapon_hp:" => {
                        scan.read_i32(&mut f.weapon_hp, false);
                    }
                    b"weapon_drop_hurt:" => {
                        scan.read_i32(&mut f.weapon_drop_hurt, false);
                    }
                    _ => {}
                }
            }
        } else if token == b"<weapon_strength_list>" {
            // Next to the picture section and the frames. Inside the picture section the original
            // reads over it.
            read_weapon_strengths(&mut scan, &mut f.attacking_itrs);
        } else if token == b"<frame>" {
            let Some(ftok) = scan.next() else {
                break;
            };
            // Rule 7: skip non-numeric `<frame> transform` blocks without corrupting frame 0
            if ftok.is_empty() || !ftok[0].is_ascii_digit() {
                if ftok == b"<frame>" {
                    scan.push_back(ftok);
                } else if ftok != b"<frame_end>" {
                    while let Some(t) = scan.next() {
                        if t == b"<frame_end>" {
                            break;
                        }
                        if t == b"<frame>" {
                            scan.push_back(t);
                            break;
                        }
                    }
                }
                continue;
            }
            let mut end = 0;
            while end < ftok.len() && ftok[end].is_ascii_digit() {
                end += 1;
            }
            let frame_id: i32 = std::str::from_utf8(&ftok[..end])
                .unwrap_or("-1")
                .parse()
                .unwrap_or(-1);
            let frame_name: Vec<u8> = if end < ftok.len() {
                // Rule 6: glued frame ID & name (`362~~~Thunder_Wave~~~`)
                ftok[end..].to_vec()
            } else if let Some(maybe) = scan.next() {
                if maybe.ends_with(b":") || maybe == b"<frame_end>" || maybe == b"<frame>" {
                    scan.push_back(maybe);
                    Vec::new()
                } else {
                    maybe
                }
            } else {
                Vec::new()
            };

            if frame_id >= 0 && (frame_id as usize) < MAX_FRAMES {
                // A frame that is defined again keeps what the new definition leaves out, apart from
                // its itrs and bdys (`0x0040ef70` only sets their counts to 0).
                let before = f.frames.get(frame_id as usize);
                let mut frame = before.cloned().unwrap_or_default();
                frame.name = Default::default();
                let n = frame_name.len().min(3);
                frame.name[..n].copy_from_slice(&frame_name[..n]);
                let mut frame_itrs: Vec<Itr> = Vec::new();
                let mut frame_bdys: Vec<Bdy> = Vec::new();

                let mut hit_boundary = false;
                while !hit_boundary {
                    let Some(t) = scan.next() else {
                        break;
                    };
                    if t == b"<frame_end>" {
                        break;
                    }
                    if t == b"<frame>" {
                        scan.push_back(t);
                        break;
                    }
                    match t.as_slice() {
                        b"pic:" => {
                            scan.read_u32(&mut frame.pic);
                        }
                        b"state:" => {
                            scan.read_u32(&mut frame.state);
                        }
                        b"wait:" => {
                            scan.read_u32(&mut frame.wait);
                        }
                        b"next:" => {
                            scan.read_i32(&mut frame.next, false);
                        }
                        b"dvx:" => {
                            scan.read_i32(&mut frame.dvx, false);
                        }
                        b"dvy:" => {
                            scan.read_i32(&mut frame.dvy, false);
                        }
                        b"dvz:" => {
                            scan.read_i32(&mut frame.dvz, false);
                        }
                        b"centerx:" => {
                            scan.read_i32(&mut frame.centerx, false);
                        }
                        b"centery:" => {
                            scan.read_i32(&mut frame.centery, false);
                        }
                        b"hit_a:" => {
                            scan.read_u32(&mut frame.hit_a);
                        }
                        b"hit_d:" => {
                            scan.read_u32(&mut frame.hit_d);
                        }
                        b"hit_j:" => {
                            scan.read_u32(&mut frame.hit_j);
                        }
                        b"hit_Fa:" => {
                            scan.read_u32(&mut frame.hit_fa);
                        }
                        b"hit_Ua:" => {
                            scan.read_u32(&mut frame.hit_ua);
                        }
                        b"hit_Da:" => {
                            scan.read_u32(&mut frame.hit_da);
                        }
                        b"hit_Fj:" => {
                            scan.read_u32(&mut frame.hit_fj);
                        }
                        b"hit_Uj:" => {
                            scan.read_u32(&mut frame.hit_uj);
                        }
                        b"hit_Dj:" => {
                            scan.read_u32(&mut frame.hit_dj);
                        }
                        b"hit_ja:" => {
                            scan.read_u32(&mut frame.hit_ja);
                        }
                        b"mp:" => {
                            scan.read_i32(&mut frame.mp, false);
                        }
                        b"sound:" => {
                            if let Some(v) = scan.read_path_token() {
                                let s = String::from_utf8_lossy(&v);
                                if let Some(cache) = sound_cache.as_deref_mut() {
                                    frame.sound_id = cache.intern(&s);
                                }
                            }
                        }
                        b"bpoint:" => {
                            while let Some(st) = scan.next() {
                                if st == b"bpoint_end:" {
                                    break;
                                }
                                if st == b"<frame_end>" {
                                    hit_boundary = true;
                                    break;
                                }
                                if st == b"<frame>" {
                                    scan.push_back(st);
                                    hit_boundary = true;
                                    break;
                                }
                                match st.as_slice() {
                                    b"x:" => {
                                        scan.read_i32(&mut frame.bpoint.x, false);
                                    }
                                    b"y:" => {
                                        scan.read_i32(&mut frame.bpoint.y, false);
                                    }
                                    _ => {}
                                }
                            }
                        }
                        b"wpoint:" => {
                            while let Some(st) = scan.next() {
                                if st == b"wpoint_end:" {
                                    break;
                                }
                                if st == b"<frame_end>" {
                                    hit_boundary = true;
                                    break;
                                }
                                if st == b"<frame>" {
                                    scan.push_back(st);
                                    hit_boundary = true;
                                    break;
                                }
                                match st.as_slice() {
                                    b"kind:" => {
                                        scan.read_u32(&mut frame.wpoint.kind);
                                    }
                                    b"x:" => {
                                        scan.read_i32(&mut frame.wpoint.x, false);
                                    }
                                    b"y:" => {
                                        scan.read_i32(&mut frame.wpoint.y, false);
                                    }
                                    b"weaponact:" => {
                                        scan.read_u32(&mut frame.wpoint.weaponact);
                                    }
                                    b"attacking:" => {
                                        scan.read_u32(&mut frame.wpoint.attacking);
                                    }
                                    b"cover:" => {
                                        scan.read_u32(&mut frame.wpoint.cover);
                                    }
                                    b"dvx:" => {
                                        scan.read_i32(&mut frame.wpoint.dvx, false);
                                    }
                                    b"dvy:" => {
                                        scan.read_i32(&mut frame.wpoint.dvy, false);
                                    }
                                    b"dvz:" => {
                                        scan.read_i32(&mut frame.wpoint.dvz, false);
                                    }
                                    _ => {}
                                }
                            }
                        }
                        b"cpoint:" => {
                            frame.cpoint.throwvx = CPOINT_THROWVX_SENTINEL;
                            while let Some(st) = scan.next() {
                                if st == b"cpoint_end:" {
                                    break;
                                }
                                if st == b"<frame_end>" {
                                    hit_boundary = true;
                                    break;
                                }
                                if st == b"<frame>" {
                                    scan.push_back(st);
                                    hit_boundary = true;
                                    break;
                                }
                                match st.as_slice() {
                                    b"kind:" => {
                                        scan.read_i32(&mut frame.cpoint.kind, false);
                                    }
                                    b"x:" => {
                                        scan.read_i32(&mut frame.cpoint.x, false);
                                    }
                                    b"y:" => {
                                        scan.read_i32(&mut frame.cpoint.y, false);
                                    }
                                    b"injury:" | b"fronthurtact:" => {
                                        scan.read_i32(&mut frame.cpoint.injury_or_front, false);
                                    }
                                    b"cover:" | b"backhurtact:" => {
                                        scan.read_i32(&mut frame.cpoint.cover_or_back, false);
                                    }
                                    b"vaction:" => {
                                        scan.read_i32(&mut frame.cpoint.vaction, false);
                                    }
                                    b"aaction:" => {
                                        scan.read_i32(&mut frame.cpoint.aaction, false);
                                    }
                                    b"jaction:" => {
                                        scan.read_i32(&mut frame.cpoint.jaction, false);
                                    }
                                    b"daction:" => {
                                        scan.read_i32(&mut frame.cpoint.daction, false);
                                    }
                                    b"taction:" => {
                                        scan.read_i32(&mut frame.cpoint.taction, false);
                                    }
                                    b"throwvx:" => {
                                        scan.read_i32(&mut frame.cpoint.throwvx, true);
                                    }
                                    b"throwvy:" => {
                                        scan.read_i32(&mut frame.cpoint.throwvy, false);
                                    }
                                    b"throwvz:" => {
                                        scan.read_i32(&mut frame.cpoint.throwvz, false);
                                    }
                                    b"hurtable:" => {
                                        scan.read_i32(&mut frame.cpoint.hurtable, false);
                                    }
                                    b"throwinjury:" => {
                                        scan.read_i32(&mut frame.cpoint.throwinjury, false);
                                    }
                                    b"decrease:" => {
                                        scan.read_i32(&mut frame.cpoint.decrease, false);
                                    }
                                    b"dircontrol:" => {
                                        scan.read_i32(&mut frame.cpoint.dircontrol, false);
                                    }
                                    _ => {}
                                }
                            }
                        }
                        b"opoint:" => {
                            while let Some(st) = scan.next() {
                                if st == b"opoint_end:" {
                                    break;
                                }
                                if st == b"<frame_end>" {
                                    hit_boundary = true;
                                    break;
                                }
                                if st == b"<frame>" {
                                    scan.push_back(st);
                                    hit_boundary = true;
                                    break;
                                }
                                match st.as_slice() {
                                    b"kind:" => {
                                        scan.read_u32(&mut frame.opoint.kind);
                                    }
                                    b"x:" => {
                                        scan.read_i32(&mut frame.opoint.x, false);
                                    }
                                    b"y:" => {
                                        scan.read_i32(&mut frame.opoint.y, false);
                                    }
                                    b"action:" => {
                                        scan.read_u32(&mut frame.opoint.action);
                                    }
                                    b"dvx:" => {
                                        scan.read_i32(&mut frame.opoint.dvx, false);
                                    }
                                    b"dvy:" => {
                                        scan.read_i32(&mut frame.opoint.dvy, false);
                                    }
                                    b"oid:" => {
                                        scan.read_u32(&mut frame.opoint.oid);
                                    }
                                    b"facing:" => {
                                        scan.read_i32(&mut frame.opoint.facing, false);
                                    }
                                    _ => {}
                                }
                            }
                        }
                        b"bdy:" => {
                            if frame_bdys.len() < MAX_BDYS_PER_FRAME {
                                let mut b = Bdy::default();
                                while let Some(st) = scan.next() {
                                    if st == b"bdy_end:" {
                                        break;
                                    }
                                    if st == b"<frame_end>" {
                                        hit_boundary = true;
                                        break;
                                    }
                                    if st == b"<frame>" {
                                        scan.push_back(st);
                                        hit_boundary = true;
                                        break;
                                    }
                                    match st.as_slice() {
                                        b"kind:" => {
                                            scan.read_u32(&mut b.kind);
                                        }
                                        b"x:" => {
                                            scan.read_i32(&mut b.x, false);
                                        }
                                        b"y:" => {
                                            scan.read_i32(&mut b.y, false);
                                        }
                                        b"w:" => {
                                            scan.read_i32(&mut b.w, false);
                                        }
                                        b"h:" => {
                                            scan.read_i32(&mut b.h, false);
                                        }
                                        _ => {}
                                    }
                                }
                                frame_bdys.push(b);
                            } else {
                                while let Some(st) = scan.next() {
                                    if st == b"bdy_end:" {
                                        break;
                                    }
                                    if st == b"<frame_end>" {
                                        hit_boundary = true;
                                        break;
                                    }
                                    if st == b"<frame>" {
                                        scan.push_back(st);
                                        hit_boundary = true;
                                        break;
                                    }
                                }
                            }
                        }
                        b"itr:" => {
                            if frame_itrs.len() < MAX_ITRS_PER_FRAME {
                                let mut it = Itr::default();
                                while let Some(st) = scan.next() {
                                    if st == b"itr_end:" {
                                        break;
                                    }
                                    if ends_unclosed_itr(&st) {
                                        scan.push_back(st);
                                        break;
                                    }
                                    if st == b"<frame_end>" {
                                        hit_boundary = true;
                                        break;
                                    }
                                    if st == b"<frame>" {
                                        scan.push_back(st);
                                        hit_boundary = true;
                                        break;
                                    }
                                    match st.as_slice() {
                                        b"kind:" => {
                                            scan.read_u32(&mut it.kind);
                                        }
                                        b"x:" => {
                                            scan.read_i32(&mut it.x, false);
                                        }
                                        b"y:" => {
                                            scan.read_i32(&mut it.y, false);
                                        }
                                        b"w:" => {
                                            scan.read_i32(&mut it.w, false);
                                        }
                                        b"h:" => {
                                            scan.read_i32(&mut it.h, false);
                                        }
                                        b"dvx:" => {
                                            scan.read_i32(&mut it.dvx, false);
                                        }
                                        b"dvy:" => {
                                            scan.read_i32(&mut it.dvy, false);
                                        }
                                        b"fall:" => {
                                            scan.read_i32(&mut it.fall, false);
                                        }
                                        b"arest:" => {
                                            scan.read_u32(&mut it.arest);
                                        }
                                        b"vrest:" => {
                                            scan.read_u32(&mut it.vrest);
                                        }
                                        b"bdefend:" => {
                                            scan.read_u32(&mut it.bdefend);
                                        }
                                        b"injury:" => {
                                            scan.read_i32(&mut it.injury, false);
                                        }
                                        b"zwidth:" => {
                                            scan.read_u32(&mut it.zwidth);
                                        }
                                        b"effect:" => {
                                            scan.read_u32(&mut it.effect);
                                        }
                                        b"catchingact:" => {
                                            scan.read_u32(&mut it.catching_act_1);
                                            scan.read_u32(&mut it.catching_act_2);
                                        }
                                        b"caughtact:" => {
                                            scan.read_u32(&mut it.caught_act_1);
                                            scan.read_u32(&mut it.caught_act_2);
                                        }
                                        _ => {}
                                    }
                                }
                                frame_itrs.push(it);
                            } else {
                                while let Some(st) = scan.next() {
                                    if st == b"itr_end:" {
                                        break;
                                    }
                                    if ends_unclosed_itr(&st) {
                                        scan.push_back(st);
                                        break;
                                    }
                                    if st == b"<frame_end>" {
                                        hit_boundary = true;
                                        break;
                                    }
                                    if st == b"<frame>" {
                                        scan.push_back(st);
                                        hit_boundary = true;
                                        break;
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }

                if f.frames
                    .upsert_frame(frame_id as usize, frame, &frame_itrs, &frame_bdys)
                {
                    had_duplicate_frame = true;
                }
            } else {
                while let Some(t) = scan.next() {
                    if t == b"<frame_end>" {
                        break;
                    }
                    if t == b"<frame>" {
                        scan.push_back(t);
                        break;
                    }
                }
            }
        }
    }

    if had_duplicate_frame {
        f.frames.compact_arenas();
    }
    f
}

/// Applies the known in-memory broken skill-link repairs for Kate & NTSD editions
/// (1:1 parity with `app.cpp:530-578`).
pub fn repair_missing_skill_links(edition: Edition, file_def: &mut FileDef) {
    if file_def.obj_type != TYPE_CHARACTER {
        return;
    }

    let resume = |frames: &mut SparseFrameTable, source: usize, missing: usize, target: i32| {
        let missing_absent = !frames.is_present(missing as i32);
        let target_ok = target == 999 || frames.is_present(target);
        if missing_absent && target_ok {
            if let Some(fr) = frames.get_mut(source) {
                if fr.next == missing as i32 {
                    fr.next = target;
                }
            }
        }
    };

    if edition.is_kate() && file_def.original_id == 5 {
        resume(&mut file_def.frames, 360, 361, 362);
    }

    // One input completes Itachi's Amaterasu. Defend during startup still casts early.
    if edition == Edition::Ntsd && file_def.original_id == 9 {
        let should_amaterasu = file_def
            .frames
            .get(293)
            .is_some_and(|f| f.next == 999 && f.hit_d == 294)
            && file_def.frames.get(294).is_some_and(|f| f.next == 295)
            && file_def.frames.is_present(295);
        if should_amaterasu {
            if let Some(f293) = file_def.frames.get_mut(293) {
                f293.next = 294;
            }
        }
    }

    if edition == Edition::Ntsd && file_def.original_id == 15 {
        resume(&mut file_def.frames, 124, 297, 999);
        resume(&mut file_def.frames, 125, 297, 999);
    }

    if edition == Edition::Ntsd && (file_def.original_id == 24 || file_def.original_id == 56) {
        let should_patch = !file_def.frames.is_present(29)
            && file_def.frames.is_present(294)
            && file_def
                .frames
                .get(292)
                .map(|f| f.hit_a == 294 && f.hit_d == 294 && f.hit_j == 294)
                .unwrap_or(false)
            && file_def
                .frames
                .get(293)
                .map(|f| f.hit_a == 294 && f.hit_d == 294 && f.hit_j == 29)
                .unwrap_or(false);
        if should_patch {
            if let Some(f293) = file_def.frames.get_mut(293) {
                f293.hit_j = 294;
            }
        }
    }

    if edition == Edition::Ntsd && file_def.original_id == 33 {
        resume(&mut file_def.frames, 128, 260, 999);
    }

    if matches!(edition, Edition::Kate2 | Edition::Kate3) && file_def.original_id == 30 {
        let has_bandit_chain = |frames: &SparseFrameTable| -> bool {
            let mut next = 351i32;
            for _ in 0..MAX_FRAMES {
                if next < 0 || (next as usize) >= MAX_FRAMES {
                    return false;
                }
                let Some(fr) = frames.get(next as usize) else {
                    return false;
                };
                if next == 320 {
                    return fr.state == 8053;
                }
                next = fr.next;
            }
            false
        };

        let should_synth = file_def
            .frames
            .get(0)
            .map(|f0| f0.hit_ja == 350)
            .unwrap_or(false)
            && !file_def.frames.is_present(350)
            && file_def
                .frames
                .get(351)
                .map(|f351| f351.next == 352)
                .unwrap_or(false)
            && has_bandit_chain(&file_def.frames);

        if should_synth {
            let (pic, centerx, centery, wpoint, idle_bdys) = {
                let idle = file_def.frames.get(0).unwrap();
                (
                    idle.pic,
                    idle.centerx,
                    idle.centery,
                    idle.wpoint.clone(),
                    idle.bdys(&file_def.frames).to_vec(),
                )
            };
            let ready = FrameDef {
                pic,
                centerx,
                centery,
                wpoint,
                state: 3,
                wait: 20,
                next: 999,
                hit_a: 351,
                mp: 25,
                ..Default::default()
            };
            file_def.frames.upsert_frame(350, ready, &[], &idle_bdys);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheets_are_numbered_by_the_cells_before_them() {
        let starts = |ranges: [&str; 4]| {
            let sheets = ranges.map(|range| format!("file{range}: a.bmp w: 9 h: 9 row: 5 col: 2"));
            let text = format!("<bmp_begin>\n{}\n<bmp_end>", sheets.join("\n"));
            let file = parse_dat_content(text.as_bytes(), 1, TYPE_CHARACTER);
            file.sheets
                .iter()
                .map(|s| (s.start_idx, s.end_idx))
                .collect::<Vec<_>>()
        };
        let counted = [(0, 9), (10, 19), (20, 29), (30, 39)];
        assert_eq!(starts(["(0-9)", "(10-19)", "(20-29)", "(30-39)"]), counted);
        assert_eq!(
            starts(["(0-9)", "(12-21)", "(21)", "(35-40)"]),
            counted,
            "off by some"
        );
        assert_eq!(
            starts(["(0-9)", "(10-19)", "(0-9)", "(10-19)"]),
            counted,
            "repeated"
        );
        assert_eq!(starts(["(0)", "", "(x)", "(9-0)"]), counted, "never read");
    }

    #[test]
    fn characters_without_speeds_walk_like_an_ordinary_fighter() {
        let speeds = |header: &str, obj_type: u32| {
            let text = format!("<bmp_begin>\nname: X\n{header}\n<bmp_end>");
            let f = parse_dat_content(text.as_bytes(), 1, obj_type);
            [
                (f.walking_speed, f.walking_speedz),
                (f.running_speed, f.running_speedz),
                (f.heavy_walking_speed, f.heavy_walking_speedz),
                (f.heavy_running_speed, f.heavy_running_speedz),
            ]
        };
        let usual = [(4.0, 2.0), (8.0, 2.0), (3.0, 1.5), (5.0, 1.5)];
        assert_eq!(speeds("", TYPE_CHARACTER), usual);

        let [_, _, heavy_walk, heavy_run] = usual;
        let some = "walking_speed 5.5\nrunning_speed 0\nrunning_speedz 1.3";
        assert_eq!(
            speeds(some, TYPE_CHARACTER),
            [(5.5, 2.0), (0.0, 1.3), heavy_walk, heavy_run],
            "what the file says stays"
        );
        // As in the C++ port, whose checksums of all files `dist_parity` compares.
        assert_eq!(
            speeds("", lf2_core::TYPE_LIGHT_WEAPON),
            [(3000.0, 3000.0); 4]
        );
    }

    /// Written like the files of the game, where the list comes after the picture section.
    #[test]
    fn weapon_strengths_are_read_between_the_pictures_and_the_frames() {
        let pictures = "file(0-99): a.bmp w: 48 h: 48 row: 10 col: 10\nweapon_hp: 200\n";
        let list = "<weapon_strength_list>\n\
             entry: 1 normal\n dvx: 2 fall: 40 vrest: 10 bdefend: 16 injury: 40\n\n\
             entry: 2 jump\n dvx: 7 dvy: -3 fall: 70 arest: 5 bdefend: 60 injury: 45\n\n\
             entry: 3 run\n respond: 2 effect: 1 zwidth: 20 injury: 50\n\
             <weapon_strength_list_end>\n";
        let frame = "<frame> 0 in_the_sky\n pic: 7 state: 1000 wait: 1 next: 0\n<frame_end>\n";
        let read =
            |text: &str| parse_dat_content(text.as_bytes(), 120, lf2_core::TYPE_LIGHT_WEAPON);

        let file = read(&format!(
            "<bmp_begin>\n{pictures}<bmp_end>\n\n{list}\n{frame}"
        ));
        let normal = Itr {
            dvx: 2,
            fall: 40,
            vrest: 10,
            bdefend: 16,
            injury: 40,
            ..Itr::default()
        };
        let jump = Itr {
            dvx: 7,
            dvy: -3,
            fall: 70,
            arest: 5,
            bdefend: 60,
            injury: 45,
            ..Itr::default()
        };
        let run = Itr {
            respond: 2,
            effect: 1,
            zwidth: 20,
            injury: 50,
            ..Itr::default()
        };
        let none = Itr::default();
        assert_eq!(file.attacking_itrs, [none.clone(), normal, jump, run, none]);
        assert_eq!((file.weapon_hp, file.sheets.len()), (200, 1));
        assert_eq!(
            file.frames.get(0).map(|f| (f.pic, f.state)),
            Some((7, 1000))
        );

        // Inside the picture section the original passes over the list.
        let inside = read(&format!("<bmp_begin>\n{list}{pictures}<bmp_end>\n{frame}"));
        assert_eq!(inside.attacking_itrs, <[Itr; 5]>::default());
        assert_eq!((inside.weapon_hp, inside.sheets.len()), (200, 1));

        // Without its end the list stops at the first frame.
        let open = list.replace("<weapon_strength_list_end>", "");
        let open = read(&format!("<bmp_begin>\n{pictures}<bmp_end>\n{open}{frame}"));
        assert_eq!(open.attacking_itrs, file.attacking_itrs);
        assert!(open.frames.is_present(0));
    }

    #[test]
    fn all_ten_malformed_dat_quirks_parsed_cleanly() {
        let malformed = br#"
<bmp_begin>
name: MalformedMod
head: sprite/sys/mod_f.bmp
small: sprite/sys/mod_s.bmp
file(0-69): sprite/sys/mod_0.bmp w: 79 h: 79 row: 10 col: 7
running_frame_rate 3.5
weapon_hit_sound: data\001.wav
<bmp_end
<frame> transform
  pic: 999
<frame_end>
<frame> 10 standing
  pic: 1 wait: 0next: 11
  hit_a: hit_d: 20
  dvy: -1.5
  itr: kind: 0 x: 5 y: -6842487454687 w: 50 h: 50 fall: -1
<frame_end>
<frame> 10 override_dup
  pic: 2 wait: 4 next: 12
  sound: DATA/001.WAV
  itr: kind: 0 x: 10 y: -6842487454687 w: 60 h: 60 fall: -1
  # unclosed itr hitting <frame_end>
<frame_end>
<frame> 244 kate_unsplit_hit_a
  pic: 3 hit_a:122
  cpoint: kind: 1 taction: -232 cpoint_end:
<frame_end>
<frame> 362~~~Thunder_Wave~~~
  pic: 7
  bdy: kind: 0 x: 0 y: 0 w: 30 h: 40
  # unclosed bdy AND unclosed <frame> before next <frame>
<frame> 20 unclosed_opoint
  cpoint: kind: 1 x: 1 y: 2 throwvx: -842150451 fronthurtact: 15 backhurtact: 22 cpoint_end:
  opoint: kind: 1 x: 3 y: 4 oid: 200
  dvx: -842150451
<frame_end
"#;
        let mut cache = SoundPathCache::new();
        let pf =
            parse_dat_content_with_sounds(malformed, 11, TYPE_CHARACTER, Some(&mut cache), None);

        assert_eq!(pf.name, "MalformedMod");
        assert_eq!(pf.sheets.len(), 1);
        assert_eq!(pf.sheets[0].end_idx, 69);
        assert_eq!(pf.running_frame_rate, 3);
        assert_eq!(pf.weapon_hit_sound_id, 0);
        assert_eq!(
            cache.len(),
            1,
            "sound path cache deduplicates case-insensitively"
        );

        assert!(
            !pf.frames.is_present(0),
            "<frame> transform must not corrupt frame 0"
        );
        let f10 = pf.frames.get(10).unwrap();
        assert_eq!(f10.pic, 2);
        assert_eq!(f10.sound_id, 0);
        let itrs10 = f10.itrs(&pf.frames);
        assert_eq!(itrs10.len(), 1, "duplicate frame 10 resets previous itrs");
        assert_eq!(itrs10[0].y, -604_552_159, "VC6 32-bit wrapping");
        assert_eq!(itrs10[0].fall, -1);

        // Kate frame 244: hit_a:122 MUST NOT be split, so hit_a remains 0
        let f244 = pf.frames.get(244).unwrap();
        assert_eq!(f244.hit_a, 0);
        assert_eq!(f244.cpoint.taction, -232);

        let f362 = pf.frames.get(362).unwrap();
        assert_eq!(&f362.name[..3], b"~~~");
        assert_eq!(f362.bdys(&pf.frames).len(), 1);

        let f20 = pf.frames.get(20).unwrap();
        assert_eq!(f20.dvx, 0, "0xCDCDCDCD cleared to 0 on normal fields");
        assert_eq!(f20.cpoint.throwvx, CPOINT_THROWVX_SENTINEL);
        assert!(f20.cpoint.is_unthrown());
        assert_eq!(f20.cpoint.fronthurtact(), 15);
        assert_eq!(f20.cpoint.backhurtact(), 22);
        assert_eq!(f20.opoint.oid, 200);
    }

    #[test]
    fn a_frame_defined_again_keeps_what_is_left_out() {
        let twice = b"<frame> 5 first\n pic: 3 state: 7 wait: 4 next: 6 hit_a: 20 mp: 150\n\
            sound: data\\001.wav\n\
            opoint: kind: 1 x: 80 y: 80 action: 99 oid: 203 facing: 0 opoint_end:\n\
            wpoint: kind: 1 x: 31 y: 48 weaponact: 30 wpoint_end:\n\
            itr: kind: 0 x: 1 y: 2 w: 3 h: 4 itr_end:\n\
            bdy: kind: 0 x: 1 y: 2 w: 3 h: 4 bdy_end:\n<frame_end>\n\
            <frame> 6 between\n pic: 1 next: 0\n<frame_end>\n\
            <frame> 5 again\n pic: 9 wait: 2 next: 7\n\
            wpoint: kind: 1 x: 40 wpoint_end:\n<frame_end>\n";
        let mut sounds = SoundPathCache::new();
        let file = parse_dat_content_with_sounds(twice, 1, TYPE_CHARACTER, Some(&mut sounds), None);
        let frame = file.frames.get(5).unwrap();
        assert_eq!(&frame.name[..3], b"aga");
        assert_eq!((frame.pic, frame.wait, frame.next), (9, 2, 7), "said again");
        assert_eq!((frame.state, frame.hit_a, frame.mp), (7, 20, 150));
        assert_eq!(frame.sound_id, 0);
        assert_eq!((frame.opoint.oid, frame.opoint.action), (203, 99));
        // Parts of a point are kept as well.
        assert_eq!((frame.wpoint.x, frame.wpoint.y), (40, 48));
        assert!(frame.itrs(&file.frames).is_empty() && frame.bdys(&file.frames).is_empty());
        assert!(
            file.frames.itrs.is_empty(),
            "nobody refers to them any more"
        );
        // Other frames start from scratch.
        let between = file.frames.get(6).unwrap();
        assert_eq!((between.state, between.mp, between.opoint.oid), (0, 0, 0));
    }

    #[test]
    fn an_unclosed_itr_ends_where_the_next_part_begins() {
        let body = "bdy:\n kind: 0 x: 1 y: 2 w: 3 h: 4\n bdy_end:\n";
        let spawn = "opoint:\n kind: 1 x: 24 y: 27 oid: 503\n opoint_end:\n";
        let itr = "itr:\n kind: 0 x: 6 y: 16 w: 39 h: 19 dvx: 8 injury: 55\n";
        // The sixth itr is one too many. It is left out, not what follows it.
        for (itrs, parts) in [
            (itr.to_string(), [body, spawn]),
            (itr.to_string(), [spawn, body]),
            (format!("{itr}itr_end:\n").repeat(5) + itr, [body, spawn]),
        ] {
            let kept = itrs.matches("itr:").count().min(5);
            let text = format!(
                "<frame> 48 a\n next: 49\n{itrs}{}<frame_end>\n<frame> 49 b\n next: 50\n<frame_end>\n",
                parts.concat()
            );
            let file = parse_dat_content(text.as_bytes(), 500, 3);
            let frame = file.frames.get(48).unwrap();
            let attacks = frame.itrs(&file.frames);
            assert_eq!(attacks.len(), kept, "{text}");
            for it in attacks {
                assert_eq!((it.kind, it.x, it.y, it.w, it.h), (0, 6, 16, 39, 19));
                assert_eq!((it.dvx, it.injury), (8, 55));
            }
            let bodies = frame.bdys(&file.frames);
            assert_eq!(bodies.len(), 1, "{text}");
            assert_eq!((bodies[0].x, bodies[0].y, bodies[0].w), (1, 2, 3));
            assert_eq!((frame.opoint.kind, frame.opoint.oid), (1, 503));
            assert_eq!((frame.opoint.x, frame.opoint.y), (24, 27));
            assert_eq!(file.frames.get(49).unwrap().next, 50);
        }
    }

    #[test]
    fn repair_missing_skill_links_handles_kate_and_ntsd() {
        // Kate Ver2/3 #30 bandit transform windup frame 350 synthesis
        let bandit_dat = br#"
<frame> 0 standing
  pic: 5 centerx: 39 centery: 79 hit_ja: 350
  bdy: kind: 0 x: 20 y: 15 w: 40 h: 60 bdy_end:
<frame_end>
<frame> 351 windup1 next: 352 <frame_end>
<frame> 352 windup2 next: 320 <frame_end>
<frame> 320 commit state: 8053 next: 0 <frame_end>
"#;
        let mut f30 = parse_dat_content(bandit_dat, 30, TYPE_CHARACTER);
        assert!(!f30.frames.is_present(350));
        repair_missing_skill_links(Edition::Kate2, &mut f30);
        let synth = f30.frames.get(350).expect("synthesized frame 350");
        assert_eq!(synth.pic, 5);
        assert_eq!(synth.wait, 20);
        assert_eq!(synth.state, 3);
        assert_eq!(synth.next, 999);
        assert_eq!(synth.hit_a, 351);
        assert_eq!(synth.mp, 25);
        assert_eq!(synth.bdys(&f30.frames).len(), 1);

        // NTSD #24 bad hit_j link 29 -> 294
        let ntsd24 = br#"
<frame> 292 a hit_a: 294 hit_d: 294 hit_j: 294 <frame_end>
<frame> 293 b hit_a: 294 hit_d: 294 hit_j: 29 <frame_end>
<frame> 294 c next: 0 <frame_end>
"#;
        let mut f24 = parse_dat_content(ntsd24, 24, TYPE_CHARACTER);
        repair_missing_skill_links(Edition::Ntsd, &mut f24);
        assert_eq!(f24.frames.get(293).unwrap().hit_j, 294);
    }
}
