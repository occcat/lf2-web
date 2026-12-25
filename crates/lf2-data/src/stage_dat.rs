//! 5-edition `stage.dat` -> `StageCatalog` / `StageIr` lossless parser.
//!
//! CRITICAL GRAMMAR INVARIANT:
//! Unlike object/background `.dat` files, `stage.dat` MUST NOT strip `#tag` to end-of-line!
//! 249 live attributes across 4 editions (`<boss>`, `join: 250`, etc.) follow inline `#tag`
//! labels on the same line. Unrecognized `#word` tokens are skipped as a single token only.

use std::collections::BTreeMap;

/// Single spawn entry inside a stage phase.
#[derive(Clone, Debug, PartialEq)]
pub struct EnemySpawnIr {
    pub id: u32,
    pub hp: i32,
    pub times: u32,
    pub ratio: f64,
    pub is_boss: bool,
    pub is_soldier: bool,
    /// `0` = normal, `1` = `<soldier>`, `2` = `<boss>` / `boss:`.
    pub role: u8,
    pub spawn_x: i32,
    pub spawn_y: i32,
    pub act: i32,
    pub reserve: i32,
    pub join: i32,
    pub join_reserve: i32,
    pub explicit_x: bool,
    pub tags: Vec<String>,
}

impl Default for EnemySpawnIr {
    fn default() -> Self {
        Self {
            id: 0,
            hp: 500,
            times: 1,
            ratio: 0.0,
            is_boss: false,
            is_soldier: false,
            role: 0,
            spawn_x: 500,
            spawn_y: 0,
            act: 9,
            reserve: 0,
            join: 0,
            join_reserve: 0,
            explicit_x: false,
            tags: Vec::new(),
        }
    }
}

/// One phase inside a stage definition.
#[derive(Clone, Debug, PartialEq)]
pub struct PhaseIr {
    pub bound: i32,
    pub when_clear_goto_phase: i32,
    pub music: String,
    pub enemies: Vec<EnemySpawnIr>,
}

impl Default for PhaseIr {
    fn default() -> Self {
        Self {
            bound: -1,
            when_clear_goto_phase: -1,
            music: String::new(),
            enemies: Vec::new(),
        }
    }
}

/// One complete stage definition (`0 <= id < 60`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StageIr {
    pub id: u32,
    pub label: String,
    pub phases: Vec<PhaseIr>,
}

/// Complete parsed `stage.dat` catalog for one edition.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StageCatalog {
    pub stages: BTreeMap<u32, StageIr>,
    pub quirks_handled: Vec<String>,
    pub unmapped_grammar_tokens: Vec<String>,
}

impl StageCatalog {
    pub fn get(&self, stage_id: u32) -> Option<&StageIr> {
        self.stages.get(&stage_id)
    }

    /// The stage that follows `stage_id` through its exit, `None` for the last one of a chapter.
    pub fn next_in_chapter(&self, stage_id: u32) -> Option<u32> {
        let next = stage_id + 1;
        (!next.is_multiple_of(10) && self.stages.contains_key(&next)).then_some(next)
    }

    /// The first stage of the chapter after that of `stage_id`. Survival (`50`) is not one of them.
    pub fn next_chapter(&self, stage_id: u32) -> Option<u32> {
        let next = (stage_id / 10 + 1) * 10;
        (next < 50 && self.stages.contains_key(&next)).then_some(next)
    }

    pub fn stage_count(&self) -> usize {
        self.stages.len()
    }

    pub fn phase_count(&self) -> usize {
        self.stages.values().map(|s| s.phases.len()).sum()
    }

    pub fn entry_count(&self) -> usize {
        self.stages
            .values()
            .flat_map(|s| s.phases.iter())
            .map(|p| p.enemies.len())
            .sum()
    }
}

/// Parses decrypted `stage.dat` UTF-8 text into a `StageCatalog`.
pub fn parse_stage_dat(text: &str) -> StageCatalog {
    parse_stage_dat_bytes(text.as_bytes())
}

