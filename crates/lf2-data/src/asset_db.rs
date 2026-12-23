//! Immutable loaded `AssetDb`, dynamic character roster builder, and end-to-end VFS loader.

use crate::background::{default_arena_99, BackgroundDef};
use crate::cipher::{decode_dat_blob, decode_plaintext_or_compressed};
use crate::dat_loader::{
    parse_dat_content_with_sounds, repair_missing_skill_links, FileDef, SoundPathCache,
};
use crate::data_txt::DataTxt;
use crate::ruleset::{EditionRuleset, FileTraits};
use crate::stage_dat::{parse_stage_dat_bytes, StageCatalog};
use crate::DataError;
use lf2_core::{Edition, FileIdx, MemoryVfs, MAX_FILES, RANDOM_ROSTER_ID, TYPE_CHARACTER};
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

/// Immutable asset database built once per edition load (or atomically swapped on hot-reload).
#[derive(Clone, Debug)]
pub struct AssetDb {
    pub edition: Edition,
    pub ruleset: EditionRuleset,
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
}

impl AssetDb {
    /// Loads `data.txt`, all object `.dat`s (with `repair_missing_skill_links` and `FileTraits`),
    /// all `bg.dat`s, optional `stage.dat`, and builds the dynamic roster from an in-memory `MemoryVfs`.
    pub fn load_from_vfs(
        edition: Edition,
        vfs: &MemoryVfs,
        manifest_path: &str,
        stage_dat_path: Option<&str>,
    ) -> Result<Self, DataError> {
        let raw_manifest = vfs
            .read_file(manifest_path)
            .ok_or_else(|| DataError::NotFound(manifest_path.to_string()))?;
        let manifest_bytes = decode_plaintext_or_compressed(raw_manifest)?;
        let manifest_str = String::from_utf8_lossy(&manifest_bytes);

        let mut total_crc = 0i32;
        let manifest = DataTxt::parse(&manifest_str, Some(&mut total_crc))?;
        let ruleset = EditionRuleset::for_edition(edition);
        let mut sound_cache = SoundPathCache::new();

        let mut files = Vec::with_capacity(manifest.objects.len().min(MAX_FILES));
        let mut traits = Vec::with_capacity(manifest.objects.len().min(MAX_FILES));
        let mut file_id_map = HashMap::with_capacity(manifest.objects.len());

        for entry in &manifest.objects {
            if files.len() >= MAX_FILES {
                break;
            }
            let Some(raw) = vfs.read_file(&entry.file) else {
                continue;
            };
            let is_dat = has_dat_extension(&entry.file);
            let plain = decode_dat_blob(raw, is_dat)?;
            let mut file_def = parse_dat_content_with_sounds(
                &plain,
                entry.id as u32,
                entry.obj_type as u32,
                Some(&mut sound_cache),
                Some(&mut total_crc),
            );
            file_def.source_path = entry.file.clone();
            repair_missing_skill_links(edition, &mut file_def);
            let file_traits = ruleset.derive_traits(&file_def);

            let idx = FileIdx(files.len() as u16);
            file_id_map.insert(file_def.id, idx);
            files.push(file_def);
            traits.push(file_traits);
        }

        let mut backgrounds = Vec::with_capacity(manifest.backgrounds.len());
        for bg_entry in &manifest.backgrounds {
            let Some(raw) = vfs.read_file(&bg_entry.file) else {
                continue;
            };
            let is_dat = has_dat_extension(&bg_entry.file);
            let plain = decode_dat_blob(raw, is_dat)?;
            let text = String::from_utf8_lossy(&plain);
            let mut bg = BackgroundDef::parse_content(&text, Some(&mut total_crc));
            bg.id = bg_entry.id;
            backgrounds.push(bg);
        }

        let stages = if let Some(sp) = stage_dat_path {
            if let Some(raw_stage) = vfs.read_file(sp) {
                let is_dat = has_dat_extension(sp);
                let plain = decode_dat_blob(raw_stage, is_dat)?;
                parse_stage_dat_bytes(&plain)
            } else {
                StageCatalog::default()
            }
        } else {
            StageCatalog::default()
        };

        let roster = build_dynamic_roster(edition, &ruleset, &manifest, &files);

        Ok(Self {
            edition,
            ruleset,
            manifest,
            files,
            traits,
            file_id_map,
            backgrounds,
            default_arena: default_arena_99(),
            stages,
            sound_paths: sound_cache.paths().to_vec(),
            roster,
            data_crc: total_crc,
        })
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

    #[inline]
    pub fn sound_path(&self, sound_id: i32) -> Option<&str> {
        if sound_id < 0 {
            return None;
        }
        self.sound_paths.get(sound_id as usize).map(String::as_str)
    }

    /// Returns playable roster candidates eligible for Tournament random fill
    /// (excludes `RANDOM_ROSTER_ID`, `id == 99`, and hidden NTSD helper summons).
    pub fn tournament_candidates(&self) -> Vec<&RosterEntry> {
        self.roster
            .iter()
            .filter(|r| r.id != RANDOM_ROSTER_ID && !self.ruleset.is_tournament_excluded(r.id))
            .collect()
    }
}

/// Builds the dynamic character roster matching `app.cpp:587-625`:
/// 1. Leading `RANDOM_ROSTER_ID` ("Random") entry
/// 2. Base playable heroes (`type == 0`, `id in 1..=29`)
/// 3. Unlockable/enemy characters (`type == 0`, `id >= 30` and `frame[0].next != 1000`),
///    excluding NTSD summon helpers `{33, 39, 55}`.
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