/// Parses raw decrypted `stage.dat` bytes (Latin-1 safe, tolerating trailing non-ASCII cipher
/// footers after `<end>`) with 100% parity to `stage.cpp` + `qa_stage_patches.py`.
pub fn parse_stage_dat_bytes(bytes: &[u8]) -> StageCatalog {
    let mut stream = CppByteStream::new(bytes);
    let mut catalog = StageCatalog::default();

    while let Some(tok) = stream.read_str() {
        if tok == "<stage>" {
            let mut active_stage_id: Option<u32> = None;

            while let Some(t) = stream.read_str() {
                if t == "<stage_end>" {
                    break;
                }
                if t == "id:" {
                    if let Some(sid) = stream.read_i32() {
                        if (0..60).contains(&sid) {
                            let id = sid as u32;
                            catalog.stages.insert(
                                id,
                                StageIr {
                                    id,
                                    label: String::new(),
                                    phases: Vec::new(),
                                },
                            );
                            active_stage_id = Some(id);
                        } else {
                            active_stage_id = None;
                        }
                    } else {
                        active_stage_id = None;
                    }
                } else if t == "<phase>" {
                    let mut phase = PhaseIr::default();
                    let mut default_spawn_x = 500i32;

                    while let Some(pt) = stream.read_str() {
                        if pt == "<phase_end>" {
                            break;
                        }
                        if pt == "bound:" {
                            if let Some(b) = stream.read_i32() {
                                phase.bound = b;
                                default_spawn_x = b + 80;
                                for e in &mut phase.enemies {
                                    if !e.explicit_x {
                                        e.spawn_x = default_spawn_x;
                                    }
                                }
                            }
                        } else if pt == "music:" {
                            if let Some(m) = stream.read_str() {
                                phase.music = m;
                            }
                        } else if pt == "when_clear_goto_phase:" {
                            if let Some(g) = stream.read_i32() {
                                phase.when_clear_goto_phase = g;
                            }
                        } else if pt == "id:" {
                            if let Some(eid) = stream.read_i32() {
                                if phase.enemies.len() < 60 {
                                    phase.enemies.push(EnemySpawnIr {
                                        id: eid as u32,
                                        spawn_x: default_spawn_x,
                                        ..Default::default()
                                    });
                                }
                            }
                        } else if let Some(cur) = phase.enemies.last_mut() {
                            match pt.as_str() {
                                "x:" => {
                                    if let Some(mut coord) = stream.read_str() {
                                        // Quirk 4: split negative sign `x: - 250`
                                        if coord == "-" {
                                            let mag = stream.read_str().unwrap_or_default();
                                            catalog.quirks_handled.push(format!(
                                                "split_neg_x '- {mag}' in stage {:?}",
                                                active_stage_id
                                            ));
                                            coord = format!("-{mag}");
                                        }
                                        if let Some(v) = parse_int_prefix(coord.as_bytes()) {
                                            cur.spawn_x = v;
                                            cur.explicit_x = true;
                                        }
                                    }
                                }
                                "y:" => {
                                    if let Some(v) = stream.read_i32() {
                                        cur.spawn_y = v;
                                    }
                                }
                                "hp:" => {
                                    if let Some(v) = stream.read_i32() {
                                        cur.hp = v;
                                    }
                                }
                                "times:" => {
                                    if let Some(v) = stream.read_u32() {
                                        cur.times = v;
                                    }
                                }
                                "reserve:" => {
                                    if let Some(v) = stream.read_i32() {
                                        cur.reserve = v;
                                    }
                                }
                                "<boss>" | "boss:" => {
                                    cur.role = 2;
                                    cur.is_boss = true;
                                }
                                "<soldier>" => {
                                    // Quirk 3: left-to-right overwrite with `times:`
                                    cur.role = 1;
                                    cur.is_soldier = true;
                                    cur.times = 50;
                                }
                                "join:" => {
                                    if let Some(v) = stream.read_i32() {
                                        cur.join = v;
                                    }
                                }
                                "join_reserve:" => {
                                    if let Some(v) = stream.read_i32() {
                                        cur.join_reserve = v;
                                    }
                                }
                                "ratio:" => {
                                    if let Some(v) = stream.read_f64() {
                                        cur.ratio = v;
                                        // Quirk 5: partial double parse such as `4:0` -> 4.0 + leftover `:0`
                                        if stream.peek_non_ws().is_some() {
                                            catalog.quirks_handled.push(format!(
                                                "partial_ratio_parse {v} in stage {:?}",
                                                active_stage_id
                                            ));
                                        }
                                    }
                                }
                                "act:" => {
                                    if let Some(v) = stream.read_i32() {
                                        cur.act = v;
                                    }
                                }
                                _ => {
                                    // Quirk 1: skip inline `#tag` as a SINGLE token (keep rest of line!)
                                    if pt.starts_with('#') {
                                        cur.tags.push(pt);
                                    } else if pt == ":0" {
                                        // Leftover from `ratio: 4:0`
                                    } else if pt == "times" {
                                        // Quirk 7: bare `times` missing colon keeps default 1
                                        catalog.quirks_handled.push(format!(
                                            "bare_times_typo in stage {:?}",
                                            active_stage_id
                                        ));
                                    } else if pt.ends_with(':')
                                        || (pt.starts_with('<') && pt.ends_with('>'))
                                    {
                                        catalog.unmapped_grammar_tokens.push(pt);
                                    }
                                }
                            }
                        } else if pt.starts_with('#') {
                            // Phase-level comment token
                        } else if pt.ends_with(':') || (pt.starts_with('<') && pt.ends_with('>')) {
                            catalog.unmapped_grammar_tokens.push(pt);
                        }
                    }

                    if let Some(sid) = active_stage_id {
                        if let Some(st) = catalog.stages.get_mut(&sid) {
                            if st.phases.len() < 100 {
                                st.phases.push(phase);
                            }
                        }
                    }
                } else if t == "<stage>" {
                    // Quirk 2: unclosed previous stage (Vanilla Stage 50 -> 44)
                    catalog
                        .quirks_handled
                        .push(format!("unclosed_stage_before_next: {:?}", active_stage_id));
                } else if t == "<phase_end>" {
                    // Quirk 6: orphan `<phase_end>`
                    catalog
                        .quirks_handled
                        .push(format!("orphan_phase_end in stage {:?}", active_stage_id));
                } else if t.starts_with('#') {
                    if let Some(sid) = active_stage_id {
                        if let Some(st) = catalog.stages.get_mut(&sid) {
                            if !st.label.is_empty() {
                                st.label.push(' ');
                            }
                            st.label.push_str(&t);
                        }
                    }
                } else if t.ends_with(':') || (t.starts_with('<') && t.ends_with('>')) {
                    catalog.unmapped_grammar_tokens.push(t);
                } else if let Some(sid) = active_stage_id {
                    if let Some(st) = catalog.stages.get_mut(&sid) {
                        if !st.label.is_empty() {
                            st.label.push(' ');
                        }
                        st.label.push_str(&t);
                    }
                }
            }
        } else if tok == "<end>" {
            // Normal end marker
        } else if tok.bytes().any(|b| b > 127) {
            // Quirk 8: trailing 2-byte non-ASCII encrypted footer after `<end>`
            catalog.quirks_handled.push("eof_cipher_footer".into());
        } else {
            catalog.unmapped_grammar_tokens.push(tok);
        }
    }

    catalog
}