    let make_entry = |f: &FileDef| -> RosterEntry {
        let dat_file = manifest
            .find_object(f.id as i32)
            .map(|e| e.file.clone())
            .unwrap_or_else(|| "data/davis.dat".into());
        let name = if !f.name.is_empty() && f.name != "none" {
            f.name.clone()
        } else {
            format!("ID_{}", f.id)
        };
        RosterEntry {
            id: f.id,
            name,
            dat_file,
            head_f: f.head.clone(),
            head_s: f.small.clone(),
        }
    };

    for f in files {
        if f.obj_type == TYPE_CHARACTER && (1..=29).contains(&f.id) {
            roster.push(make_entry(f));
        }
    }

    for f in files {
        if f.obj_type == TYPE_CHARACTER && f.id >= 30 {
            let f0_next = f.frames.get(0).map(|fr| fr.next).unwrap_or(0);
            if f0_next == 1000 {
                continue;
            }
            if ruleset.is_roster_hidden(f.id) {
                continue;
            }
            roster.push(make_entry(f));
        }
    }

    if roster.len() <= 1 {
        return fallback_classic_roster();
    }
    roster
}

/// Authentic 24-entry fallback roster from `app/menu.cpp` when no characters were loaded.
pub fn fallback_classic_roster() -> Vec<RosterEntry> {
    let rows: &[(u32, &str, &str, &str, &str)] = &[
        (RANDOM_ROSTER_ID, "Random", "data/davis.dat", "RFACE", "sprite/sys/davis_s.bmp"),
        (11, "Davis", "data/davis.dat", "sprite/sys/davis_f.bmp", "sprite/sys/davis_s.bmp"),
        (10, "Woody", "data/woody.dat", "sprite/sys/woody_f.bmp", "sprite/sys/woody_s.bmp"),
        (9, "Dennis", "data/dennis.dat", "sprite/sys/dennis_f.bmp", "sprite/sys/dennis_s.bmp"),
        (8, "Freeze", "data/freeze.dat", "sprite/sys/freeze_f.bmp", "sprite/sys/freeze_s.bmp"),
        (7, "Firen", "data/firen.dat", "sprite/sys/firen_f.bmp", "sprite/sys/firen_s.bmp"),
        (6, "Louis", "data/louis.dat", "sprite/sys/louis_f.bmp", "sprite/sys/louis_s.bmp"),
        (5, "Rudolf", "data/rudolf.dat", "sprite/sys/rudolf_f.bmp", "sprite/sys/rudolf_s.bmp"),
        (4, "Henry", "data/henry.dat", "sprite/sys/henry_f.bmp", "sprite/sys/henry_s.bmp"),
        (2, "John", "data/john.dat", "sprite/sys/john_f.bmp", "sprite/sys/john_s.bmp"),
        (1, "Deep", "data/deep.dat", "sprite/sys/deep_f.bmp", "sprite/sys/deep_s.bmp"),
        (30, "Bandit", "data/bandit.dat", "sprite/sys/bandit_f.bmp", "sprite/sys/bandit_s.bmp"),
        (31, "Hunter", "data/hunter.dat", "sprite/sys/hunter_f.bmp", "sprite/sys/hunter_s.bmp"),
        (32, "Mark", "data/mark.dat", "sprite/sys/mark_f.bmp", "sprite/sys/mark_s.bmp"),
        (33, "Jack", "data/jack.dat", "sprite/sys/jack_f.bmp", "sprite/sys/jack_s.bmp"),
        (34, "Sorcerer", "data/sorcerer.dat", "sprite/sys/sorcerer_f.bmp", "sprite/sys/sorcerer_s.bmp"),
        (35, "Monk", "data/monk.dat", "sprite/sys/monk_f.bmp", "sprite/sys/monk_s.bmp"),
        (36, "Jan", "data/jan.dat", "sprite/sys/jan_f.bmp", "sprite/sys/jan_s.bmp"),
        (37, "Knight", "data/knight.dat", "sprite/sys/knight_f.bmp", "sprite/sys/knight_s.bmp"),
        (38, "Bat", "data/bat.dat", "sprite/sys/bat_f.bmp", "sprite/sys/bat_s.bmp"),
        (39, "Justin", "data/justin.dat", "sprite/sys/justin_f.bmp", "sprite/sys/justin_s.bmp"),
        (50, "LouisEX", "data/louisEX.dat", "sprite/sys/louisEX_f.bmp", "sprite/sys/louisEX_s.bmp"),
        (51, "Firzen", "data/firzen.dat", "sprite/sys/firzen_f.bmp", "sprite/sys/firzen_s.bmp"),
        (52, "Julian", "data/julian.dat", "sprite/sys/julian_f.bmp", "sprite/sys/julian_s.bmp"),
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
            encrypt_dat(b"<bmp_begin>\nname: Davis\n<bmp_end>\n<frame> 0 standing next: 0 <frame_end>\n"),
        );
        vfs.write_file(
            "data/clone.dat",
            encrypt_dat(b"<bmp_begin>\nname: Clone\n<bmp_end>\n<frame> 0 standing next: 0 <frame_end>\n"),
        );
        vfs.write_file(
            "data/dummy.dat",
            encrypt_dat(b"<bmp_begin>\nname: FilteredDummy\n<bmp_end>\n<frame> 0 standing next: 1000 <frame_end>\n"),
        );
        vfs.write_file(
            "data/special99.dat",
            encrypt_dat(b"<bmp_begin>\nname: Boss99\n<bmp_end>\n<frame> 0 standing next: 0 <frame_end>\n"),
        );
        vfs.write_file(
            "bg/hkc.dat",
            encrypt_dat(b"name: HK_Coliseum\nwidth: 2400\nzboundary: 350 500\n"),
        );
        vfs.write_file(
            "data/stage.dat",
            encrypt_dat(b"<stage> id: 0 <phase> bound: 900 id: 30 hp: 100 <phase_end> <stage_end>\n"),
        );

        let db = AssetDb::load_from_vfs(Edition::Ntsd, &vfs, "data/data.txt", Some("data/stage.dat"))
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
}