/// Faithfully replicates C++ `std::istringstream` partial-prefix extraction on raw Latin-1 bytes.
struct CppByteStream<'a> {
    bytes: &'a [u8],
    pos: usize,
    fail: bool,
}

#[inline]
fn is_c_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C)
}

impl<'a> CppByteStream<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            pos: 0,
            fail: false,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && is_c_space(self.bytes[self.pos]) {
            self.pos += 1;
        }
    }

    fn peek_non_ws(&self) -> Option<u8> {
        let &b = self.bytes.get(self.pos)?;
        if is_c_space(b) {
            None
        } else {
            Some(b)
        }
    }

    fn read_str(&mut self) -> Option<String> {
        if self.fail {
            return None;
        }
        self.skip_ws();
        if self.pos >= self.bytes.len() {
            return None;
        }
        let start = self.pos;
        while self.pos < self.bytes.len() && !is_c_space(self.bytes[self.pos]) {
            self.pos += 1;
        }
        // Latin-1 lossless decode (each byte maps 1:1 to a char in U+0000..=U+00FF)
        let s: String = self.bytes[start..self.pos]
            .iter()
            .map(|&b| b as char)
            .collect();
        Some(s)
    }

    fn read_i32(&mut self) -> Option<i32> {
        if self.fail {
            return None;
        }
        self.skip_ws();
        if self.pos >= self.bytes.len() {
            return None;
        }
        let start = self.pos;
        let mut i = start;
        if self.bytes[i] == b'+' || self.bytes[i] == b'-' {
            i += 1;
        }
        let dstart = i;
        while i < self.bytes.len() && self.bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == dstart {
            self.fail = true;
            return None;
        }
        let val = parse_int_prefix(&self.bytes[start..i])?;
        self.pos = i;
        Some(val)
    }

    fn read_u32(&mut self) -> Option<u32> {
        self.read_i32().map(|v| v as u32)
    }

    fn read_f64(&mut self) -> Option<f64> {
        if self.fail {
            return None;
        }
        self.skip_ws();
        if self.pos >= self.bytes.len() {
            return None;
        }
        let start = self.pos;
        let mut i = start;
        if i < self.bytes.len() && (self.bytes[i] == b'+' || self.bytes[i] == b'-') {
            i += 1;
        }
        let mut saw_digit = false;
        while i < self.bytes.len() && self.bytes[i].is_ascii_digit() {
            saw_digit = true;
            i += 1;
        }
        if i < self.bytes.len() && self.bytes[i] == b'.' {
            i += 1;
            while i < self.bytes.len() && self.bytes[i].is_ascii_digit() {
                saw_digit = true;
                i += 1;
            }
        }
        if !saw_digit {
            self.fail = true;
            return None;
        }
        if i < self.bytes.len() && (self.bytes[i] == b'e' || self.bytes[i] == b'E') {
            let save = i;
            i += 1;
            if i < self.bytes.len() && (self.bytes[i] == b'+' || self.bytes[i] == b'-') {
                i += 1;
            }
            let exp_start = i;
            while i < self.bytes.len() && self.bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i == exp_start {
                i = save;
            }
        }
        let s = std::str::from_utf8(&self.bytes[start..i]).ok()?;
        let v = s.parse::<f64>().ok()?;
        self.pos = i;
        Some(v)
    }
}

fn parse_int_prefix(bytes: &[u8]) -> Option<i32> {
    if bytes.is_empty() {
        return None;
    }
    let mut i = 0;
    let neg = if bytes[0] == b'-' {
        i = 1;
        true
    } else if bytes[0] == b'+' {
        i = 1;
        false
    } else {
        false
    };
    let dstart = i;
    let mut acc = 0u32;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        acc = acc
            .wrapping_mul(10)
            .wrapping_add(u32::from(bytes[i] - b'0'));
        i += 1;
    }
    if i == dstart {
        return None;
    }
    Some(if neg {
        0u32.wrapping_sub(acc) as i32
    } else {
        acc as i32
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_dat_preserves_post_hash_tag_attributes_and_all_eight_quirks() {
        let mut raw = Vec::from(
            br#"
<stage> id: 0 #Stage 1-1
  <phase> bound: 1000 music: bgm\stage1.wma
    id: 10 act: 320 hp: 99999 x: 700 #deidara <boss>
    id: 14 hp: 0 x: -550 #kankuro join: 250
    id: 30 <soldier> times: 7
    id: 31 times: 3 <soldier>
    id: 32 x: 1200 x: - 250 ratio: 4:0
    id: 33 times
  <phase_end>
  <phase_end>
<stage> id: 44 #Unclosed stage transition
  <phase> bound: 1500 when_clear_goto_phase: 2
    id: 30 hp: 200
  <phase_end>
<stage_end>
<end>
"#,
        );
        // Quirk 8: 2-byte non-ASCII cipher trailer
        raw.extend_from_slice(&[0xC3, 0xFF]);

        let cat = parse_stage_dat_bytes(&raw);
        assert!(
            cat.unmapped_grammar_tokens.is_empty(),
            "unmapped: {:?}",
            cat.unmapped_grammar_tokens
        );
        assert_eq!(cat.stage_count(), 2);

        let s0 = cat.get(0).unwrap();
        let enemies = &s0.phases[0].enemies;
        assert_eq!(enemies.len(), 6);

        // Quirk 1: post-#tag <boss> and join: 250 preserved!
        assert!(enemies[0].is_boss);
        assert_eq!(enemies[0].role, 2);
        assert_eq!(enemies[0].tags, vec!["#deidara"]);
        assert_eq!(enemies[1].join, 250);
        assert_eq!(enemies[1].tags, vec!["#kankuro"]);

        // Quirk 3: <soldier> vs times: last-write-wins
        assert!(enemies[2].is_soldier);
        assert_eq!(enemies[2].times, 7);
        assert!(enemies[3].is_soldier);
        assert_eq!(enemies[3].times, 50);

        // Quirk 4 & 5: x: - 250 and ratio: 4:0
        assert_eq!(enemies[4].spawn_x, -250);
        assert!((enemies[4].ratio - 4.0).abs() < 1e-12);

        // Quirk 7: bare `times` keeps default 1
        assert_eq!(enemies[5].times, 1);

        // Quirk 2: unclosed stage transitioned to stage 44 cleanly
        let s44 = cat.get(44).unwrap();
        assert_eq!(s44.phases[0].when_clear_goto_phase, 2);
        assert_eq!(s44.phases[0].enemies[0].spawn_x, 1580, "bound + 80 default");
    }
}
